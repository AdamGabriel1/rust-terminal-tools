#![deny(unsafe_code)]

mod builtins;
mod exec;
mod expand;
mod input;
mod jobs;
mod lexer;
mod parser;
mod redirect;
mod shell;
mod sys;

use std::io::{IsTerminal, Write};

use nix::sys::signal::{SigHandler, Signal};

use shell::Shell;

/// `eprintln!` entra em pânico se stderr estiver quebrado; um shell não pode cair por isso.
#[macro_export]
macro_rules! err {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "rsh: {}", format_args!($($arg)*));
    }};
}

fn main() {
    // Se SIGCHLD vier ignorado do processo pai, o kernel descarta o status dos nossos filhos.
    sys::set_signals(&[Signal::SIGCHLD], SigHandler::SigDfl);
    let mut sh = Shell::new();
    sh.interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    if sh.interactive {
        sh.enable_job_control();
    }
    let code = input::run(&mut sh, false, |sh, continuing| {
        if sh.interactive {
            let _ = write!(std::io::stderr(), "{}", if continuing { "> " } else { "rsh$ " });
            sh.while_reaping(input::stdin_line)
        } else {
            input::stdin_line()
        }
    });
    std::process::exit(code);
}
