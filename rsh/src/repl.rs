//! Modo interativo: rustyline para edição, histórico em arquivo e autocompletar.

use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use nix::unistd::{AccessFlags, access};
use rustyline::completion::{Completer, FilenameCompleter, Pair};
use rustyline::error::ReadlineError;
use rustyline::history::DefaultHistory;
use rustyline::{CompletionType, Config, Context, Editor, Helper, Highlighter, Hinter, Validator};

use crate::builtins::BUILTINS;
use crate::err;
use crate::input::{self, Input};
use crate::shell::Shell;

#[derive(Helper, Hinter, Highlighter, Validator)]
struct ShellHelper {
    files: FilenameCompleter,
    /// Cópia de $PATH do shell, renovada a cada prompt.
    path: String,
}

impl Completer for ShellHelper {
    type Candidate = Pair;

    fn complete(&self, line: &str, pos: usize, _: &Context<'_>) -> rustyline::Result<(usize, Vec<Pair>)> {
        if let Some(start) = command_start(&line[..pos]) {
            let found = commands(&line[start..pos], &self.path);
            if !found.is_empty() {
                let pair = |c: String| Pair { display: c.clone(), replacement: c };
                return Ok((start, found.into_iter().map(pair).collect()));
            }
        }
        self.files.complete_path(line, pos)
    }
}

/// Início da palavra sob o cursor, se ela estiver em posição de comando.
fn command_start(before: &str) -> Option<usize> {
    let start = before.rfind([' ', '\t', ';', '|', '&']).map_or(0, |i| i + 1);
    let head = before[..start].trim_end();
    let after_keyword = head
        .split([' ', ';'])
        .next_back()
        .is_some_and(|w| ["if", "then", "elif", "else", "while", "do", "!"].contains(&w));
    let is_command = head.is_empty() || head.ends_with([';', '|', '&']) || after_keyword;
    (is_command && start < before.len() && !before[start..].contains('/')).then_some(start)
}

fn commands(prefix: &str, path: &str) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = BUILTINS.iter().map(|b| b.0.to_string()).collect();
    found.retain(|b| b.starts_with(prefix));
    for entry in path.split(':').filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
        if let Ok(name) = entry.file_name().into_string()
            && name.starts_with(prefix)
            && access(&entry.path(), AccessFlags::X_OK).is_ok()
        {
            found.insert(name);
        }
    }
    found
}

fn prompt(sh: &Shell) -> String {
    let cwd = sh.cwd.to_string_lossy();
    let shown = match sh.get("HOME").filter(|h| !h.is_empty()).and_then(|h| cwd.strip_prefix(h)) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => cwd.into_owned(),
    };
    let mark = if nix::unistd::geteuid().is_root() { '#' } else { '$' };
    // Um nome de diretório não pode mandar sequências de escape para o terminal.
    let clean: String = shown.chars().filter(|c| !c.is_control()).collect();
    format!("rsh:{clean}{mark} ")
}

struct Repl {
    editor: Editor<ShellHelper, DefaultHistory>,
    history: Option<PathBuf>,
    /// Comando em digitação, que pode ter várias linhas.
    typed: String,
}

impl Repl {
    /// Grava logo no arquivo: fechar o terminal não perde o histórico.
    fn remember(&mut self) {
        let entry = std::mem::take(&mut self.typed);
        if entry.trim().is_empty() || !matches!(self.editor.add_history_entry(entry.trim_end()), Ok(true)) {
            return;
        }
        if let Some(path) = &self.history
            && let Err(e) = self.editor.append_history(path)
        {
            err!("histórico desativado: {}: {e}", path.display());
            self.history = None;
        }
    }

    fn read(&mut self, sh: &mut Shell, continuing: bool) -> Input {
        if !continuing {
            self.remember();
        }
        if let Some(h) = self.editor.helper_mut() {
            h.path = sh.get("PATH").unwrap_or_default().into();
        }
        let prompt = if continuing { "> ".into() } else { prompt(sh) };
        match sh.while_reaping(|| self.editor.readline(&prompt)) {
            Ok(line) => {
                self.typed += &line;
                self.typed.push('\n');
                Input::Line(line + "\n")
            }
            Err(ReadlineError::Eof) => {
                let _ = writeln!(std::io::stderr());
                Input::Eof
            }
            Err(ReadlineError::Interrupted) => {
                self.typed.clear();
                Input::Interrupted
            }
            // Bytes que não são UTF-8: descarta a linha e segue.
            Err(ReadlineError::Io(e)) if e.kind() == ErrorKind::InvalidData => {
                err!("entrada inválida: {e}");
                self.typed.clear();
                Input::Interrupted
            }
            // O terminal sumiu; insistir seria um laço infinito.
            Err(e) => {
                err!("terminal: {e}");
                Input::Eof
            }
        }
    }
}

pub fn run(sh: &mut Shell) -> i32 {
    let config = Config::builder().history_ignore_space(true).completion_type(CompletionType::List);
    let config = match config.max_history_size(5000) {
        Ok(c) => c.build(),
        Err(_) => Config::default(),
    };
    let mut editor = match Editor::with_config(config) {
        Ok(e) => e,
        Err(e) => {
            err!("editor de linha: {e}");
            return 1;
        }
    };
    editor.set_helper(Some(ShellHelper { files: FilenameCompleter::new(), path: String::new() }));
    let file = sh.get("HISTFILE").map(PathBuf::from);
    let history = file.or_else(|| Some(PathBuf::from(sh.get("HOME")?).join(".rsh_history")));
    if let Some(path) = &history {
        match editor.load_history(path) {
            Err(ReadlineError::Io(e)) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => err!("histórico: {}: {e}", path.display()),
            Ok(()) => {}
        }
    }
    let mut repl = Repl { editor, history, typed: String::new() };
    let code = input::run(sh, false, |sh, continuing| repl.read(sh, continuing));
    repl.remember();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posicao_de_comando() {
        for (s, start) in [("ec", 0), ("a | gr", 4), ("a;b", 2), ("if gr", 3), ("a && c", 5)] {
            assert_eq!(command_start(s), Some(start), "{s}");
        }
        for s in ["echo a", "./x", "", "a > f", "cd "] {
            assert_eq!(command_start(s), None, "{s}");
        }
    }
}
