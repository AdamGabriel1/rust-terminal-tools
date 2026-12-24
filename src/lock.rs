//! polyenv.lock: versões exatas e os locks nativos (com hashes) em um arquivo só.

use crate::adapter::adapter;
use crate::config::{self, Config};
use crate::mise::{self, Versions};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const LOCK_FILE: &str = "polyenv.lock";
const FORMAT: u32 = 1;
const HEADER: &str = "# Gerado pelo polyenv. Não edite; versione junto com o polyenv.toml.\n";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub version: u32,
    pub config_hash: String,
    pub languages: Versions,
    /// mise.lock, uv.lock e pnpm-lock.yaml inteiros; para Go e Rust, os hashes de go.mod, go.sum e Cargo.lock.
    pub files: BTreeMap<String, String>,
}

pub fn sha256(data: impl AsRef<[u8]>) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Hash do conteúdo, não do texto: mudar comentário ou ordem não invalida o lock.
pub fn config_hash(config: &Config) -> Result<String> {
    Ok(format!("sha256:{}", sha256(toml::to_string(config)?)))
}

impl Lock {
    pub fn new(config: &Config, languages: Versions, files: BTreeMap<String, String>) -> Result<Lock> {
        let lock = Lock {
            version: FORMAT,
            config_hash: config_hash(config)?,
            languages,
            files,
        };
        lock.check()
            .context("as ferramentas geraram um lock que o polyenv não aceita")?;
        Ok(lock)
    }

    /// `None` se não existe. Um lock ilegível ou adulterado é erro: nunca é refeito em silêncio.
    pub fn load(root: &Path) -> Result<Option<Lock>> {
        let path = root.join(LOCK_FILE);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("não consegui ler {}", path.display())),
        };
        let parse = || -> Result<Lock> {
            let lock: Lock = toml::from_str(&text)?;
            lock.check()?;
            Ok(lock)
        };
        parse().map(Some).with_context(|| {
            format!(
                "{} inválido ou adulterado. Recupere a versão do git, ou apague-o e rode `polyenv sync` para gerar outro",
                path.display()
            )
        })
    }

    pub fn save(&self, root: &Path) -> Result<String> {
        let text = format!("{HEADER}{}", toml::to_string_pretty(self)?);
        config::write_atomic(&root.join(LOCK_FILE), &text)?;
        Ok(text)
    }

    pub fn matches(&self, config: &Config) -> Result<bool> {
        Ok(self.config_hash == config_hash(config)?
            && self.languages.keys().eq(config.keys())
            && config
                .iter()
                .all(|(l, lc)| mise::satisfies(&lc.version, &self.languages[l])))
    }

    /// Go e Rust guardam as dependências em arquivos do projeto, que podem ter mudado depois do lock.
    pub fn matches_files(&self, root: &Path, config: &Config) -> Result<bool> {
        for (&lang, lc) in config {
            let a = adapter(lang);
            let ok = match self.files.get(a.lock_name()) {
                Some(text) => a.is_current(root, text)?,
                None => !a.has_deps(root, lc),
            };
            if !ok {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn file(&self, name: &str) -> Result<&str> {
        self.files
            .get(name)
            .map(String::as_str)
            .with_context(|| format!("{name} não está no polyenv.lock"))
    }

    /// O lock vem do repositório, então é tão pouco confiável quanto o polyenv.toml.
    fn check(&self) -> Result<()> {
        if self.version != FORMAT {
            bail!(
                "formato {} do lock não é suportado por esta versão do polyenv",
                self.version
            );
        }
        if let Some(v) = self.languages.values().find(|v| !config::valid_version(v)) {
            bail!("versão inválida no lock: {v:?}");
        }
        mise::check_lock(self.file(mise::LOCK)?, &self.languages)?;
        for (name, text) in self.files.iter().filter(|(n, _)| *n != mise::LOCK) {
            match self
                .languages
                .keys()
                .map(|l| adapter(*l))
                .find(|a| a.lock_name() == name)
            {
                Some(a) => a.check_lock(text)?,
                None => bail!("arquivo inesperado no lock: {name}"),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Lang;

    fn sample() -> (Config, Lock) {
        let config = config::parse("[node]\nversion = \"22\"").unwrap();
        let mise = "[[tools.node]]\nversion = \"22.20.0\"\nbackend = \"core:node\"\n[tools.node.\"platforms.linux-x64\"]\n\
                    checksum = \"sha256:aa\"\nurl = \"https://nodejs.org/dist/v22.20.0/n.tar.gz\"\n";
        let lock = Lock::new(
            &config,
            Versions::from([(Lang::Node, "22.20.0".into())]),
            BTreeMap::from([(mise::LOCK.to_string(), mise.to_string())]),
        )
        .unwrap();
        (config, lock)
    }

    #[test]
    fn grava_e_le_igual_e_detecta_mudanca() {
        let d = tempfile::tempdir().unwrap();
        let (config, lock) = sample();
        assert_eq!(Lock::load(d.path()).unwrap(), None);
        lock.save(d.path()).unwrap();
        assert_eq!(Lock::load(d.path()).unwrap().unwrap(), lock);
        assert!(lock.matches(&config).unwrap());
        assert!(
            lock.matches(&config::parse("# oi\n[node]\nversion = '22'").unwrap())
                .unwrap()
        );
        for other in [
            "[node]\nversion = \"20\"",
            "[node]\nversion = \"22\"\ndependencies = { a = \"1\" }",
            "[node]\nversion = \"22\"\n[python]\nversion = \"3.12\"",
        ] {
            assert!(!lock.matches(&config::parse(other).unwrap()).unwrap());
        }
    }

    #[test]
    fn lock_adulterado_e_recusado() {
        let d = tempfile::tempdir().unwrap();
        let text = sample().1.save(d.path()).unwrap();
        for (from, to) in [
            ("https://nodejs.org/", "https://mal.example/"),
            ("node = \"22.20.0\"", "node = \"../../x\""),
            ("version = 1", "version = 99"),
            ("[files]", "[files]\n\"../../.bashrc\" = \"x\""),
            ("[languages]", "<<<<<<< HEAD"),
        ] {
            assert!(text.contains(from), "{from}\n{text}");
            fs::write(d.path().join(LOCK_FILE), text.replace(from, to)).unwrap();
            assert!(Lock::load(d.path()).is_err(), "deveria recusar {to}");
        }
    }
}
