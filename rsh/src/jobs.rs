//! Tabela de jobs, espera pelos filhos e posse do terminal.

use std::io::Write;
use std::os::fd::OwnedFd;

use nix::errno::Errno;
use nix::libc::{self, c_int};
use nix::sys::signal::{SigHandler, Signal, kill, killpg, raise};
use nix::sys::termios::{SetArg, Termios, tcgetattr, tcsetattr};
use nix::sys::wait::WaitPidFlag;
use nix::unistd::{Pid, getpgrp, setpgid, tcgetpgrp, tcsetpgrp};

use crate::shell::{Flow, Shell, Unwind};
use crate::{builtins, err, sys};

/// Sinais que o shell interativo ignora e os filhos recebem de volta, além de SIGTTOU, que
/// ignorado permite ao shell retomar o terminal estando em segundo plano.
const IGNORED: [Signal; 4] = [Signal::SIGQUIT, Signal::SIGTSTP, Signal::SIGTTIN, Signal::SIGTERM];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Running,
    Stopped,
    /// Status bruto de `waitpid`.
    Done(c_int),
}

pub struct Job {
    pub id: usize,
    pub procs: Vec<(Pid, State)>,
    pub text: String,
    /// Configuração do terminal quando o job foi parado (ex.: um editor).
    termios: Option<Termios>,
    /// O usuário já foi avisado de que o job parou.
    told_stopped: bool,
}

impl Job {
    /// Terminado quando todos terminam; parado quando os que restam estão parados.
    fn state(&self) -> State {
        if let Some(&(_, last)) = self.procs.last()
            && self.procs.iter().all(|(_, s)| matches!(s, State::Done(_)))
        {
            last
        } else if self.procs.iter().any(|(_, s)| *s == State::Running) {
            State::Running
        } else {
            State::Stopped
        }
    }

    fn pgid(&self) -> Pid {
        self.procs[0].0
    }

    fn describe(&self) -> String {
        match self.state() {
            State::Running => "Executando".into(),
            State::Stopped => "Parado".into(),
            State::Done(raw) => match exit_code(raw) {
                0 => "Concluído".into(),
                _ if libc::WIFSIGNALED(raw) => signal_name(raw),
                n => format!("Saiu com {n}"),
            },
        }
    }
}

fn exit_code(raw: c_int) -> i32 {
    if libc::WIFSIGNALED(raw) { 128 + libc::WTERMSIG(raw) } else { libc::WEXITSTATUS(raw) }
}

fn signal_name(raw: c_int) -> String {
    let n = libc::WTERMSIG(raw);
    Signal::try_from(n).map_or(format!("sinal {n}"), |s| s.as_str().into())
}

#[derive(Default)]
pub struct Jobs {
    pub list: Vec<Job>,
}

impl Jobs {
    pub fn add(&mut self, text: &str) -> usize {
        let id = self.list.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        self.list.push(Job { id, procs: vec![], text: text.into(), termios: None, told_stopped: false });
        id
    }

    pub fn get(&mut self, id: usize) -> Option<&mut Job> {
        self.list.iter_mut().find(|j| j.id == id)
    }

    fn mark(&mut self, pid: Pid, raw: c_int) {
        let state = if libc::WIFSTOPPED(raw) {
            State::Stopped
        } else if libc::WIFCONTINUED(raw) {
            State::Running
        } else {
            State::Done(raw)
        };
        // O kernel pode reaproveitar um PID: o processo que interessa é o que não terminou.
        let procs = self.list.iter_mut().flat_map(|j| j.procs.iter_mut());
        if let Some(p) = procs.into_iter().find(|p| p.0 == pid && !matches!(p.1, State::Done(_))) {
            p.1 = state;
        }
    }

    /// Job atual (`%+`): o último parado ou, se não houver, o último criado.
    fn current(&self) -> Option<usize> {
        let stopped = self.list.iter().rev().find(|j| j.state() == State::Stopped);
        stopped.or(self.list.last()).map(|j| j.id)
    }

