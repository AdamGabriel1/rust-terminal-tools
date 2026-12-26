//! De onde vêm as linhas, e o laço que as transforma em comandos.

use std::io::Write;

use nix::errno::Errno;

use crate::shell::{Shell, Unwind};
use crate::{builtins, err, parser, sys};

pub enum Input {
    Line(String),
    Eof,
    /// Ctrl+C no prompt: descarta o que foi digitado.
    Interrupted,
}

/// Lê, analisa e executa até o fim da entrada. Um comando roda assim que está completo, como
/// em POSIX: um erro de sintaxe na linha 10 não impede as linhas 1 a 9.
/// Com `strict` (scripts), o primeiro erro de sintaxe encerra a execução.
pub fn run(sh: &mut Shell, strict: bool, mut read: impl FnMut(&mut Shell, bool) -> Input) -> i32 {
    let mut buf = String::new();
    let mut first_line = 1;
    loop {
        if buf.is_empty() {
            sh.reap();
            sh.notify();
        }
        // Antes de ler, não depois: um Ctrl+C logo após o Enter já é para o comando.
        sys::take_interrupt();
        let mut eof = false;
        match read(sh, !buf.is_empty()) {
            Input::Line(l) => buf += &l,
            Input::Eof => eof = true,
            Input::Interrupted => {
                buf.clear();
                sh.status = 130;
                continue;
            }
        }
        if eof && buf.is_empty() {
            if builtins::may_exit(sh) {
                return sh.status;
            }
            continue;
        }
        let warned = sh.exit_warned;
        match parser::parse(&buf) {
            Err(e) if e.incomplete && !eof => continue,
            Err(e) => {
                err!("{}", e.render(&buf, first_line));
                sh.status = 2;
                if strict {
                    return 2;
                }
            }
            Ok(list) => {
                match sh.run_list(&list) {
                    Ok(_) => {}
                    Err(Unwind::Exit(code)) => return code,
                    Err(_) => {
                        // Ctrl+C. `break` e `continue` já foram tratados nos laços.
                        let _ = writeln!(std::io::stderr());
                        sh.status = 130;
                    }
                }
            }
        }
        if warned {
            sh.exit_warned = false;
        }
        if !sh.interactive {
            first_line += buf.matches('\n').count();
        }
        buf.clear();
        if eof && !sh.interactive {
            return sh.status;
        }
    }
}

/// Executa um texto inteiro: `rsh -c` ou arquivo.
pub fn run_text(sh: &mut Shell, text: &str) -> i32 {
    let mut lines = text.split_inclusive('\n');
    run(sh, true, |_, _| lines.next().map_or(Input::Eof, |l| Input::Line(l.into())))
}

/// `rsh arquivo`: 127 se não existe, 126 se não dá para ler.
pub fn run_file(sh: &mut Shell, path: &str) -> i32 {
    match std::fs::read(path).map(String::from_utf8) {
        Ok(Ok(text)) => run_text(sh, &text),
        Ok(Err(_)) => {
            err!("{path}: não é um script de texto em UTF-8");
            126
        }
        Err(e) => {
            err!("{path}: {e}");
            if e.kind() == std::io::ErrorKind::NotFound { 127 } else { 126 }
        }
    }
}

/// Lê uma linha de stdin byte a byte. É lento, mas necessário: um buffer engoliria dados
/// destinados aos comandos, que herdam o mesmo descritor (ex.: `cat` dentro de um script).
pub fn stdin_line() -> Input {
    let mut line = Vec::new();
    let mut byte = [0];
    loop {
        match nix::unistd::read(std::io::stdin(), &mut byte) {
            Ok(0) => break,
            Ok(_) => {
                line.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            Err(Errno::EINTR) => {}
            Err(e) => {
                err!("leitura: {}", e.desc());
                break;
            }
        }
    }
    if line.is_empty() {
        return Input::Eof;
    }
    Input::Line(String::from_utf8_lossy(&line).into_owned())
}
