//! Dependências Node via pnpm.

use crate::adapter::{Adapter, Cx, RunEnv, is_word, split_at_sign, url_under};
use crate::config::LangConfig;
use crate::home::{self, Home};
use anyhow::{Context, Result, bail};
use serde_json::json;
use serde_yaml_ng::Value;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

const LOCK: &str = "pnpm-lock.yaml";
const REGISTRY: &str = "https://registry.npmjs.org/";

fn modules(dir: &Path) -> PathBuf {
    dir.join("node/node_modules")
}

pub struct Node;

/// Escreve o package.json interno e a configuração do pnpm (JSON também é YAML válido).
fn write_manifest(cx: &Cx) -> Result<()> {
    let node = cx.dir.join("node");
    fs::create_dir_all(&node)?;
    let manifest = json!({ "name": "polyenv-env", "private": true, "dependencies": cx.lc.dependencies });
    fs::write(node.join("package.json"), serde_json::to_string_pretty(&manifest)?)?;
    let allow: serde_json::Map<_, _> = cx.lc.allow_scripts.iter().map(|p| (p.clone(), true.into())).collect();
    let settings = json!({
        "packages": ["."],
        "storeDir": cx.home.pnpm_store(),
        "cacheDir": cx.home.dir.join("pnpm-cache"),
        "allowBuilds": allow,
        // Script não liberado vira aviso nosso, em vez de derrubar a instalação.
        "strictDepBuilds": false,
    });
    fs::write(
        node.join("pnpm-workspace.yaml"),
        serde_json::to_string_pretty(&settings)?,
    )?;
    Ok(())
}

fn pnpm_install(cx: &Cx) -> Result<Command> {
    let mut c = home::clean_command(home::PNPM.name);
    // Scripts liberados precisam rodar com o Node do projeto.
    let bin = cx.home.tool_dir("node", cx.version).join("bin");
    c.current_dir(cx.dir.join("node")).env("PATH", home::path_with([bin])?);
    c.arg("install").arg("--state-dir").arg(cx.home.dir.join("pnpm-state"));
    if cx.offline {
        c.arg("--offline");
    }
    Ok(c)
}

impl Adapter for Node {
    fn official_source(&self) -> Option<&'static str> {
        Some("https://nodejs.org/dist/")
    }

    fn lock_name(&self) -> &'static str {
        LOCK
    }

    /// Só versões do registro: URL, git, "dono/repo" e caminho local ficam de fora de propósito.
    fn check_dep(&self, name: &str, spec: &str) -> Result<()> {
        let name_ok = match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(s, n)| is_word(s, "._-~") && is_word(n, "._-~")),
            None => is_word(name, "._-~"),
        };
        if !name_ok {
            bail!("nome de pacote inválido: {name:?}. Use o nome como aparece no npm.");
        }
        if spec.trim().is_empty()
            || !spec
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " .^~<>=|*+-".contains(c))
        {
            bail!(
                "versão {spec:?} não aceita para {name}. Use uma faixa como \"^1.3.0\" ou \"*\" \
                 (URL, git e caminho local não são suportados)."
            );
        }
        Ok(())
    }

    fn split<'a>(&self, arg: &'a str) -> (&'a str, &'a str) {
        split_at_sign(arg)
    }

    fn has_deps(&self, _root: &Path, lc: &LangConfig) -> bool {
        !lc.dependencies.is_empty()
    }

    fn attach(&self, home: &Home, root: &Path, dir: &Path, wanted: bool) -> Result<()> {
        link(home, root, dir, wanted)
    }

    fn lock(&self, cx: &Cx, previous: Option<&str>) -> Result<String> {
        write_manifest(cx)?;
        let path = cx.dir.join("node").join(LOCK);
        home::write_or_remove(&path, previous)?;
        home::run(pnpm_install(cx)?.args(["--lockfile-only", "--no-frozen-lockfile"]))
            .context("não consegui resolver as dependências Node")?;
        Ok(fs::read_to_string(path)?)
    }

    fn check_lock(&self, text: &str) -> Result<()> {
        check_lock(text)
    }

    fn install(&self, cx: &Cx, lock: &str) -> Result<()> {
        write_manifest(cx)?;
        fs::write(cx.dir.join("node").join(LOCK), lock)?;
        home::run(pnpm_install(cx)?.arg("--frozen-lockfile")).context("não consegui instalar as dependências Node")?;
        let ignored = ignored_builds(cx.dir);
        if !ignored.is_empty() {
            eprintln!(
                "aviso: estes pacotes Node têm script de instalação, que não foi executado: {}.\n\
                 Se algum não funcionar sem ele e você confia no autor, inclua o nome em allow_scripts na seção [node].",
                ignored.join(", ")
            );
        }
        Ok(())
    }

    fn installed(&self, cx: &Cx) -> bool {
        !self.has_deps(cx.root, cx.lc)
            || modules(cx.dir).is_dir()
                && fs::read_link(cx.root.join("node_modules")).is_ok_and(|t| t == modules(cx.dir))
    }

    fn run_env(&self, cx: &Cx) -> Result<RunEnv> {
        Ok(RunEnv {
            paths: vec![
                modules(cx.dir).join(".bin"),
                cx.home.tool_dir("node", cx.version).join("bin"),
            ],
            // Senão `pnpm run` tentaria reinstalar por cima do node_modules do polyenv.
            vars: vec![("pnpm_config_verify_deps_before_run", "false".into())],
        })
    }
}

