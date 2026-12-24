#![deny(unsafe_code)]

mod exec;
mod lexer;
mod parser;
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
    let mut status = 0;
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
                status = 2;
            }
            Ok(list) => {
                for parser::Command::Simple(cmd) in &list {
                    let args: Vec<String> = cmd.words.iter().map(parser::plain).collect();
                    status = exec::run_external(&args);
                }
            }
        }
        buf.clear();
        if n == 0 {
            break;
        }
    }
    std::process::exit(status);
}
