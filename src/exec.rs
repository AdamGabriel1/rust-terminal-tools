//! Executa a AST: processos, pipes, redirecionamentos e builtins.

use std::ffi::CString;
use std::io::Write;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use nix::errno::Errno;
use nix::fcntl::OFlag;
use nix::unistd::{AccessFlags, access, execve, pipe2, setpgid};

use crate::builtins::Builtin;
use crate::jobs::State;
use crate::lexer::{RedirOp, Word};
use crate::parser::{
    AndOr, Command, Compound, Connector, List, Pipeline, Redirect, Simple, as_assignment, plain,
};
use crate::redirect::Saved;
use crate::shell::{Flow, Shell, Unwind, Var};
use crate::{builtins, err, redirect, sys};

impl Shell {
    pub fn run_list(&mut self, list: &List) -> Flow {
        for and_or in list {
            self.run_and_or(and_or)?;
        }
        Ok(self.status)
    }

    fn run_and_or(&mut self, a: &AndOr) -> Flow {
        self.reap();
        if self.interactive && sys::take_interrupt() {
            return Err(Unwind::Interrupt);
        }
        if a.background {
            self.status = self.run_background(a);
            return Ok(self.status);
        }
        self.status = self.run_pipeline(&a.first)?;
        for (op, pipeline) in &a.rest {
            if (*op == Connector::And) == (self.status == 0) {
                self.status = self.run_pipeline(pipeline)?;
            }
        }
        Ok(self.status)
    }

    fn run_background(&mut self, a: &AndOr) -> i32 {
        let cmds = &a.first.commands;
        let started = if a.rest.is_empty() {
            self.start_job(&a.text, cmds.len(), true, |sh, i| sh.run_command(&cmds[i], "", true))
        } else {
            // `a && b &`: um subprocesso executa a lista inteira.
            let list = AndOr { background: false, ..a.clone() };
            self.start_job(&a.text, 1, true, |sh, _| sh.run_and_or(&list))
        };
        let Some(id) = started else { return 1 };
        self.last_bg = self.jobs.get(id).and_then(|j| Some(j.procs.last()?.0));
        if let Some(pid) = self.last_bg.filter(|_| self.interactive) {
            let _ = writeln!(std::io::stderr(), "[{id}] {pid}");
        }
        0
    }

    fn run_pipeline(&mut self, p: &Pipeline) -> Flow {
        let status = match p.commands.as_slice() {
            [cmd] => self.run_command(cmd, &p.text, false),
            cmds => self.run_job(&p.text, cmds.len(), |sh, i| sh.run_command(&cmds[i], "", true)),
        }?;
        Ok(if p.negated { (status == 0) as i32 } else { status })
    }

    /// Cria um job em primeiro plano e espera por ele.
    fn run_job(&mut self, text: &str, n: usize, body: impl Fn(&mut Shell, usize) -> Flow) -> Flow {
        match self.start_job(text, n, false, body) {
            Some(id) => self.wait_foreground(id),
            None => Ok(1),
        }
    }

