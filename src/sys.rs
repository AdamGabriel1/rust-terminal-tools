//! Único módulo com `unsafe`. O resto do crate é compilado com `deny(unsafe_code)`.
#![allow(unsafe_code)]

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