    fn resolve(&self, spec: Option<&String>) -> Result<usize, String> {
        let Some(spec) = spec else {
            return self.current().ok_or("nenhum job atual".into());
        };
        let id = match spec.strip_prefix('%').unwrap_or(spec) {
            "" | "+" | "%" => self.current(),
            n => n.parse().ok(),
        };
        id.filter(|&id| self.list.iter().any(|j| j.id == id)).ok_or(format!("{spec}: job não encontrado"))
    }
}

impl Shell {
    /// Assume o terminal: grupo próprio, sinais de terminal ignorados e modo salvo.
    pub fn enable_job_control(&mut self) {
        let Ok(Some(tty)) = sys::save_fd(0) else { return };
        // Se fomos iniciados em segundo plano, para até alguém nos trazer para a frente.
        while tcgetpgrp(&tty).is_ok_and(|fg| fg != getpgrp()) {
            if killpg(getpgrp(), Signal::SIGTTIN).is_err() {
                break;
            }
        }
        sys::set_signals(&IGNORED, SigHandler::SigIgn);
        sys::set_signals(&[Signal::SIGTTOU], SigHandler::SigIgn);
        sys::catch_sigint();
        // Falha com EPERM se já somos líder de sessão; nesse caso já somos líder de grupo.
        let _ = setpgid(Pid::from_raw(0), Pid::from_raw(0));
        if let Err(e) = tcsetpgrp(&tty, getpgrp()) {
            err!("sem controle de jobs: {}", e.desc());
            return;
        }
        self.termios = tcgetattr(&tty).ok();
        self.tty = Some(tty);
        self.job_control = true;
    }

    /// No filho recém-criado: grupo, terminal e sinais. `leader` é o PID do primeiro
    /// processo do job (`None` se for este).
    pub fn enter_child(&mut self, leader: Option<Pid>, background: bool) {
        if self.job_control {
            // Os sinais voltam ao padrão antes de assumir o terminal. Na ordem inversa, um
            // Ctrl+C no intervalo cairia no handler herdado do shell e se perderia.
            sys::set_signals(&[Signal::SIGINT], SigHandler::SigDfl);
            sys::set_signals(&IGNORED, SigHandler::SigDfl);
            if sys::take_interrupt() {
                // Chegou antes da linha acima e o handler herdado o engoliu: repete.
                let _ = raise(Signal::SIGINT);
            }
            let me = Pid::this();
            // O pai faz o mesmo setpgid. Quem chegar primeiro resolve, sem corrida.
            let _ = setpgid(me, leader.unwrap_or(me));
            if let Some(tty) = self.tty.as_ref().filter(|_| !background) {
                let _ = tcsetpgrp(tty, leader.unwrap_or(me));
            }
            // Só este fica para o fim: ignorado, ele permite o tcsetpgrp acima.
            sys::set_signals(&[Signal::SIGTTOU], SigHandler::SigDfl);
        } else if background {
            // POSIX: sem controle de jobs, Ctrl+C não atinge comandos assíncronos.
            sys::set_signals(&[Signal::SIGINT, Signal::SIGQUIT], SigHandler::SigIgn);
        }
        // O runtime do Rust ignora SIGPIPE, e SIG_IGN sobreviveria ao execve.
        sys::set_signals(&[Signal::SIGPIPE], SigHandler::SigDfl);
        self.job_control = false;
        self.interactive = false;
    }

    /// Recolhe, sem bloquear, todos os filhos que mudaram de estado.
    pub fn reap(&mut self) {
        let flags = WaitPidFlag::WNOHANG | WaitPidFlag::WUNTRACED | WaitPidFlag::WCONTINUED;
        while let Ok(Some((pid, raw))) = sys::wait_child(flags) {
            self.jobs.mark(pid, raw);
        }
    }