    /// Cria `n` processos ligados por pipes; o i-ésimo executa `body(i)`.
    fn start_job(
        &mut self,
        text: &str,
        n: usize,
        background: bool,
        body: impl Fn(&mut Shell, usize) -> Flow,
    ) -> Option<usize> {
        let id = self.jobs.add(text);
        let mut leader = None;
        let mut input: Option<OwnedFd> = None;
        for i in 0..n {
            let pipe = if i + 1 == n { Ok(None) } else { pipe2(OFlag::O_CLOEXEC).map(Some) };
            let child = pipe.and_then(|p| {
                let (next_input, output) = p.unzip();
                let pid = sys::fork_child(|| {
                    self.enter_child(leader, background);
                    self.child_main(input.as_ref(), output.as_ref(), background && i == 0, |sh| body(sh, i))
                })?;
                Ok((pid, next_input))
            });
            let (pid, next_input) = match child {
                Ok(c) => c,
                Err(e) => {
                    err!("não foi possível criar o processo: {}", e.desc());
                    drop(input);
                    // Os que já existem veem os pipes fechados e terminam; é preciso recolhê-los.
                    if leader.is_some() {
                        let _ = self.wait_foreground(id);
                    } else {
                        self.jobs.list.retain(|j| j.id != id);
                    }
                    return None;
                }
            };
            if self.job_control {
                let _ = setpgid(pid, leader.unwrap_or(pid));
            }
            leader.get_or_insert(pid);
            if let Some(job) = self.jobs.get(id) {
                job.procs.push((pid, State::Running));
            }
            // O pai fecha aqui a entrada antiga e a ponta de escrita (drop). Se ficasse com
            // a de escrita aberta, o leitor nunca veria fim de arquivo.
            input = next_input;
        }
        Some(id)
    }

    /// Corpo de um processo filho, depois de acertados grupo e sinais.
    fn child_main(
        &mut self,
        input: Option<&OwnedFd>,
        output: Option<&OwnedFd>,
        detached: bool,
        body: impl FnOnce(&mut Shell) -> Flow,
    ) -> i32 {
        // POSIX: sem controle de jobs, um comando assíncrono não disputa a entrada do shell.
        if detached && self.tty.is_none() {
            let _ = redirect::apply(0, RedirOp::Read, "/dev/null");
        }
        for (fd, target) in [(input, 0), (output, 1)] {
            if let Some(Err(e)) = fd.map(|f| sys::dup_onto(f.as_raw_fd(), target)) {
                return report(format!("pipe: {}", e.desc()));
            }
        }
        match body(self) {
            Ok(code) | Err(Unwind::Exit(code)) => code,
            Err(Unwind::Interrupt) => 130,
            // `break` num pipe só encerra o subprocesso.
            Err(Unwind::Break(_) | Unwind::Continue(_)) => 0,
        }
    }

    /// `in_child`: já estamos num processo só deste comando, que pode ser substituído.
    fn run_command(&mut self, cmd: &Command, text: &str, in_child: bool) -> Flow {
        let simple = match cmd {
            Command::Simple(s) => s,
            Command::Compound(c, redirects) => {
                let mut saved = Saved::default();
                return match self.redirect(redirects, Some(&mut saved)) {
                    Ok(()) => self.run_compound(c),
                    Err(e) => Ok(report(e)),
                };
            }
        };
        let args = self.expand_args(&simple.words);
        if let Some(name) = args.first() {
            return match builtins::find(name) {
                Some(f) => self.run_builtin(f, &args[1..], simple),
                None if in_child => Ok(self.run_external(&args, simple)),
                None => self.run_job(text, 1, |sh, _| Ok(sh.run_external(&args, simple))),
            };
        }
        // Só atribuições e redirecionamentos: `X=1`, `> arq`.
        for (name, value) in &simple.assigns {
            let v = self.expand_single(value, true);
            self.set(name, v);
        }
        let mut saved = Saved::default();
        Ok(self.redirect(&simple.redirects, Some(&mut saved)).map_or_else(report, |()| 0))
    }

    fn run_compound(&mut self, c: &Compound) -> Flow {
        match c {
            Compound::If { branches, otherwise } => {
                for (cond, body) in branches {
                    if self.run_list(cond)? == 0 {
                        return self.run_list(body);
                    }
                }
                otherwise.as_ref().map_or(Ok(0), |body| self.run_list(body))
            }
            Compound::While { cond, body } => {
                let mut status = 0;
                while self.iterate(|sh| {
                    let go = sh.run_list(cond)? == 0;
                    if go {
                        status = sh.run_list(body)?;
                    }
                    Ok(go)
                })? {}
                Ok(status)
            }
            Compound::For { var, words, body } => {
                let items = match words {
                    Some(w) => self.expand_words(w),
                    None => self.params[1..].to_vec(),
                };
                let mut status = 0;
                for item in items {
                    self.set(var, item);
                    let go = self.iterate(|sh| {
                        status = sh.run_list(body)?;
                        Ok(true)
                    })?;
                    if !go {
                        break;
                    }
                }
                Ok(status)
            }
        }
    }

