#![deny(unsafe_code)]

mod exec;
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
    let mut line = String::new();
    loop {
        let _ = write!(std::io::stderr(), "rsh$ ");
        line.clear();
        match stdin.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                err!("leitura: {e}");
                continue;
            }
        }
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        if !args.is_empty() {
            status = exec::run_external(&args);
        }
    }
    std::process::exit(status);
}
