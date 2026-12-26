//! Go: versão via mise; dependências no go.mod/go.sum do projeto, que já é o lock do Go.

use crate::adapter::{Adapter, Cx, RunEnv, check_hash_list, hash_files, is_word, split_at_sign};
use crate::config::LangConfig;
use crate::home;
use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

const FILES: &[&str] = &["go.mod", "go.sum"];

pub struct Go;

fn vars(cx: &Cx) -> Vec<(&'static str, OsString)> {
    let flags = std::env::var("GOFLAGS").unwrap_or_default();
    vec![
        // `go install` do projeto fica no projeto; só o cache de módulos é compartilhado.
        ("GOPATH", cx.dir.join("go").into()),
        ("GOMODCACHE", cx.home.dir.join("go-mod").into()),
        ("GOCACHE", cx.home.dir.join("go-build").into()),
        // O go.mod do projeto não pode fazer o Go baixar outra versão dele mesmo.
        ("GOTOOLCHAIN", "local".into()),
        // Cache gravável: sem isto o gc não conseguiria apagar as pastas.
        ("GOFLAGS", format!("{flags} -modcacherw").trim().into()),
    ]
}

fn go(cx: &Cx) -> Command {
    let mut c = home::clean_command(cx.home.tool_dir("go", cx.version).join("bin/go"));
    c.current_dir(cx.root).envs(vars(cx));
    if cx.offline {
        c.env("GOPROXY", "off");
    }
    c
}

impl Adapter for Go {
    fn official_source(&self) -> Option<&'static str> {
        Some("https://dl.google.com/go/")
    }

    fn lock_name(&self) -> &'static str {
        "go.sha256"
    }

    fn check_dep(&self, name: &str, spec: &str) -> Result<()> {
        if !is_word(name, "./_-~") || name.contains("..") || !(spec == "*" || is_word(spec, ".-+_")) {
            bail!("pacote Go inválido: {name:?} {spec:?}. Exemplo: github.com/google/uuid@v1.6.0");
        }
        Ok(())
    }

    fn split<'a>(&self, arg: &'a str) -> (&'a str, &'a str) {
        split_at_sign(arg)
    }

    fn manifests(&self) -> &'static [&'static str] {
        FILES
    }

    fn edit(&self, cx: &Cx, packages: &[String], remove: bool) -> Result<()> {
        if !cx.root.join("go.mod").is_file() {
            bail!("o projeto não tem go.mod. Crie com `polyenv run go mod init <nome-do-módulo>` e tente de novo.");
        }
        let args = packages.iter().map(|p| {
            if remove {
                format!("{}@none", split_at_sign(p).0)
            } else {
                p.clone()
            }
        });
        home::run(go(cx).arg("get").args(args)).context("não consegui alterar o go.mod")
    }

    fn has_deps(&self, root: &Path, _lc: &LangConfig) -> bool {
        root.join("go.mod").is_file()
    }

    fn lock(&self, cx: &Cx, _previous: Option<&str>) -> Result<String> {
        home::run(go(cx).args(["mod", "download"])).context("não consegui baixar as dependências Go")?;
        hash_files(cx.root, FILES)
    }

    fn check_lock(&self, text: &str) -> Result<()> {
        check_hash_list(text, FILES)
    }

    fn is_current(&self, root: &Path, lock: &str) -> Result<bool> {
        Ok(hash_files(root, FILES)? == lock)
    }

    fn install(&self, cx: &Cx, lock: &str) -> Result<()> {
        // O próprio Go confere cada módulo com o go.sum.
        home::run(go(cx).args(["mod", "download"])).context("não consegui baixar as dependências Go")?;
        if !self.is_current(cx.root, lock)? {
            bail!("o go.sum estava incompleto e foi atualizado. Rode `polyenv sync` de novo, sem --locked.");
        }
        Ok(())
    }

    fn installed(&self, _cx: &Cx) -> bool {
        true
    }

    fn run_env(&self, cx: &Cx) -> Result<RunEnv> {
        Ok(RunEnv {
            paths: vec![cx.home.tool_dir("go", cx.version).join("bin"), cx.dir.join("go/bin")],
            vars: vars(cx),
        })
    }
}
