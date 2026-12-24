#![deny(unsafe_code)]

mod builtins;
mod exec;
mod expand;
mod lexer;
mod parser;
mod redirect;
mod shell;
mod sys;

use std::io::{BufRead, Write};

/// `eprintln!` entra em pânico se stderr estiver quebrado; um shell não pode cair por isso.
#[macro_export]
macro_rules! err {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "rsh: {}", format_args!($($arg)*));
    }};
}

fn main() {
    let mut stdin = std::io::stdin().lock();
    let mut sh = shell::Shell::new();
    let mut buf = String::new();
    loop {
        let _ = write!(std::io::stderr(), "{}", if buf.is_empty() { "rsh$ " } else { "> " });
        let n = match stdin.read_line(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                err!("leitura: {e}");
                buf.clear();
                continue;
            }
        };
        match parser::parse(&buf) {
            Err(e) if e.incomplete && n > 0 => continue,
            Err(e) => {
                err!("{}", e.render(&buf, 1));
                sh.status = 2;
            }
            Ok(list) => {
                if let Err(shell::Unwind::Exit(code)) = sh.run_list(&list) {
                    std::process::exit(code);
                }
            }
        }
        buf.clear();
        if n == 0 {
            break;
        }
    }
    std::process::exit(sh.status);
}
