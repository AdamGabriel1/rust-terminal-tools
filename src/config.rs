//! Leitura, validação e edição do polyenv.toml. O arquivo pode vir de terceiros: nada aqui é confiável.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const CONFIG_FILE: &str = "polyenv.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Python,
    Node,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Python, Lang::Node];

    pub fn name(self) -> &'static str {
        match self {
            Lang::Python => "python",
            Lang::Node => "node",
        }
    }

    pub fn parse(s: &str) -> Result<Lang> {
        Lang::ALL.into_iter().find(|l| l.name() == s).ok_or_else(|| {
            let known: Vec<_> = Lang::ALL.iter().map(|l| l.name()).collect();
            anyhow!("linguagem desconhecida: {s:?}. Use uma destas: {}.", known.join(", "))
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LangConfig {
    pub version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_scripts: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
}

pub type Config = BTreeMap<Lang, LangConfig>;

/// Sobe a partir de `start` até achar a pasta que contém o polyenv.toml.
pub fn find_root(start: &Path) -> Result<PathBuf> {
    start
        .ancestors()
        .find(|p| p.join(CONFIG_FILE).is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("não achei {CONFIG_FILE} aqui nem nas pastas acima. Crie um com `polyenv init`."))
}

pub fn load(root: &Path) -> Result<Config> {
    let path = root.join(CONFIG_FILE);
    let text = fs::read_to_string(&path).with_context(|| format!("não consegui ler {}", path.display()))?;
    parse(&text).with_context(|| format!("{} inválido. Corrija o arquivo e tente de novo", path.display()))
}

pub fn parse(text: &str) -> Result<Config> {
    let raw: BTreeMap<String, LangConfig> = toml::from_str(text)
        .map_err(|e| anyhow!("formato incorreto (campos aceitos: version, allow_scripts, dependencies)\n{e}"))?;
    let mut config = Config::new();
    for (name, lc) in raw {
        let lang = Lang::parse(&name)?;
        validate(lang, &lc).with_context(|| format!("problema em [{name}]"))?;
        config.insert(lang, lc);
    }
    if config.is_empty() {
        bail!("nenhuma linguagem declarada. Adicione, por exemplo:\n[python]\nversion = \"3.13\"");
    }
    Ok(config)
}

fn validate(lang: Lang, lc: &LangConfig) -> Result<()> {
    if !valid_version(&lc.version) {
        bail!("versão {:?} não aceita. Use só números, como \"3.13\" ou \"22.20.0\".", lc.version);
    }
    for (name, spec) in &lc.dependencies {
        validate_dep(lang, name, spec)?;
    }
    for name in &lc.allow_scripts {
        validate_name(lang, name)?;
    }
    Ok(())
}

pub fn valid_version(v: &str) -> bool {
    let parts: Vec<_> = v.split('.').collect();
    parts.len() <= 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn validate_name(lang: Lang, name: &str) -> Result<()> {
    let word = |s: &str, extra: &str| {
        s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    let ok = match lang {
        Lang::Python => match name.split_once('[') {
            Some((base, extras)) => {
                word(base, "._-") && extras.strip_suffix(']').is_some_and(|e| e.split(',').all(|x| word(x.trim(), "._-")))
            }
            None => word(name, "._-"),
        },
        Lang::Node => match name.strip_prefix('@') {
            Some(scoped) => scoped.split_once('/').is_some_and(|(s, n)| word(s, "._-~") && word(n, "._-~")),
            None => word(name, "._-~"),
        },
    };
    if !ok {
        bail!("nome de pacote inválido: {name:?}. Use o nome como aparece no registro oficial.");
    }
    Ok(())
}

/// Só versões do registro oficial: URL, git e caminho local ficam de fora de propósito.
pub fn validate_dep(lang: Lang, name: &str, spec: &str) -> Result<()> {
    validate_name(lang, name)?;
    let ok = spec == "*"
        || !spec.chars().any(char::is_control)
            && match lang {
                Lang::Python => spec.starts_with(['<', '>', '=', '!', '~']),
                Lang::Node => {
                    !spec.trim().is_empty()
                        && spec.chars().all(|c| c.is_ascii_alphanumeric() || " .^~<>=|*+-".contains(c))
                }
            };
    if !ok {
        let example = if lang == Lang::Python { ">=2.32" } else { "^1.3.0" };
        bail!(
            "versão {spec:?} não aceita para {name}. Use uma faixa como \"{example}\" ou \"*\" \
             (URL, git e caminho local não são suportados)."
        );
    }
    Ok(())
}

/// Separa o argumento de `add`: "requests>=2.32" (Python) ou "left-pad@^1.3.0" (Node).
pub fn split_requirement(lang: Lang, arg: &str) -> Result<(String, String)> {
    let arg = arg.trim();
    let (name, spec) = match lang {
        Lang::Python => {
            let at = arg.find(['<', '>', '=', '!', '~', ';', '@', '(']).unwrap_or(arg.len());
            arg.split_at(at)
        }
        Lang::Node => match arg.char_indices().skip(1).find(|(_, c)| *c == '@') {
            Some((i, _)) => (&arg[..i], &arg[i + 1..]),
            None => (arg, ""),
        },
    };
    let spec = if spec.trim().is_empty() { "*" } else { spec.trim() };
    validate_dep(lang, name.trim(), spec)?;
    Ok((name.trim().to_string(), spec.to_string()))
}

/// Devolve o texto com os pacotes incluídos, preservando comentários e ordem do original.
pub fn with_added(text: &str, lang: Lang, deps: &[(String, String)], allow_scripts: bool) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    let table = lang_table(&mut doc, lang)?;
    let list = table
        .entry("dependencies")
        .or_insert(toml_edit::table())
        .as_table_like_mut()
        .context("`dependencies` deve ser uma tabela")?;
    for (name, spec) in deps {
        list.insert(name, toml_edit::value(spec));
    }
    if allow_scripts {
        let allowed = table
            .entry("allow_scripts")
            .or_insert(toml_edit::value(toml_edit::Array::new()))
            .as_array_mut()
            .context("`allow_scripts` deve ser uma lista")?;
        for (name, _) in deps {
            let base = base_name(name);
            if !allowed.iter().any(|v| v.as_str() == Some(base)) {
                allowed.push(base);
            }
        }
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

pub fn with_removed(text: &str, lang: Lang, names: &[String]) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    let table = lang_table(&mut doc, lang)?;
    for name in names {
        let removed = table.get_mut("dependencies").and_then(|d| d.as_table_like_mut()).and_then(|d| d.remove(name));
        if removed.is_none() {
            bail!("{name} não está em [{}.dependencies]. Confira o nome no {CONFIG_FILE}.", lang.name());
        }
        if let Some(allowed) = table.get_mut("allow_scripts").and_then(|a| a.as_array_mut()) {
            let base = base_name(name);
            allowed.retain(|v| v.as_str() != Some(base));
        }
    }
    Ok(doc.to_string())
}

/// Nome sem extras: "uvicorn[standard]" vira "uvicorn".
pub fn base_name(name: &str) -> &str {
    name.split('[').next().unwrap_or(name)
}

fn lang_table(doc: &mut toml_edit::DocumentMut, lang: Lang) -> Result<&mut dyn toml_edit::TableLike> {
    let name = lang.name();
    doc.get_mut(name).and_then(|i| i.as_table_like_mut()).ok_or_else(|| {
        anyhow!("[{name}] não está no {CONFIG_FILE}. Adicione antes a linguagem:\n[{name}]\nversion = \"...\"")
    })
}

/// Grava por arquivo temporário + rename: não deixa arquivo pela metade e não segue
/// um symlink que o repositório tenha plantado no lugar do destino.
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let dir = path.parent().context("caminho sem pasta")?;
    let name = path.file_name().context("caminho sem nome")?.to_string_lossy();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    }).with_context(|| format!("não consegui gravar {}. Verifique permissão e espaço em disco", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "# meu projeto\n[python]\nversion = \"3.12\"\n\n[python.dependencies]\nrequests = \">=2.32\" # http\n\n[node]\nversion = \"22\"\n";

    #[test]
    fn aceita_config_valida() {
        let c = parse(OK).unwrap();
        assert_eq!(c[&Lang::Python].version, "3.12");
        assert_eq!(c[&Lang::Python].dependencies["requests"], ">=2.32");
        assert!(c[&Lang::Node].dependencies.is_empty());
    }

    #[test]
    fn recusa_config_perigosa_ou_errada() {
        for bad in [
            "",
            "[cobol]\nversion = \"1\"",
            "[python]",
            "[python]\nversion = \"3.12\"\nextra = 1",
            "[python]\nversion = \"path:/tmp/x\"",
            "[python]\nversion = \"../3\"",
            "[node]\nversion = \"-1\"",
            "[node]\nversion = \"22\"\ndependencies = { x = \"file:../x\" }",
            "[node]\nversion = \"22\"\ndependencies = { x = \"git+ssh://h/x\" }",
            "[node]\nversion = \"22\"\ndependencies = { x = \"dono/repo\" }",
            "[node]\nversion = \"22\"\ndependencies = { \"../x\" = \"1\" }",
            "[node]\nversion = \"22\"\ndependencies = { \"--global\" = \"1\" }",
            "[python]\nversion = \"3.12\"\ndependencies = { x = \"@ https://mal.example/x.whl\" }",
            "[python]\nversion = \"3.12\"\ndependencies = { \"x @ https://m/x.whl\" = \"*\" }",
            "[python]\nversion = \"3.12\"\ndependencies = { x = \">=1\\ny\" }",
            "[python]\nversion = \"3.12\"\nallow_scripts = [\"--all\"]",
        ] {
            assert!(parse(bad).is_err(), "deveria recusar: {bad}");
        }
    }

    #[test]
    fn separa_nome_e_versao() {
        let s = |l, a| split_requirement(l, a).unwrap();
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(s(Lang::Python, "requests"), p("requests", "*"));
        assert_eq!(s(Lang::Python, "uvicorn[standard]>=0.3,<1"), p("uvicorn[standard]", ">=0.3,<1"));
        assert_eq!(s(Lang::Node, "@types/node@^22"), p("@types/node", "^22"));
        assert_eq!(s(Lang::Node, "@types/node"), p("@types/node", "*"));
        assert!(split_requirement(Lang::Python, "x @ https://m/x.whl").is_err());
        assert!(split_requirement(Lang::Node, "x@file:../x").is_err());
        assert!(split_requirement(Lang::Node, "").is_err());
    }

    #[test]
    fn edita_preservando_comentarios() {
        let deps = [("left-pad".to_string(), "^1.3.0".to_string())];
        let added = with_added(OK, Lang::Node, &deps, true).unwrap();
        assert!(added.contains("# meu projeto") && added.contains("# http"));
        let c = parse(&added).unwrap();
        assert_eq!(c[&Lang::Node].dependencies["left-pad"], "^1.3.0");
        assert_eq!(c[&Lang::Node].allow_scripts, ["left-pad"]);

        let removed = with_removed(&added, Lang::Node, &["left-pad".to_string()]).unwrap();
        assert_eq!(parse(&removed).unwrap(), parse(OK).unwrap());
        assert!(with_removed(OK, Lang::Node, &["nada".to_string()]).is_err());
        assert!(with_added("[python]\nversion=\"3\"", Lang::Node, &deps, false).is_err());
    }

    #[test]
    fn gravacao_nao_segue_symlink() {
        let d = tempfile::tempdir().unwrap();
        let victim = d.path().join("vitima");
        fs::write(&victim, "intacto").unwrap();
        let link = d.path().join("polyenv.lock");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        write_atomic(&link, "novo").unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "intacto");
        assert_eq!(fs::read_to_string(&link).unwrap(), "novo");
    }
}
