//! Um terminal de mentira: o rsh roda nele como se houvesse uma pessoa digitando.
#![allow(dead_code)]
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub struct Pty {
    tty: File,
    rx: Receiver<Vec<u8>>,
    pub child: Child,
    pub seen: String,
}

/// O rustyline liga o "bracketed paste" uma vez por prompt e desliga quando a linha é aceita.
/// São marcas mais confiáveis que o texto do prompt, que pode ser redesenhado.
pub const PROMPT: &str = "\x1b[?2004h";
const ACCEPTED: &str = "\x1b[?2004l";

impl Pty {
    pub fn start(home: &std::path::Path) -> Pty {
        let size = nix::pty::Winsize { ws_row: 40, ws_col: 200, ws_xpixel: 0, ws_ypixel: 0 };
        let pty = nix::pty::openpty(&size, None).unwrap();
        let slave = File::from(pty.slave);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rsh"));
        cmd.env("HOME", home).env("TERM", "xterm").env_remove("HISTFILE").env("PWD", home).current_dir(home);
        cmd.stdin(Stdio::from(slave.try_clone().unwrap()));
        cmd.stdout(Stdio::from(slave.try_clone().unwrap())).stderr(Stdio::from(slave));
        // SAFETY: entre fork e exec só há duas chamadas de sistema diretas.
        unsafe {
            cmd.pre_exec(|| {
                nix::unistd::setsid()?;
                nix::errno::Errno::result(nix::libc::ioctl(0, nix::libc::TIOCSCTTY, 0))?;
                Ok(())
            });
        }
        let child = cmd.spawn().unwrap();
        drop(cmd); // fecha as cópias do lado escravo
        let tty = File::from(pty.master);
        let mut reader = tty.try_clone().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut p = Pty { tty, rx, child, seen: String::new() };
        p.wait(PROMPT);
        p
    }

    pub fn send(&mut self, s: &str) {
        self.tty.write_all(s.as_bytes()).unwrap();
    }

    /// Espera `text` aparecer e devolve o que veio até ali. Consome a saída.
    pub fn wait(&mut self, text: &str) -> String {
        let found = self.wait_for(text, Duration::from_secs(8));
        found.unwrap_or_else(|| panic!("esperando {text:?}; tela: {:?}", self.seen))
    }

    fn wait_for(&mut self, text: &str, limit: Duration) -> Option<String> {
        let end = Instant::now() + limit;
        loop {
            if let Some(i) = self.seen.find(text) {
                let rest = self.seen.split_off(i + text.len());
                return Some(std::mem::replace(&mut self.seen, rest));
            }
            let left = end.saturating_duration_since(Instant::now());
            self.seen += &String::from_utf8_lossy(&self.rx.recv_timeout(left).ok()?);
        }
    }

    /// Ctrl+C, até o próximo prompt. O kernel envia o sinal e só depois descarta a saída
    /// pendente do terminal, então um prompt rápido pode sumir. Nesse caso, o que vale é não
    /// haver filho vivo, e um Enter pede outro prompt.
    pub fn interrupt(&mut self) -> String {
        self.send("\x03");
        if let Some(out) = self.wait_for(PROMPT, Duration::from_secs(2)) {
            return out;
        }
        let kids = children(self.child.id());
        assert!(kids.is_empty(), "Ctrl+C perdido: {kids:?}; tela: {:?}", self.seen);
        self.send("\r");
        self.wait(PROMPT)
    }

    /// Digita uma linha e devolve a saída até o próximo prompt.
    pub fn run(&mut self, line: &str) -> String {
        self.send(&format!("{line}\r"));
        self.wait(ACCEPTED);
        self.wait(PROMPT)
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Filhos de `pid` com o estado de cada um (R, S, T, Z...), lidos de /proc.
pub fn children(pid: u32) -> Vec<(u32, char)> {
    let mut v = Vec::new();
    for e in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
        let Some((head, tail)) = stat.rsplit_once(") ") else { continue };
        let mut f = tail.split(' ');
        let state = f.next().unwrap().chars().next().unwrap();
        if f.next().unwrap().parse::<u32>() == Ok(pid) {
            v.push((head.split(' ').next().unwrap().parse().unwrap(), state));
        }
    }
    v
}

/// Espera o shell ter `n` filhos, já com o programa carregado e todos num dos `states`.
/// Pausas fixas falhariam numa máquina ocupada.
pub fn wait_children(pid: u32, n: usize, states: &str) -> Vec<(u32, char)> {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        let kids = children(pid);
        let loaded = |k: &(u32, char)| {
            std::fs::read_to_string(format!("/proc/{}/comm", k.0)).is_ok_and(|c| c.trim() != "rsh")
        };
        if kids.len() == n && kids.iter().all(|k| states.contains(k.1) && loaded(k)) {
            return kids;
        }
        assert!(Instant::now() < end, "esperando {n} filhos em {states:?}: {kids:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
