//! Facet — TUI editor with file-type-specific dashboards.
//!
//! Entrypoint: parse CLI args, set up terminal and logging, run the [`App`]
//! loop, and restore the terminal on exit. All panics from this function are
//! caught and reported to stderr **after** the terminal is restored, because
//! the TUI owns stdout while running.

// The MVP M2 milestone uses a subset of the [`crate::dashboard`] contract
// (only `text_view`). Several trait methods, registry helpers, FacetFrame
// utilities, and Severity variants are intentionally present as forward API
// surface for M3+ (env/json dashboards, wizards). We silence dead_code
// globally rather than annotating each item, because every item here is
// either used by a test or earmarked for a later milestone.
#![allow(dead_code)]

use std::io::{self, Stdout};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, ValueEnum};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

mod app;
mod buffer;
mod config;
mod dashboard;
mod filetype;
mod keymap;
mod ui;

use crate::app::App;

/// Command-line interface for Facet.
#[derive(Debug, Parser)]
#[command(name = "facet", version, about = "TUI editor with file-type-specific dashboards")]
struct Cli {
    /// File to open. If omitted, Facet opens the current directory in the
    /// file tree sidebar with an empty buffer.
    path: Option<PathBuf>,

    /// Override the detected file type. Mainly useful for fixtures/tests.
    #[arg(long, value_enum)]
    filetype: Option<FileTypeArg>,
}

/// Mirrors [`crate::filetype::FileType`] for the `--filetype` CLI flag.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum FileTypeArg {
    /// Treat the buffer as a `.env` file.
    Env,
    /// Treat the buffer as a JSON file.
    Json,
    /// Treat the buffer as plain text.
    Text,
}

impl From<FileTypeArg> for filetype::FileType {
    fn from(value: FileTypeArg) -> Self {
        match value {
            FileTypeArg::Env => filetype::FileType::Env,
            FileTypeArg::Json => filetype::FileType::Json,
            FileTypeArg::Text => filetype::FileType::Text,
        }
    }
}

/// Sets up the tracing subscriber writing to `~/.local/state/facet/facet.log`.
/// Returns a [`tracing_appender::non_blocking::WorkerGuard`] that must be held
/// for the lifetime of the program to ensure all logs are flushed on exit.
fn init_tracing() -> Result<(tracing_appender::non_blocking::WorkerGuard,)> {
    let state_dir = directories::ProjectDirs::from("dev", "facet", "facet")
        .and_then(|d| d.state_dir().map(|p| p.to_path_buf()));
    let log_path = state_dir
        .unwrap_or_else(|| std::env::temp_dir().join("facet"));
    std::fs::create_dir_all(&log_path)
        .with_context(|| format!("creating log dir {}", log_path.display()))?;
    let file_appender = tracing_appender::rolling::never(&log_path, "facet.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(non_blocking)
        .with_ansi(false)
        .try_init()
        .ok();
    Ok((guard,))
}

/// Owned terminal handle. `Drop` restores the terminal so that panics between
/// `enable_raw_mode` and `disable_raw_mode` never leave the user's shell in a
/// broken state.
struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    fn new() -> Result<Self> {
        let mut stdout = io::stdout();
        enable_raw_mode().context("enabling raw mode")?;
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)
            .context("entering alternate screen")?;
        let backend = CrosstermBackend::new(stdout);
        let terminal = Terminal::new(backend).context("creating terminal")?;
        Ok(Self { terminal })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            self.terminal.backend_mut(),
            LeaveAlternateScreen,
            DisableMouseCapture
        );
    }
}

fn main() -> Result<()> {
    let _log_guard = init_tracing()?;
    tracing::info!("facet starting");

    let cli = Cli::parse();
    let config = config::Config::load().unwrap_or_default();
    tracing::debug!(?config, "loaded config");

    let mut guard = TerminalGuard::new()?;
    let result = run(&mut guard.terminal, cli, config);

    // Drop restores the terminal even if `run` returned an error.
    drop(guard);

    if let Err(e) = result {
        eprintln!("facet: {e:#}");
        std::process::exit(1);
    }
    Ok(())
}

fn run(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    cli: Cli,
    config: config::Config,
) -> Result<()> {
    let buffer = match cli.path.as_ref() {
        Some(p) => buffer::Buffer::load(p.clone())
            .with_context(|| format!("loading {}", p.display()))?,
        None => buffer::Buffer::scratch(),
    };
    let explicit = cli.filetype.map(filetype::FileType::from);
    let mut app = App::new(buffer, config, explicit)?;
    app.run(terminal)?;
    Ok(())
}