pub fn store_prune(home: &Home) -> Command {
    let mut c = home::clean_command(home::PNPM.name);
    c.args(["store", "prune", "--store-dir"]).arg(home.pnpm_store());
    c.arg("--state-dir")
        .arg(home.dir.join("pnpm-state"))
        .env("pnpm_config_cache_dir", home.dir.join("pnpm-cache"));
    c
}

fn ignored_builds(dir: &Path) -> Vec<String> {
    let text = fs::read_to_string(modules(dir).join(".modules.yaml")).unwrap_or_default();
    let doc: Value = serde_yaml_ng::from_str(&text).unwrap_or_default();
    let list = doc
        .get("ignoredBuilds")
        .and_then(|v| v.as_sequence())
        .cloned()
        .unwrap_or_default();
    list.iter().filter_map(|v| v.as_str().map(String::from)).collect()
}

/// O Node procura node_modules subindo a partir do código, então o projeto precisa deste link.
fn link(home: &Home, root: &Path, dir: &Path, wanted: bool) -> Result<()> {
    let link = root.join("node_modules");
    let target = modules(dir);
    match fs::read_link(&link) {
        Ok(t) if t == target && wanted => return Ok(()),
        Ok(t) if t.starts_with(home.projects()) => fs::remove_file(&link)?,
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        _ if !wanted => return Ok(()),
        _ => bail!(
            "{} já existe e não foi criado pelo polyenv. Mova ou apague essa pasta e rode `polyenv sync` de novo.",
            link.display()
        ),
    }
    if wanted {
        std::os::unix::fs::symlink(&target, &link)
            .with_context(|| format!("não consegui criar o link {}", link.display()))?;
    }
    Ok(())
}

/// Recusa pacotes fora do registro do npm, sem hash, ou recursos que executam código (pnpmfile, patches).
fn check_lock(text: &str) -> Result<()> {
    let doc: Value = serde_yaml_ng::from_str(text).context("pnpm-lock.yaml embutido não é YAML válido")?;
    let top = doc.as_mapping().context("pnpm-lock.yaml vazio")?;
    for key in top.keys() {
        let key = key.as_str().unwrap_or("?");
        if ![
            "lockfileVersion",
            "settings",
            "importers",
            "packages",
            "snapshots",
            "time",
        ]
        .contains(&key)
        {
            bail!("campo não aceito no pnpm-lock.yaml: {key}");
        }
    }
    for (name, pkg) in doc.get("packages").and_then(|p| p.as_mapping()).into_iter().flatten() {
        let name = name.as_str().unwrap_or("?");
        let res = pkg
            .get("resolution")
            .and_then(|r| r.as_mapping())
            .cloned()
            .unwrap_or_default();
        let text = |k: &str| res.get(k).and_then(|v| v.as_str()).unwrap_or_default();
        if !text("integrity").starts_with("sha") {
            bail!("pacote Node sem hash no pnpm-lock.yaml: {name}");
        }
        for key in res.keys() {
            match key.as_str() {
                Some("integrity") => {}
                Some("tarball") if url_under(text("tarball"), REGISTRY) => {}
                _ => bail!("pacote Node com origem não aceita: {name}"),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "lockfileVersion: '9.0'\nimporters:\n  .: {}\npackages:\n  left-pad@1.3.0:\n    resolution: {integrity: sha512-aa==}\nsnapshots: {}\n";

    #[test]
    fn lock_do_pnpm_so_aceita_npm_com_hash() {
        check_lock(OK).unwrap();
        for (from, to) in [
            ("integrity: sha512-aa==", "tarball: https://registry.npmjs.org/x.tgz"),
            (
                "integrity: sha512-aa==",
                "integrity: sha512-aa==, tarball: file:../x.tgz",
            ),
            ("integrity: sha512-aa==", "integrity: sha512-aa==, type: git, repo: x"),
            ("resolution:", "outra:"),
            ("snapshots: {}", "pnpmfileChecksum: x"),
        ] {
            assert!(OK.contains(from));
            assert!(check_lock(&OK.replace(from, to)).is_err(), "deveria recusar {to}");
        }
    }

    #[test]
    fn link_nao_sobrescreve_pasta_do_usuario() {
        let d = tempfile::tempdir().unwrap();
        let home = Home {
            dir: d.path().join("home"),
        };
        let (root, dir) = (d.path().join("proj"), home.projects().join("abc"));
        fs::create_dir_all(root.join("node_modules/meu")).unwrap();
        assert!(link(&home, &root, &dir, true).is_err());
        link(&home, &root, &dir, false).unwrap();
        assert!(root.join("node_modules/meu").is_dir());

        fs::remove_dir_all(root.join("node_modules")).unwrap();
        link(&home, &root, &dir, true).unwrap();
        assert_eq!(fs::read_link(root.join("node_modules")).unwrap(), modules(&dir));
        link(&home, &root, &dir, false).unwrap();
        assert!(root.join("node_modules").symlink_metadata().is_err());
    }
}
