#![deny(unsafe_code)]

mod builtins;
mod exec;
mod expand;
mod input;
mod jobs;
mod lexer;
mod parser;
mod redirect;
mod repl;
mod shell;
mod sys;

use std::io::IsTerminal;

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
    // O runtime do Rust ignora SIGPIPE. Num script isso faria `rsh s.sh | head` nunca parar;
    // só o modo interativo precisa sobreviver a um pipe quebrado.
    sys::set_signals(&[Signal::SIGPIPE], SigHandler::SigDfl);
    let args: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    let code = match args.get(1).map(String::as_str) {
        None => {
            sh.interactive = std::io::stdin().is_terminal()
                && std::io::stdout().is_terminal()
                && std::io::stderr().is_terminal();
            if sh.interactive {
                sys::set_signals(&[Signal::SIGPIPE], SigHandler::SigIgn);
                sh.enable_job_control();
                repl::run(&mut sh)
            } else {
                input::run(&mut sh, false, |_, _| input::stdin_line())
            }
        }
        Some("-c") => match args.get(2) {
            Some(text) => {
                // Como em POSIX: rsh -c 'texto' nome arg1 arg2
                if args.len() > 3 {
                    sh.params = args[3..].to_vec();
                }
                input::run_text(&mut sh, text)
            }
            None => usage("-c precisa de um comando"),
        },
        Some(opt) if opt.starts_with('-') => usage(&format!("opção desconhecida: {opt}")),
        Some(path) => {
            sh.params = args[1..].to_vec();
            input::run_file(&mut sh, path)
        }
    };
    std::process::exit(code);
}

fn usage(problem: &str) -> i32 {
    err!("{problem}\nuso: rsh | rsh arquivo [args] | rsh -c 'comandos' [nome [args]]");
    2
}
