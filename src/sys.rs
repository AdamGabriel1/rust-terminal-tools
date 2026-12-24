//! Único módulo com `unsafe`. O resto do crate é compilado com `deny(unsafe_code)`.
#![allow(unsafe_code)]

use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use nix::errno::Errno;
use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::libc::c_int;
use nix::sys::signal::{self, SaFlags, SigAction, SigHandler, SigSet, Signal};
use nix::sys::wait::WaitPidFlag;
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

/// Troca a ação de sinais por SIG_DFL ou SIG_IGN.
pub fn set_signals(signals: &[Signal], action: SigHandler) {
    debug_assert!(matches!(action, SigHandler::SigDfl | SigHandler::SigIgn));
    for &s in signals {
        // SAFETY: SIG_DFL e SIG_IGN não executam código nosso, logo não há handler que
        // possa violar as regras de async-signal-safety.
        let _ = unsafe { signal::signal(s, action) };
    }
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigint(_: c_int) {
    INTERRUPTED.store(true, Ordering::Relaxed);
}

/// Ctrl+C no shell interativo só levanta uma bandeira, consultada entre comandos.
pub fn catch_sigint() {
    let action = SigAction::new(SigHandler::Handler(on_sigint), SaFlags::empty(), SigSet::empty());
    // SAFETY: o handler só grava num atômico, o que é async-signal-safe.
    let _ = unsafe { signal::sigaction(Signal::SIGINT, &action) };
}

/// Lê e abaixa a bandeira de Ctrl+C.
pub fn take_interrupt() -> bool {
    INTERRUPTED.swap(false, Ordering::Relaxed)
}

/// Espera qualquer filho mudar de estado. `None`: com WNOHANG, nenhum mudou.
/// O status vem bruto porque o `waitpid` do nix devolve erro para sinais de tempo real,
/// e o filho já teria sido recolhido.
pub fn wait_child(flags: WaitPidFlag) -> nix::Result<Option<(Pid, c_int)>> {
    let mut status = 0;
    // SAFETY: `status` é um inteiro válido durante toda a chamada.
    let pid = Errno::result(unsafe { nix::libc::waitpid(-1, &mut status, flags.bits()) })?;
    Ok((pid > 0).then(|| (Pid::from_raw(pid), status)))
}

/// Mudanças de estado recolhidas pelo handler enquanto o prompt está parado.
const SLOTS: usize = 256;
static REAPED: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static COUNT: AtomicUsize = AtomicUsize::new(0);

extern "C" fn on_sigchld(_: c_int) {
    let errno = Errno::last_raw();
    let flags = WaitPidFlag::WNOHANG | WaitPidFlag::WUNTRACED | WaitPidFlag::WCONTINUED;
    loop {
        let n = COUNT.load(Ordering::Relaxed);
        // Lista cheia: o resto fica para o próximo `reap` do laço principal.
        if n == SLOTS {
            break;
        }
        let Ok(Some((pid, status))) = wait_child(flags) else { break };
        REAPED[n].store((pid.as_raw() as u64) << 32 | status as u32 as u64, Ordering::Relaxed);
        COUNT.store(n + 1, Ordering::Relaxed);
    }
    Errno::set_raw(errno);
}

/// Roda `body` (a leitura do prompt) recolhendo filhos na hora em que terminam, para que
/// não fiquem zumbis enquanto o usuário não digita. Devolve também o que foi recolhido.
pub fn reaping<T>(body: impl FnOnce() -> T) -> (T, Vec<(Pid, c_int)>) {
    COUNT.store(0, Ordering::Relaxed);
    let action = SigAction::new(SigHandler::Handler(on_sigchld), SaFlags::SA_RESTART, SigSet::empty());
    // SAFETY: o handler só usa waitpid e atômicos (async-signal-safe) e preserva errno.
    let _ = unsafe { signal::sigaction(Signal::SIGCHLD, &action) };
    // Um filho pode ter terminado antes da instalação; este sinal força uma primeira passada.
    let _ = signal::raise(Signal::SIGCHLD);
    let result = body();
    set_signals(&[Signal::SIGCHLD], SigHandler::SigDfl);
    // Daqui em diante o handler não roda mais, então a leitura não tem concorrência.
    let reaped = REAPED[..COUNT.load(Ordering::Relaxed)]
        .iter()
        .map(|e| e.load(Ordering::Relaxed))
        .map(|e| (Pid::from_raw((e >> 32) as i32), e as u32 as c_int))
        .collect();
    (result, reaped)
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
