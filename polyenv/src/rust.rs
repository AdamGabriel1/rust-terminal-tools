//! Rust: versão via mise (que usa o rustup); dependências no Cargo.toml/Cargo.lock do projeto.

use crate::adapter::{Adapter, Cx, RunEnv, check_hash_list, hash_files, is_word, split_at_sign};
use crate::config::LangConfig;
use crate::home;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

/// O `cargo fetch --locked` já confere o Cargo.toml contra o Cargo.lock.
const LOCKED: &[&str] = &["Cargo.lock"];

pub struct Rust;

fn cargo(cx: &Cx, sub: &str) -> Result<Command> {
    let bin = cx.home.tool_dir("rust", cx.version).join("bin");
    let mut c = home::clean_command(bin.join("cargo"));
    // Fora da pasta do projeto: o .cargo/config.toml de terceiros poderia trocar o rustc por outro programa.
    c.current_dir(cx.dir)
        .env("PATH", home::path_with([bin])?)
        .env("CARGO_HOME", cx.home.dir.join("cargo"))
        .arg(sub)
        .arg("--manifest-path")
        .arg(cx.root.join("Cargo.toml"));
    if cx.offline {
        c.arg("--offline");
    }
    Ok(c)
}

impl Adapter for Rust {
    fn official_source(&self) -> Option<&'static str> {
        None
    }

    fn lock_name(&self) -> &'static str {
        "cargo.sha256"
    }

    fn check_dep(&self, name: &str, spec: &str) -> Result<()> {
        let spec_ok = spec == "*"
            || !spec.is_empty()
                && spec
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || " .^~<>=,*+-".contains(c));
        if !is_word(name, "_-") || !spec_ok {
            bail!("crate inválido: {name:?} {spec:?}. Exemplo: serde@1.0");
        }
        Ok(())
    }

    fn split<'a>(&self, arg: &'a str) -> (&'a str, &'a str) {
        split_at_sign(arg)
    }

    fn manifests(&self) -> &'static [&'static str] {
        &["Cargo.toml", "Cargo.lock"]
    }

    fn edit(&self, cx: &Cx, packages: &[String], remove: bool) -> Result<()> {
        if !cx.root.join("Cargo.toml").is_file() {
            bail!("o projeto não tem Cargo.toml. Crie com `polyenv run cargo init` e tente de novo.");
        }
        home::run(cargo(cx, if remove { "remove" } else { "add" })?.args(packages))
            .context("não consegui alterar o Cargo.toml")
    }

    fn has_deps(&self, root: &Path, _lc: &LangConfig) -> bool {
        root.join("Cargo.toml").is_file()
    }

    fn lock(&self, cx: &Cx, _previous: Option<&str>) -> Result<String> {
        home::run(&mut cargo(cx, "fetch")?).context("não consegui baixar as dependências Rust")?;
        hash_files(cx.root, LOCKED)
    }

    fn check_lock(&self, text: &str) -> Result<()> {
        check_hash_list(text, LOCKED)
    }

    fn is_current(&self, root: &Path, lock: &str) -> Result<bool> {
        Ok(hash_files(root, LOCKED)? == lock)
    }

    fn install(&self, cx: &Cx, _lock: &str) -> Result<()> {
        home::run(cargo(cx, "fetch")?.arg("--locked")).context(
            "não consegui baixar as dependências Rust. Se mudou o Cargo.toml, rode `polyenv sync` sem --locked",
        )
    }

    fn installed(&self, _cx: &Cx) -> bool {
        true
    }

    fn run_env(&self, cx: &Cx) -> Result<RunEnv> {
        Ok(RunEnv {
            paths: vec![
                cx.home.tool_dir("rust", cx.version).join("bin"),
                cx.dir.join("cargo/bin"),
            ],
            vars: vec![
                ("CARGO_HOME", cx.home.dir.join("cargo").into()),
                // `cargo install` do projeto fica no projeto; só o cache de crates é compartilhado.
                ("CARGO_INSTALL_ROOT", cx.dir.join("cargo").into()),
            ],
        })
    }
}
