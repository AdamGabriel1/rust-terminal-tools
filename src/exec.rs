use std::ffi::CString;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use nix::errno::Errno;
use nix::fcntl::OFlag;
use nix::sys::signal::Signal;
use nix::sys::wait::{WaitStatus, waitpid};
use nix::unistd::{AccessFlags, Pid, access, execve, pipe2};

use crate::parser::{Command, List, Pipeline, Redirect, plain};
use crate::redirect::Saved;
use crate::shell::{Flow, Shell, Unwind};
use crate::{builtins, err, redirect, sys};

impl Shell {
    pub fn run_list(&mut self, list: &List) -> Flow {
        for pipeline in list {
            self.status = self.run_pipeline(pipeline)?;
        }
        Ok(self.status)
    }

    fn run_pipeline(&mut self, p: &Pipeline) -> Flow {
        if let [cmd] = p.commands.as_slice() {
            return self.run_command(cmd, false);
        }
        let mut pids = Vec::new();
        let mut input: Option<OwnedFd> = None;
        let mut failed = false;
        for (i, cmd) in p.commands.iter().enumerate() {
            let (next_input, output) = if i + 1 == p.commands.len() {
                (None, None)
            } else {
                match pipe2(OFlag::O_CLOEXEC) {
                    Ok((r, w)) => (Some(r), Some(w)),
                    Err(e) => {
                        err!("pipe: {}", e.desc());
                        failed = true;
                        break;
                    }
                }
            };
            match self.spawn(cmd, input.as_ref(), output.as_ref()) {
                Some(pid) => pids.push(pid),
                None => {
                    failed = true;
                    break;
                }
            }
            // O pai fecha aqui a entrada antiga e a ponta de escrita (drop). Se ficasse com
            // a de escrita aberta, o leitor nunca veria fim de arquivo.
            input = next_input;
        }
        drop(input);
        let last = pids.iter().fold(0, |_, &pid| wait_for(pid));
        Ok(if failed { 1 } else { last })
    }

    /// Cria um processo para `cmd`, com stdin/stdout ligados aos pipes indicados.
    fn spawn(&mut self, cmd: &Command, input: Option<&OwnedFd>, output: Option<&OwnedFd>) -> Option<Pid> {
        let child = sys::fork_child(|| {
            // O runtime do Rust ignora SIGPIPE, e SIG_IGN sobreviveria ao execve.
            sys::default_signals(&[Signal::SIGPIPE]);
            for (fd, target) in [(input, 0), (output, 1)] {
                if let Some(Err(e)) = fd.map(|f| sys::dup_onto(f.as_raw_fd(), target)) {
                    err!("pipe: {}", e.desc());
                    return 1;
                }
            }
            match self.run_command(cmd, true) {
                Ok(code) | Err(Unwind::Exit(code)) => code,
            }
        });
        child.map_err(|e| err!("fork: {}", e.desc())).ok()
    }

    /// `in_child`: já estamos num processo só deste comando, que pode ser substituído.
    fn run_command(&mut self, cmd: &Command, in_child: bool) -> Flow {
        let Command::Simple(simple) = cmd;
        let args: Vec<String> = simple.words.iter().map(plain).collect();
        let builtin = args.first().map(|a| builtins::find(a));
        if let Some(None) = builtin {
            if !in_child {
                return Ok(self.spawn(cmd, None, None).map_or(1, wait_for));
            }
            if let Err(e) = self.redirect(&simple.redirects, None) {
                err!("{e}");
                return Ok(1);
            }
            return Ok(exec_program(self, &args));
        }
        // Builtin ou só redirecionamentos (`> arq`): roda no shell e depois desfaz.
        let mut saved = Saved::default();
        if let Err(e) = self.redirect(&simple.redirects, Some(&mut saved)) {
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

fn wait_for(pid: Pid) -> i32 {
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
