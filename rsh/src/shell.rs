//! Estado do shell: variáveis, diretório atual, status e jobs.

use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use nix::sys::termios::Termios;
use nix::unistd::Pid;

use crate::jobs::Jobs;

pub struct Var {
    /// `None`: marcada com `export NOME`, mas ainda sem valor.
    pub value: Option<String>,
    pub exported: bool,
}

/// O que interrompe a execução normal. Sobe com `?` até quem sabe tratar.
#[derive(Debug, PartialEq)]
pub enum Unwind {
    Exit(i32),
    /// Ctrl+C no modo interativo: volta ao prompt.
    Interrupt,
    /// Quantos laços ainda falta atravessar.
    Break(usize),
    Continue(usize),
}

pub type Flow = Result<i32, Unwind>;

pub struct Shell {
    pub vars: BTreeMap<String, Var>,
    /// Ambiente herdado que não é UTF-8 ou não é nome válido: só é repassado aos filhos.
    raw_env: Vec<(OsString, OsString)>,
    pub cwd: PathBuf,
    /// Valor de `$?`.
    pub status: i32,
    /// `$0`, `$1`, ... Nunca vazio.
    pub params: Vec<String>,
    /// `$$` e `$!`
    pub pid: Pid,
    pub last_bg: Option<Pid>,
    pub jobs: Jobs,
    /// Há um usuário no terminal: mostra avisos e trata Ctrl+C.
    pub interactive: bool,
    /// Cada job ganha um grupo de processos e a posse do terminal.
    pub job_control: bool,
    pub tty: Option<OwnedFd>,
    pub termios: Option<Termios>,
    pub loop_depth: usize,
    /// Já avisou, no comando anterior, que há jobs parados.
    pub exit_warned: bool,
}

impl Shell {
    pub fn new() -> Shell {
        let mut vars = BTreeMap::new();
        let mut raw_env = Vec::new();
        for (k, v) in std::env::vars_os() {
            match (k.to_str(), v.to_str()) {
                (Some(k), Some(v)) if is_name(k) => {
                    vars.insert(k.into(), Var { value: Some(v.into()), exported: true });
                }
                _ => raw_env.push((k, v)),
            }
        }
        let real = std::env::current_dir().unwrap_or_else(|_| "/".into());
        // $PWD pode conter links simbólicos; só vale se apontar mesmo para o diretório atual.
        let cwd = std::env::var_os("PWD")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.canonicalize().is_ok_and(|c| c == real))
            .unwrap_or(real);
        let mut sh = Shell {
            vars,
            raw_env,
            cwd,
            status: 0,
            params: vec!["rsh".into()],
            pid: Pid::this(),
            last_bg: None,
            jobs: Jobs::default(),
            interactive: false,
            job_control: false,
            tty: None,
            termios: None,
            loop_depth: 0,
            exit_warned: false,
        };
        sh.set("PWD", sh.cwd.to_string_lossy().into_owned());
        sh.vars.entry("PWD".into()).and_modify(|v| v.exported = true);
        sh
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars.get(name)?.value.as_deref()
    }

    pub fn set(&mut self, name: &str, value: String) {
        self.vars.entry(name.into()).or_insert(Var { value: None, exported: false }).value = Some(value);
    }

    pub fn env(&self) -> Vec<CString> {
        let ours = self
            .vars
            .iter()
            .filter(|(_, v)| v.exported)
            .filter_map(|(k, v)| Some(format!("{k}={}", v.value.as_ref()?).into_bytes()));
        let raw = self.raw_env.iter().cloned().map(|(mut k, v)| {
            k.push("=");
            k.push(v);
            k.into_vec()
        });
        ours.chain(raw).filter_map(|s| CString::new(s).ok()).collect()
    }
}

/// Nome de variável válido em POSIX.
pub fn is_name(s: &str) -> bool {
    s.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && s.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
}
