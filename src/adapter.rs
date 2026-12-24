//! O que uma linguagem precisa oferecer ao polyenv. Saiu do que python.rs e node.rs tinham em comum.

use crate::config::{Lang, LangConfig};
use crate::home::Home;
use anyhow::{Result, bail};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Uma linguagem dentro de um projeto, com a versão já resolvida.
pub struct Cx<'a> {
    pub home: &'a Home,
    pub root: &'a Path,
    /// Ambiente gerado, fora do repositório.
    pub dir: &'a Path,
    pub lc: &'a LangConfig,
    pub version: &'a str,
    pub offline: bool,
}

#[derive(Default)]
pub struct RunEnv {
    pub paths: Vec<PathBuf>,
    pub vars: Vec<(&'static str, OsString)>,
}

pub trait Adapter {
    /// Prefixo de URL de onde a linguagem pode vir. `None`: quem verifica o download é o rustup.
    fn official_source(&self) -> Option<&'static str>;

    /// Nome da entrada desta linguagem em [files] do polyenv.lock.
    fn lock_name(&self) -> &'static str;

    /// Valida um pacote do polyenv.toml.
    fn check_dep(&self, name: &str, spec: &str) -> Result<()>;

    /// Separa nome e versão do argumento de `add`, sem validar.
    fn split<'a>(&self, arg: &'a str) -> (&'a str, &'a str);

    /// Arquivos do projeto que guardam as dependências. Vazio quando elas ficam no polyenv.toml.
    fn manifests(&self) -> &'static [&'static str] {
        &[]
    }

    /// `add`/`remove` para quem tem `manifests`.
    fn edit(&self, _cx: &Cx, _packages: &[String], _remove: bool) -> Result<()> {
        bail!("esta linguagem guarda as dependências no polyenv.toml")
    }

    /// Há dependências a tratar?
    fn has_deps(&self, _root: &Path, _lc: &LangConfig) -> bool {
        true
    }

    /// Ajusta o que precisa existir na pasta do projeto. Chamado também quando a linguagem não é usada.
    fn attach(&self, _home: &Home, _root: &Path, _dir: &Path, _wanted: bool) -> Result<()> {
        Ok(())
    }

    /// Gera o lock nativo, partindo do anterior quando houver, para não mudar versões à toa.
    fn lock(&self, cx: &Cx, previous: Option<&str>) -> Result<String>;

    /// O lock vem do repositório: recusa origem não oficial e item sem hash.
    fn check_lock(&self, text: &str) -> Result<()>;

    /// O lock ainda descreve os `manifests` do projeto?
    fn is_current(&self, _root: &Path, _lock: &str) -> Result<bool> {
        Ok(true)
    }

    /// Instala exatamente o que está no lock.
    fn install(&self, cx: &Cx, lock: &str) -> Result<()>;

    fn installed(&self, cx: &Cx) -> bool;

    fn run_env(&self, cx: &Cx) -> Result<RunEnv>;
}

pub fn adapter(lang: Lang) -> &'static dyn Adapter {
    match lang {
        Lang::Python => &crate::python::Python,
        Lang::Node => &crate::node::Node,
        Lang::Go => &crate::go::Go,
        Lang::Rust => &crate::rust::Rust,
    }
}

/// Nome simples: começa com letra ou número (nunca "-") e só usa os extras permitidos.
pub fn is_word(s: &str, extra: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

/// URL dentro do prefixo de verdade: "..", "%2e" e afins poderiam sair dele depois de normalizados.
pub fn url_under(url: &str, prefix: &str) -> bool {
    url.strip_prefix(prefix).is_some_and(|rest| {
        !rest.contains("..")
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-+~".contains(&b))
    })
}

/// "name@spec", ignorando o "@" inicial de escopos do npm.
pub fn split_at_sign(arg: &str) -> (&str, &str) {
    match arg.char_indices().skip(1).find(|(_, c)| *c == '@') {
        Some((i, _)) => (&arg[..i], &arg[i + 1..]),
        None => (arg, ""),
    }
}

/// Lock de Go e Rust: um sha256 por arquivo, no formato do `sha256sum`.
pub fn hash_files(root: &Path, names: &[&str]) -> Result<String> {
    let mut out = String::new();
    for name in names {
        match std::fs::read(root.join(name)) {
            Ok(data) => out += &format!("{}  {name}\n", crate::lock::sha256(data)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => bail!("não consegui ler {name}: {e}"),
        }
    }
    Ok(out)
}

pub fn check_hash_list(text: &str, names: &[&str]) -> Result<()> {
    for line in text.lines() {
        let ok = line
            .split_once("  ")
            .is_some_and(|(h, n)| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) && names.contains(&n));
        if !ok {
            bail!("linha inesperada na lista de hashes: {line:?}");
        }
    }
    Ok(())
}
