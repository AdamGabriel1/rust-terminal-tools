//! Interface de terminal do mdforge.

mod app;
mod draw;
mod frame;
mod log;

pub use app::{App, Mode};
pub use frame::{paint, Frame, Style};
pub use log::default_log_path;

use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste};
use crossterm::terminal::{
    self, disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::{cursor, execute};
use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use vault::{Options, TextFormat, VaultError, Workspace};

#[derive(Debug)]
pub struct Config {
    pub root: PathBuf,
    /// Nota a abrir, relativa a `root`. Sem ela, começa no seletor de notas.
    pub note: Option<String>,
    pub options: Options,
    pub log: Option<PathBuf>,
}

#[derive(Debug)]
pub enum TuiError {
    NotATerminal,
    Terminal(io::Error),
    Vault(VaultError),
    /// Defeito interno. `recovered` é onde ficou o texto que não estava salvo.
    Crashed {
        cause: String,
        recovered: Option<PathBuf>,
    },
}

impl fmt::Display for TuiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotATerminal => f.write_str("a interface precisa de um terminal interativo"),
            Self::Terminal(e) => write!(f, "falha no terminal: {e}"),
            Self::Vault(e) => e.fmt(f),
            Self::Crashed { cause, recovered } => {
                write!(f, "o editor foi interrompido: {cause}")?;
                if let Some(path) = recovered {
                    write!(f, "\no texto não salvo está em {}", path.display())?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for TuiError {}

/// Devolve o terminal ao estado normal em qualquer saída, inclusive por pânico.
struct Terminal;

impl Terminal {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let guard = Self;
        execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
        Ok(guard)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // Na saída não há o que fazer se o terminal já sumiu.
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            LeaveAlternateScreen,
            cursor::Show
        );
        let _ = disable_raw_mode();
    }
}

fn event_loop(app: &mut App, start: Instant) -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout());
    let mut shown: Option<Frame> = None;
    loop {
        let now = start.elapsed().as_millis() as u64;
        app.tick(now);
        if app.should_quit() {
            return Ok(());
        }
        if app.take_dirty() {
            let (width, height) = terminal::size()?;
            let frame = app.render(width, height);
            paint(&mut out, shown.as_ref(), &frame)?;
            out.flush()?;
            shown = Some(frame);
        }
        if event::poll(Duration::from_millis(50))? {
            // Consome o que já chegou antes de redesenhar.
            loop {
                app.handle(event::read()?, start.elapsed().as_millis() as u64);
                if app.should_quit() || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
    }
}

/// Grava o texto pendente ao lado do log depois de uma falha.
fn rescue(app: &App, log: Option<&PathBuf>) -> Option<PathBuf> {
    let rope = app.unsaved_text()?;
    let dir = log
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("recuperado-{}.md", std::process::id()));
    match vault::save(&path, rope, TextFormat::default(), None, true) {
        Ok(_) => Some(path),
        Err(e) => {
            log::write(&format!("não foi possível recuperar o texto: {e}"));
            None
        }
    }
}

pub fn run(config: Config) -> Result<(), TuiError> {
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return Err(TuiError::NotATerminal);
    }
    let log_error = config.log.as_ref().and_then(|path| log::open(path).err());
    let workspace = Workspace::open(&config.root, config.options).map_err(TuiError::Vault)?;
    log::write(&format!("vault aberto: {}", workspace.root().display()));
    let start = Instant::now();
    let mut app = App::new(workspace, config.note.as_deref()).map_err(TuiError::Vault)?;
    if let Some(e) = log_error {
        app.fail(&format!("sem arquivo de log: {e}"));
    }

    // O hook padrão escreveria em cima da interface; a causa vai para o log.
    let previous_hook = panic::take_hook();
    panic::set_hook(Box::new(|info| log::write(&format!("pânico: {info}"))));
    let result = {
        let _terminal = Terminal::enter().map_err(TuiError::Terminal)?;
        panic::catch_unwind(AssertUnwindSafe(|| event_loop(&mut app, start)))
    };
    panic::set_hook(previous_hook);

    let cause = match result {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(e)) => format!("falha no terminal: {e}"),
        Err(_) => "defeito interno (detalhes no log)".to_owned(),
    };
    log::write(&cause);
    Err(TuiError::Crashed {
        cause,
        recovered: rescue(&app, config.log.as_ref()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescue_writes_only_unsaved_text() {
        let dir = std::env::temp_dir().join(format!("mdforge-rescue-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("mdforge.log");
        let workspace = Workspace::open(&dir, Options::default()).unwrap();
        let mut app = App::new(workspace, Some("nova.md")).unwrap();
        assert!(rescue(&app, Some(&log)).is_none());

        app.handle(event::Event::Paste("não perca\n".into()), 0);
        let path = rescue(&app, Some(&log)).unwrap();
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "não perca\n");
        drop(app);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