    /// Lê o prompt com a coleta de zumbis ligada.
    pub fn while_reaping<T>(&mut self, body: impl FnOnce() -> T) -> T {
        let (result, reaped) = sys::reaping(body);
        for (pid, raw) in reaped {
            self.jobs.mark(pid, raw);
        }
        result
    }

    /// Avisa sobre jobs terminados ou parados e tira os terminados da tabela.
    pub fn notify(&mut self) {
        let current = self.jobs.current();
        for j in &mut self.jobs.list {
            let done = matches!(j.state(), State::Done(_));
            let stopped = j.state() == State::Stopped && !j.told_stopped;
            if self.interactive && (done || stopped) {
                let _ = writeln!(std::io::stderr(), "{}", line(j, current));
            }
            j.told_stopped |= stopped;
        }
        self.jobs.list.retain(|j| !matches!(j.state(), State::Done(_)));
    }

    /// Espera o job em primeiro plano terminar ou parar e retoma o terminal.
    pub fn wait_foreground(&mut self, id: usize) -> Flow {
        if let (true, Some(tty), Some(job)) = (self.job_control, &self.tty, self.jobs.get(id)) {
            // Daqui em diante, Ctrl+C vai direto para o job. O que veio antes chegou ao shell
            // e está na bandeira; repassa, senão o comando rodaria como se nada houvesse.
            let _ = tcsetpgrp(tty, job.pgid());
            if sys::take_interrupt() {
                let _ = killpg(job.pgid(), Signal::SIGINT);
            }
        }
        let flags = if self.job_control { WaitPidFlag::WUNTRACED } else { WaitPidFlag::empty() };
        let state = loop {
            let Some(job) = self.jobs.get(id) else { return Ok(1) };
            let state = job.state();
            if state != State::Running {
                break state;
            }
            match sys::wait_child(flags) {
                Ok(Some((pid, raw))) => self.jobs.mark(pid, raw),
                Ok(None) | Err(Errno::EINTR) => {}
                Err(e) => {
                    // ECHILD: alguém recolheu o filho por nós; o status se perdeu.
                    err!("waitpid: {}", e.desc());
                    self.jobs.list.retain(|j| j.id != id);
                    return Ok(127);
                }
            }
        };
        if let Some(tty) = self.tty.as_ref().filter(|_| self.job_control) {
            let _ = tcsetpgrp(tty, getpgrp());
            let now = tcgetattr(tty).ok();
            if matches!(state, State::Done(raw) if libc::WIFEXITED(raw)) {
                // Saiu por conta própria: mudanças como as do `stty` são intencionais.
                self.termios = now;
            } else {
                if let Some(t) = &self.termios {
                    let _ = tcsetattr(tty, SetArg::TCSADRAIN, t);
                }
                if let Some(job) = self.jobs.get(id) {
                    job.termios = now;
                }
            }
        }
        match state {
            State::Done(raw) => self.finish(id, raw),
            _ => {
                let current = self.jobs.current();
                if let Some(job) = self.jobs.get(id) {
                    job.told_stopped = true;
                    let _ = writeln!(std::io::stderr(), "\n{}", line(job, current));
                }
                if self.loop_depth > 0 {
                    // Senão, Ctrl+Z num laço só passaria para a próxima volta.
                    return Err(Unwind::Interrupt);
                }
                Ok(128 + Signal::SIGTSTP as i32)
            }
        }
    }

    fn finish(&mut self, id: usize, raw: c_int) -> Flow {
        let Some(i) = self.jobs.list.iter().position(|j| j.id == id) else { return Ok(1) };
        let job = self.jobs.list.remove(i);
        let interrupted = |s: &State| matches!(s, State::Done(r) if libc::WIFSIGNALED(*r) && libc::WTERMSIG(*r) == libc::SIGINT);
        if self.interactive && job.procs.iter().any(|(_, s)| interrupted(s)) {
            // Ctrl+C num comando cancela a linha toda, inclusive laços.
            return Err(Unwind::Interrupt);
        }
        if libc::WIFSIGNALED(raw) && ![libc::SIGINT, libc::SIGPIPE].contains(&libc::WTERMSIG(raw)) {
            err!("{}: terminado por {}", job.text, signal_name(raw));
        }
        Ok(exit_code(raw))
    }

