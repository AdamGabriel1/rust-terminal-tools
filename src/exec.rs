use std::ffi::CString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use nix::errno::Errno;
use nix::sys::signal::Signal;
use nix::sys::wait::{WaitStatus, waitpid};
use nix::unistd::{AccessFlags, access, execve};

use crate::parser::{Command, List, Redirect, Simple, plain};
use crate::redirect::Saved;
use crate::shell::{Flow, Shell};
use crate::{builtins, err, redirect, sys};

impl Shell {
    pub fn run_list(&mut self, list: &List) -> Flow {
        for Command::Simple(cmd) in list {
            self.status = self.run_simple(cmd)?;
        }
        Ok(self.status)
    }

    fn run_simple(&mut self, cmd: &Simple) -> Flow {
        let args: Vec<String> = cmd.words.iter().map(plain).collect();
        let builtin = args.first().map(|a| builtins::find(a));
        if let Some(None) = builtin {
            return Ok(run_external(self, &args, &cmd.redirects));
        }
        // Builtin ou só redirecionamentos (`> arq`): roda no shell e depois desfaz.
        let mut saved = Saved::default();
        if let Err(e) = self.redirect(&cmd.redirects, Some(&mut saved)) {
            err!("{e}");
            return Ok(1);
        }
        match builtin.flatten() {
            Some(f) => f(self, &args[1..]),
            None => Ok(0),
        }
    }

    /// Aplica em ordem: `>f 2>&1` e `2>&1 >f` são diferentes. No shell é preciso
    /// salvar os originais; num filho, não.
    fn redirect(&mut self, rs: &[Redirect], mut saved: Option<&mut Saved>) -> Result<(), String> {
        for r in rs {
            if let Some(s) = &mut saved {
                s.save(r.fd)?;
            }
            redirect::apply(r.fd, r.op, &plain(&r.target))?;
        }
        Ok(())
    }
}

fn run_external(sh: &mut Shell, args: &[String], redirects: &[Redirect]) -> i32 {
    let child = sys::fork_child(|| {
        // O runtime do Rust ignora SIGPIPE, e SIG_IGN sobreviveria ao execve.
        sys::default_signals(&[Signal::SIGPIPE]);
        if let Err(e) = sh.redirect(redirects, None) {
            err!("{e}");
            return 1;
        }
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
