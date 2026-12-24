//! Dependências Python via uv.

use crate::config::LangConfig;
use crate::home::{self, Home, ToolError};
use crate::mise::url_under;
use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LOCK: &str = "uv.lock";
const INDEX: &str = "https://pypi.org/simple";
const FILES: &str = "https://files.pythonhosted.org/";

pub fn venv(dir: &Path) -> PathBuf {
    dir.join("python/.venv")
}

/// Escreve o pyproject.toml interno. O do projeto, se existir, não é lido nem alterado.
pub fn write_manifest(dir: &Path, lc: &LangConfig, version: &str) -> Result<()> {
    let minor = version.splitn(3, '.').take(2).collect::<Vec<_>>().join(".");
    let deps: Vec<toml::Value> = lc
        .dependencies
        .iter()
        .map(|(n, s)| if s == "*" { n.clone().into() } else { format!("{n}{s}").into() })
        .collect();
    let project = toml::Table::from_iter([
        ("name".to_string(), "polyenv-env".into()),
        ("version".to_string(), "0".into()),
        ("requires-python".to_string(), format!("=={minor}.*").into()),
        ("dependencies".to_string(), deps.into()),
    ]);
    fs::create_dir_all(dir.join("python"))?;
    let doc = toml::Table::from_iter([("project".to_string(), project.into())]);
    fs::write(dir.join("python/pyproject.toml"), toml::to_string(&doc)?)?;
    Ok(())
}

fn uv(home: &Home, dir: &Path, sub: &str, lc: &LangConfig, version: &str, offline: bool) -> Command {
    let mut c = home.uv(&dir.join("python"), offline);
    c.arg(sub).arg("--python").arg(home.tool_dir("python", version).join("bin/python3"));
    // Compilar um pacote executa código dele. No uv, --no-binary-package abre exceção ao --no-build.
    c.arg("--no-build");
    for p in &lc.allow_scripts {
        c.args(["--no-binary-package", p]);
    }
    c
}

pub fn lock(home: &Home, dir: &Path, lc: &LangConfig, version: &str, offline: bool) -> Result<String> {
    home::run(&mut uv(home, dir, "lock", lc, version, offline)).map_err(explain)?;
    Ok(fs::read_to_string(dir.join("python").join(LOCK))?)
}

pub fn install(home: &Home, dir: &Path, lc: &LangConfig, version: &str, offline: bool) -> Result<()> {
    // Um .venv feito com outra versão apontaria para um Python que o gc pode remover.
    let base = home.tool_dir("python", version);
    if venv(dir).exists() && !fs::canonicalize(venv(dir).join("bin/python")).is_ok_and(|p| p.starts_with(&base)) {
        fs::remove_dir_all(venv(dir))?;
    }
    home::run(uv(home, dir, "sync", lc, version, offline).arg("--locked")).map_err(explain)
}

fn explain(e: anyhow::Error) -> anyhow::Error {
    if e.downcast_ref::<ToolError>().is_some_and(|t| t.stderr.contains("--no-build")) {
        return anyhow!(
            "um pacote Python só existe como código-fonte, e compilá-lo executa código do autor. \
             Se confia nele, inclua o nome em allow_scripts na seção [python] do polyenv.toml \
             (ou use `polyenv add python <pacote> --allow-scripts`). O nome está na saída do uv acima"
        );
    }
    e.context("não consegui preparar as dependências Python")
}

/// Recusa pacotes fora do PyPI ou sem hash.
pub fn check_lock(text: &str) -> Result<()> {
    let doc: toml::Table = toml::from_str(text).context("uv.lock embutido não é TOML válido")?;
    walk(&doc)
}

fn walk(table: &toml::Table) -> Result<()> {
    for (key, value) in table {
        match (key.as_str(), value) {
            ("url", toml::Value::String(url)) => {
                if !url_under(url, FILES) {
                    bail!("pacote Python viria de um endereço não oficial: {url}");
                }
                let hash = table.get("hash").and_then(|h| h.as_str()).unwrap_or_default();
                if !hash.starts_with("sha256:") {
                    bail!("pacote Python sem sha256 no uv.lock: {url}");
                }
            }
            ("path" | "git" | "directory" | "editable", toml::Value::String(p)) => {
                bail!("pacote Python com origem local ou git não é aceito: {p}")
            }
            ("source", toml::Value::Table(s)) => {
                let is = |k: &str, v: &str| s.len() == 1 && s.get(k).and_then(|x| x.as_str()) == Some(v);
                if !is("registry", INDEX) && !is("virtual", ".") {
                    bail!("pacote Python com origem não aceita: {s}");
                }
            }
            (_, toml::Value::Table(t)) => walk(t)?,
            (_, toml::Value::Array(a)) => a.iter().filter_map(|v| v.as_table()).try_for_each(walk)?,
            _ => {}
        }
    }
    Ok(())
}

/// Nomes dos pacotes do lock, usados pelo gc.
pub fn packages(text: &str) -> Vec<String> {
    let doc: toml::Table = toml::from_str(text).unwrap_or_default();
    let list = doc.get("package").and_then(|p| p.as_array()).cloned().unwrap_or_default();
    list.iter().filter_map(|p| Some(p.get("name")?.as_str()?.to_string())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"
version = 1
[[package]]
name = "idna"
version = "3.4"
source = { registry = "https://pypi.org/simple" }
wheels = [{ url = "https://files.pythonhosted.org/packages/a/idna-3.4-py3-none-any.whl", hash = "sha256:aa" }]
[[package]]
name = "polyenv-env"
source = { virtual = "." }
"#;

    #[test]
    fn lock_do_uv_so_aceita_pypi_com_hash() {
        check_lock(OK).unwrap();
        for (from, to) in [
            ("https://files.pythonhosted.org/", "https://mal.example/"),
            ("https://pypi.org/simple", "https://mal.example/simple"),
            ("sha256:aa", ""),
            ("virtual = \".\"", "git = \"https://github.com/x/y\""),
            ("virtual = \".\"", "editable = \"/tmp/x\""),
            ("url = \"https://files.pythonhosted.org/packages/a/", "path = \"/tmp/"),
        ] {
            assert!(OK.contains(from));
            assert!(check_lock(&OK.replace(from, to)).is_err(), "deveria recusar {to}");
        }
    }

    #[test]
    fn manifesto_nao_permite_injecao() {
        let d = tempfile::tempdir().unwrap();
        let mut lc = LangConfig { version: "3.12".into(), ..Default::default() };
        lc.dependencies.insert("x".into(), ">=1; python_version<'3.13'\"]".into());
        lc.dependencies.insert("y".into(), "*".into());
        write_manifest(d.path(), &lc, "3.12.11").unwrap();
        let t: toml::Table =
            toml::from_str(&fs::read_to_string(d.path().join("python/pyproject.toml")).unwrap()).unwrap();
        assert_eq!(t["project"]["requires-python"].as_str(), Some("==3.12.*"));
        assert_eq!(t["project"]["dependencies"].as_array().unwrap().len(), 2);
    }
}