    pub fn has_stopped_jobs(&self) -> bool {
        self.jobs.list.iter().any(|j| j.state() == State::Stopped)
    }

    /// Retoma um job parado, na frente ou no fundo.
    fn resume(&mut self, name: &str, args: &[String], foreground: bool) -> Flow {
        if !self.job_control {
            err!("{name}: sem controle de jobs");
            return Ok(1);
        }
        self.reap();
        let id = match self.jobs.resolve(args.first()) {
            Ok(id) => id,
            Err(e) => {
                err!("{name}: {e}");
                return Ok(1);
            }
        };
        let (Some(job), Some(tty)) = (self.jobs.get(id), self.tty.as_ref() as Option<&OwnedFd>) else {
            return Ok(1);
        };
        if matches!(job.state(), State::Done(_)) {
            err!("{name}: o job já terminou");
            return Ok(1);
        }
        let pgid = job.pgid();
        if foreground {
            builtins::print(name, format!("{}\n", job.text).as_bytes());
            let _ = tcsetpgrp(tty, pgid);
            if let Some(t) = &job.termios {
                let _ = tcsetattr(tty, SetArg::TCSADRAIN, t);
            }
        } else {
            builtins::print(name, format!("[{id}] {} &\n", job.text).as_bytes());
        }
        for (_, s) in &mut job.procs {
            if *s == State::Stopped {
                *s = State::Running;
            }
        }
        job.told_stopped = false;
        // PID negativo: o sinal vai para o grupo inteiro, ou seja, todo o pipeline.
        if let Err(e) = kill(Pid::from_raw(-pgid.as_raw()), Signal::SIGCONT) {
            err!("{name}: {}", e.desc());
        }
        if foreground { self.wait_foreground(id) } else { Ok(0) }
    }
}

fn line(j: &Job, current: Option<usize>) -> String {
    let mark = if current == Some(j.id) { '+' } else { ' ' };
    format!("[{}]{mark} {:<12} {}", j.id, j.describe(), j.text)
}

pub fn jobs(sh: &mut Shell, _: &[String]) -> Flow {
    sh.reap();
    let current = sh.jobs.current();
    let text: String = sh.jobs.list.iter().map(|j| line(j, current) + "\n").collect();
    sh.jobs.list.retain(|j| !matches!(j.state(), State::Done(_)));
    Ok(builtins::print("jobs", text.as_bytes()))
}

pub fn fg(sh: &mut Shell, args: &[String]) -> Flow {
    sh.resume("fg", args, true)
}

pub fn bg(sh: &mut Shell, args: &[String]) -> Flow {
    sh.resume("bg", args, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estados_e_job_atual() {
        let mut jobs = Jobs::default();
        let (a, b) = (jobs.add("a | b"), jobs.add("c"));
        let pid = Pid::from_raw;
        jobs.get(a).unwrap().procs = vec![(pid(10), State::Running), (pid(11), State::Running)];
        jobs.get(b).unwrap().procs = vec![(pid(12), State::Running)];
        assert_eq!(jobs.current(), Some(b));
        jobs.mark(pid(10), 0); // saiu com 0
        assert_eq!(jobs.get(a).unwrap().state(), State::Running);
        jobs.mark(pid(11), 0x137f); // parado por SIGSTOP
        assert_eq!(jobs.get(a).unwrap().state(), State::Stopped);
        assert_eq!(jobs.current(), Some(a));
        jobs.mark(pid(11), 0xffff); // continuado
        jobs.mark(pid(11), 0x0300); // saiu com 3
        assert_eq!(jobs.get(a).unwrap().state(), State::Done(0x0300));
        assert_eq!(jobs.resolve(Some(&"%2".into())), Ok(2));
        assert!(jobs.resolve(Some(&"%9".into())).is_err());
    }
}
