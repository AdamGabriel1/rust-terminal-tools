//! Único módulo com `unsafe`. O resto do crate é compilado com `deny(unsafe_code)`.
#![allow(unsafe_code)]

use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd, RawFd};

use nix::errno::Errno;
use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::sys::signal::{self, SigHandler, Signal};
use nix::unistd::{self, ForkResult, Pid};

/// Cria um filho que executa `body` e termina com o código devolvido por ela.
/// Só o pai retorna desta função.
pub fn fork_child(body: impl FnOnce() -> i32) -> nix::Result<Pid> {
    // SAFETY: depois de um fork, só a thread que o chamou existe no filho; travas de
    // outras threads ficariam presas. O rsh não cria threads (há um teste de integração
    // que confere isso), então o filho pode alocar memória e usar a biblioteca padrão.
    match unsafe { unistd::fork()? } {
        ForkResult::Parent { child } => Ok(child),
        ForkResult::Child => {
            let code = body();
            // SAFETY: `_exit` sempre pode ser chamada. Evita rodar no filho os
            // destrutores e handlers de saída que pertencem ao pai.
            unsafe { nix::libc::_exit(code) }
        }
    }
}

/// Volta sinais à ação padrão.
pub fn default_signals(signals: &[Signal]) {
    for &s in signals {
        // SAFETY: SIG_DFL não instala código nosso, logo não há handler que possa
        // violar as regras de async-signal-safety.
        let _ = unsafe { signal::signal(s, SigHandler::SigDfl) };
    }
}

/// Faz `target` apontar para o mesmo arquivo que `fd` e sobreviver ao execve.
pub fn dup_onto(fd: RawFd, target: RawFd) -> nix::Result<()> {
    // SAFETY: `fd` só é consultado durante a chamada. Se não estiver aberto, o kernel
    // responde EBADF, que é devolvido como erro.
    let src = unsafe { BorrowedFd::borrow_raw(fd) };
    if fd == target {
        // dup2 de um descritor sobre ele mesmo não faz nada, nem limpa o CLOEXEC.
        return fcntl(src, FcntlArg::F_SETFD(FdFlag::empty())).map(drop);
    }
    // SAFETY: dup2 só mexe na tabela de descritores. `target` não pertence a nenhum OwnedFd
    // vivo: o usuário só alcança 0 a 9 e as cópias salvas pelo shell ficam de 10 para cima.
    // Não uso nix::dup2_raw porque, na 0.31, ela entra em pânico quando dup2 falha
    // (cria o OwnedFd antes de checar o retorno).
    Errno::result(unsafe { nix::libc::dup2(fd, target) }).map(drop)
}

/// Copia `fd` para um número alto (>= 10), com CLOEXEC. `None` se `fd` está fechado.
pub fn save_fd(fd: RawFd) -> nix::Result<Option<OwnedFd>> {
    // SAFETY: como em `dup_onto`, um descritor fechado só produz EBADF.
    let src = unsafe { BorrowedFd::borrow_raw(fd) };
    match fcntl(src, FcntlArg::F_DUPFD_CLOEXEC(10)) {
        // SAFETY: F_DUPFD acabou de criar este descritor; ninguém mais é dono dele.
        Ok(n) => Ok(Some(unsafe { OwnedFd::from_raw_fd(n) })),
        Err(Errno::EBADF) => Ok(None),
        Err(e) => Err(e),
    }
}
