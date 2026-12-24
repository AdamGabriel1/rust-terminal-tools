//! Versões das linguagens via mise.

use crate::config::{Config, Lang};
use crate::home::{self, Home};
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const LOCK: &str = "mise.lock";
pub type Versions = BTreeMap<Lang, String>;

/// "3.12" aceita "3.12.11", mas não "3.1" nem "3.120".
pub fn satisfies(requested: &str, exact: &str) -> bool {
    exact == requested || exact.strip_prefix(requested).is_some_and(|rest| rest.starts_with('.'))
}

/// Versões exatas: mantém a do lock enquanto ela servir; só pergunta ao mise quando precisa.
pub fn resolve(home: &Home, dir: &Path, config: &Config, locked: &Versions, offline: bool) -> Result<Versions> {
    let mut out = Versions::new();
    for (&lang, lc) in config {
        if let Some(v) = locked.get(&lang).filter(|v| satisfies(&lc.version, v)) {
            out.insert(lang, v.clone());
            continue;
        }
        let arg = format!("{}@{}", lang.name(), lc.version);
        let v = home::capture(home.mise(dir, offline).args(["latest", &arg]))
            .with_context(|| format!("não consegui descobrir a versão exata de {arg}"))?;
        if !crate::config::valid_version(&v) || !satisfies(&lc.version, &v) {
            bail!("não existe {} na versão {}. Confira o número no polyenv.toml.", lang.name(), lc.version);
        }
        out.insert(lang, v);
    }
    Ok(out)
}

pub fn write_config(dir: &Path, versions: &Versions) -> Result<()> {
    let mut tools = toml::Table::new();
    for (lang, v) in versions {
        tools.insert(lang.name().into(), v.clone().into());
    }
    let doc = toml::Table::from_iter([("tools".to_string(), tools.into())]);
    fs::write(dir.join("mise.toml"), toml::to_string(&doc)?)?;
    Ok(())
}

pub fn lock(home: &Home, dir: &Path, offline: bool) -> Result<String> {
    home::run(home.mise(dir, offline).args(["lock", "--platform", "linux-x64"]))
        .context("não consegui obter endereços e hashes das linguagens")?;
    Ok(fs::read_to_string(dir.join(LOCK))?)
}

pub fn install(home: &Home, dir: &Path, offline: bool) -> Result<()> {
    home::run(home.mise(dir, offline).args(["install", "--locked"]))
        .context("não consegui instalar as versões das linguagens")
}

fn official_prefix(lang: Lang) -> &'static str {
    match lang {
        Lang::Python => "https://github.com/astral-sh/python-build-standalone/releases/download/",
        Lang::Node => "https://nodejs.org/dist/",
    }
}

/// URL dentro do prefixo de verdade: "..", "%2e" e afins poderiam sair dele depois de normalizados.
pub fn url_under(url: &str, prefix: &str) -> bool {
    url.strip_prefix(prefix).is_some_and(|rest| {
        !rest.contains("..") && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+~".contains(&b))
    })
}

/// O interpretador baixado é executado já no sync; um lock adulterado não pode escolher de onde ele vem.
pub fn check_lock(text: &str, versions: &Versions) -> Result<()> {
    let doc: toml::Table = toml::from_str(text).context("mise.lock embutido não é TOML válido")?;
    if let Some(k) = doc.keys().find(|k| !["lockfile_version", "tools"].contains(&k.as_str())) {
        bail!("campo inesperado no mise.lock: {k}");
    }
    let tools = doc.get("tools").and_then(|t| t.as_table()).context("mise.lock sem [tools]")?;
    if tools.len() != versions.len() {
        bail!("mise.lock e polyenv.toml têm linguagens diferentes");
    }
    let field = |t: &toml::Table, k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    for (&lang, version) in versions {
        let name = lang.name();
        let entries = tools.get(name).and_then(|t| t.as_array()).map(Vec::as_slice).unwrap_or_default();
        let [toml::Value::Table(entry)] = entries else { bail!("mise.lock deve ter uma única entrada para {name}") };
        if field(entry, "version") != *version || field(entry, "backend") != format!("core:{name}") {
            bail!("versão ou origem de {name} no mise.lock não confere");
        }
        if let Some(k) = entry
            .keys()
            .find(|k| !["version", "backend", "specifiers", "platforms.linux-x64"].contains(&k.as_str()))
        {
            bail!("campo inesperado em {name} no mise.lock: {k}");
        }
        let platform = entry.get("platforms.linux-x64").and_then(|p| p.as_table()).cloned().unwrap_or_default();
        let url = field(&platform, "url");
        if !url_under(&url, official_prefix(lang)) {
            bail!("{name} viria de um endereço não oficial: {url:?}");
        }
        if !field(&platform, "checksum").starts_with("sha256:") {
            bail!("{name} está sem sha256 no mise.lock");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK_OK: &str = r#"
lockfile_version = 5
[[tools.node]]
version = "22.20.0"
backend = "core:node"
specifiers = ["22.20.0"]
[tools.node."platforms.linux-x64"]
checksum = "sha256:eeac"
url = "https://nodejs.org/dist/v22.20.0/node-v22.20.0-linux-x64.tar.gz"
"#;

    #[test]
    fn prefixo_de_versao() {
        assert!(satisfies("3.12", "3.12.11") && satisfies("3.12.1", "3.12.1") && satisfies("22", "22.0.0"));
        assert!(!satisfies("3.1", "3.12.11") && !satisfies("3.12.1", "3.12.11") && !satisfies("22.1", "22"));
    }

    #[test]
    fn lock_do_mise_so_aceita_origem_oficial() {
        let v = Versions::from([(Lang::Node, "22.20.0".to_string())]);
        check_lock(LOCK_OK, &v).unwrap();
        for (from, to) in [
            ("https://nodejs.org/dist/", "https://mal.example/dist/"),
            ("https://nodejs.org/dist/", "https://nodejs.org.mal.example/dist/"),
            ("https://nodejs.org/dist/v22", "https://nodejs.org/dist/../x/v22"),
            ("https://nodejs.org/dist/v22", "https://nodejs.org/dist/%2e%2e/v22"),
            ("core:node", "http:node"),
            ("sha256:eeac", ""),
            ("version = \"22.20.0\"", "version = \"22.19.0\""),
            ("specifiers", "outra_coisa"),
            ("\"platforms.linux-x64\"", "platforms.linux-x64"),
        ] {
            assert!(LOCK_OK.contains(from));
            assert!(check_lock(&LOCK_OK.replace(from, to), &v).is_err(), "deveria recusar {to}");
        }
        assert!(check_lock(LOCK_OK, &Versions::from([(Lang::Python, "3.12.1".into())])).is_err());
    }
}