    /// Uma volta de laço. Devolve se o laço continua, já tratando `break` e `continue`.
    fn iterate(&mut self, turn: impl FnOnce(&mut Shell) -> Result<bool, Unwind>) -> Result<bool, Unwind> {
        self.loop_depth += 1;
        let result = turn(self);
        self.loop_depth -= 1;
        match result {
            Err(Unwind::Break(1)) => Ok(false),
            Err(Unwind::Continue(1)) => Ok(true),
            Err(Unwind::Break(n)) => Err(Unwind::Break(n - 1)),
            Err(Unwind::Continue(n)) => Err(Unwind::Continue(n - 1)),
            other => other,
        }
    }

    /// `export A=$B` não separa o valor em campos (regra de "declaration utility" do POSIX).
    fn expand_args(&self, words: &[Word]) -> Vec<String> {
        if words.first().is_none_or(|w| plain(w) != "export") {
            return self.expand_words(words);
        }
        let expand = |w| match as_assignment(w) {
            Some((name, value)) => vec![format!("{name}={}", self.expand_single(&value, true))],
            None => self.expand_word(w),
        };
        words.iter().flat_map(expand).collect()
    }

    /// Roda no próprio shell; redirecionamentos e atribuições são desfeitos no fim.
    fn run_builtin(&mut self, f: Builtin, args: &[String], simple: &Simple) -> Flow {
        let mut saved = Saved::default();
        if let Err(e) = self.redirect(&simple.redirects, Some(&mut saved)) {
            return Ok(report(e));
        }
        let mut old = Vec::new();
        for (name, value) in &simple.assigns {
            let v = self.expand_single(value, true);
            old.push((name, self.vars.remove(name)));
            self.set(name, v);
        }
        let flow = f(self, args);
        for (name, var) in old.into_iter().rev() {
            match var {
                Some(v) => self.vars.insert(name.clone(), v),
                None => self.vars.remove(name),
            };
        }
        flow
    }

    /// Só em processo filho: termina em execve ou devolve o código de erro.
    fn run_external(&mut self, args: &[String], simple: &Simple) -> i32 {
        if let Err(e) = self.redirect(&simple.redirects, None) {
            return report(e);
        }
        for (name, value) in &simple.assigns {
            let v = self.expand_single(value, true);
            self.vars.insert(name.clone(), Var { value: Some(v), exported: true });
        }
        exec_program(self, args)
    }

    /// Aplica em ordem: `>f 2>&1` e `2>&1 >f` são diferentes. No shell é preciso
    /// salvar os originais; num filho, não.
    fn redirect(&mut self, rs: &[Redirect], mut saved: Option<&mut Saved>) -> Result<(), String> {
        for r in rs {
            if let Some(s) = &mut saved {
                s.save(r.fd)?;
            }
            redirect::apply(r.fd, r.op, &self.expand_single(&r.target, false))?;
        }
        Ok(())
    }
}

fn report(e: String) -> i32 {
    err!("{e}");
    1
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
    let env = sh.env();
    let Err(e) = execve(&path, &argv, &env);
    if e == Errno::ENOEXEC {
        // Texto executável sem `#!`: POSIX manda interpretar como script. Usamos o próprio rsh.
        let mut again = vec![c"rsh".to_owned(), path];
        again.extend(argv.into_iter().skip(1));
        let _ = execve(c"/proc/self/exe", &again, &env);
    }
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
        path.split(':').map(|d| PathBuf::from(if d.is_empty() { "." } else { d }).join(name)).collect()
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
