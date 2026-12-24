use std::ffi::CString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use nix::errno::Errno;
use nix::sys::signal::Signal;
use nix::sys::wait::{WaitStatus, waitpid};
use nix::unistd::{AccessFlags, access, execve};

use crate::parser::{Command, List, plain};
use crate::shell::{Flow, Shell};
use crate::{builtins, err, sys};

impl Shell {
    pub fn run_list(&mut self, list: &List) -> Flow {
        for Command::Simple(cmd) in list {
            let args: Vec<String> = cmd.words.iter().map(plain).collect();
            self.status = match builtins::find(&args[0]) {
                Some(f) => f(self, &args[1..])?,
                None => run_external(self, &args),
            };
        }
        Ok(self.status)
    }
}

fn run_external(sh: &Shell, args: &[String]) -> i32 {
    let child = sys::fork_child(|| {
        // O runtime do Rust ignora SIGPIPE, e SIG_IGN sobreviveria ao execve.
        sys::default_signals(&[Signal::SIGPIPE]);
        exec_program(sh, args)
    });
    let pid = match child {
        Ok(pid) => pid,
        Err(e) => {
            err!("fork: {}", e.desc());
            return 1;
        }
    };
    loop {
        match waitpid(pid, None) {
            Ok(WaitStatus::Exited(_, code)) => return code,
            Ok(WaitStatus::Signaled(_, sig, _)) => return 128 + sig as i32,
            Ok(_) | Err(Errno::EINTR) => {}
            Err(e) => {
                err!("waitpid: {}", e.desc());
                return 1;
            }
        }
    }
}

/// Substitui o processo atual. Só retorna (com o código de erro POSIX) se falhar.
fn exec_program(sh: &Shell, args: &[String]) -> i32 {
    let path = match find_program(&args[0], sh.get("PATH").unwrap_or_default()) {
        Ok(p) => p,
        Err((msg, code)) => {
            err!("{}: {msg}", args[0]);
            return code;
        }
    };
    let argv: Result<Vec<CString>, _> = args.iter().map(|a| CString::new(a.as_str())).collect();
    let (Ok(argv), Ok(path)) = (argv, CString::new(path.into_os_string().into_vec())) else {
        err!("{}: argumento contém byte nulo", args[0]);
        return 126;
    };
    let Err(e) = execve(&path, &argv, &sh.env());
    err!("{}: {}", args[0], e.desc());
    126
}

/// Regra POSIX: nome com `/` é caminho; senão, procura em cada diretório do PATH.
/// 127 = não encontrado, 126 = encontrado mas não executável.
fn find_program(name: &str, path: &str) -> Result<PathBuf, (&'static str, i32)> {
    let candidates: Vec<PathBuf> = if name.contains('/') {
        vec![name.into()]
    } else if name.is_empty() {
        vec![]
    } else {
        // Entrada vazia no PATH significa o diretório atual.
        path.split(':')
            .map(|d| PathBuf::from(if d.is_empty() { "." } else { d }).join(name))
            .collect()
    };
    let mut failure = ("comando não encontrado", 127);
    for p in candidates {
        if p.is_dir() {
            if name.contains('/') {
                failure = ("é um diretório", 126);
            }
        } else if access(&p, AccessFlags::X_OK).is_ok() {
            return Ok(p);
        } else if p.exists() {
            failure = ("permissão negada", 126);
        }
    }
    Err(failure)
}
