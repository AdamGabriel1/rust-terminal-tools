#![allow(dead_code)]
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub struct Out {
    pub out: String,
    pub err: String,
    pub code: i32,
}

/// Diretório temporário exclusivo do teste, apagado no fim.
pub struct Tmp(pub PathBuf);
impl Tmp {
    pub fn new(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("rsh-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p.canonicalize().unwrap())
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn feed(mut cmd: Command, script: &str) -> Out {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // O shell pode sair (exit) antes de ler tudo; EPIPE aqui é normal.
    let _ = child.stdin.take().unwrap().write_all(script.as_bytes());
    let o = child.wait_with_output().unwrap();
    Out {
        out: String::from_utf8_lossy(&o.stdout).into(),
        err: String::from_utf8_lossy(&o.stderr).into(),
        code: o.status.code().unwrap_or(-1),
    }
}

/// Roda o script no rsh pela entrada padrão.
pub fn rsh(script: &str) -> Out {
    feed(Command::new(env!("CARGO_BIN_EXE_rsh")), script)
}

pub fn rsh_in(dir: &Tmp, script: &str) -> Out {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rsh"));
    c.current_dir(&dir.0).env("PWD", &dir.0);
    feed(c, script)
}

pub fn rsh_c(script: &str) -> Out {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rsh"));
    c.args(["-c", script]);
    feed(c, "")
}
