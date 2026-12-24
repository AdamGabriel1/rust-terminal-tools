//! Redirecionamentos: abre os arquivos e troca os descritores do processo atual.

use std::io::Write;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};

use nix::fcntl::{OFlag, open};
use nix::sys::stat::Mode;

use crate::lexer::RedirOp;
use crate::sys;

/// Aplica um redirecionamento já expandido ao processo atual.
pub fn apply(fd: RawFd, op: RedirOp, target: &str) -> Result<(), String> {
    let flags = match op {
        RedirOp::Read => OFlag::O_RDONLY,
        RedirOp::Write => OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_TRUNC,
        RedirOp::Append => OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_APPEND,
        RedirOp::Dup => {
            let src = match target.parse::<RawFd>() {
                Ok(n) if (0..=9).contains(&n) => n,
                _ => return Err(format!("{target}: descritor inválido (use 0 a 9)")),
            };
            return sys::dup_onto(src, fd).map_err(|e| format!("{target}: {}", e.desc()));
        }
    };
    // 0666: a umask do usuário tira o que for preciso.
    let file = open(target, flags | OFlag::O_CLOEXEC, Mode::from_bits_truncate(0o666))
        .map_err(|e| format!("{target}: {}", e.desc()))?;
    sys::dup_onto(file.as_raw_fd(), fd).map_err(|e| e.desc().to_string())?;
    if file.as_raw_fd() == fd {
        // O open já caiu no número certo: é o próprio descritor de destino, não pode fechar.
        std::mem::forget(file);
    }
    Ok(())
}

/// Descritores originais do shell, devolvidos ao lugar no `drop`.
#[derive(Default)]
pub struct Saved(Vec<(RawFd, Option<OwnedFd>)>);

impl Saved {
    pub fn save(&mut self, fd: RawFd) -> Result<(), String> {
        let copy = sys::save_fd(fd).map_err(|e| e.desc().to_string())?;
        self.0.push((fd, copy));
        Ok(())
    }
}

impl Drop for Saved {
    fn drop(&mut self) {
        let _ = std::io::stdout().flush();
        while let Some((fd, copy)) = self.0.pop() {
            let _ = match copy {
                Some(c) => sys::dup_onto(c.as_raw_fd(), fd),
                None => nix::unistd::close(fd),
            };
        }
    }
}
