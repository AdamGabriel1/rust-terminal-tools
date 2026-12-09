//! App: global state, event loop, key dispatch.
//!
//! Responsibilities:
//! - own the [`Buffer`], the active [`Dashboard`], and the [`FileTree`];
//! - poll crossterm events and dispatch them by [`Mode`];
//! - render the layout (sidebar + editor + status bar) each frame;
//! - open/close the [`CommandPalette`] on `:`.
//!
//! Key dispatch flow in Normal mode:
//! 1. The key is sent to [`Dashboard::on_key`]. If it returns
//!    [`EventOutcome::Consumed`], the dashboard handled it (structured edit)
//!    and we are done.
//! 2. If the dashboard returned [`EventOutcome::Ignored`], the generic
//!    editor handles the key (movement, mode switch, etc).
//!
//! For the MVP M2 the only registered dashboard is
//! [`crate::dashboard::text_view::TextViewDashboard`], which always returns
//! `Ignored`; the generic editor handles all keys.

use std::io::Stdout;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::CrosstermBackend;
use ratatui::Frame;

use crate::buffer::{Buffer, BufferError};
use crate::config::Config;
use crate::dashboard::{
    Ctx, Dashboard, DashboardRegistry, EventOutcome, FacetFrame, FacetKey,
};
use crate::filetype;
use crate::filetype::FileType;
use crate::keymap::Keymap;
use crate::ui::command_palette::{self, CommandPalette, PaletteAction};
use crate::ui::filetree::FileTree;
use crate::ui::layout;
use crate::ui::statusbar::{self, StatusMode};

type Term = ratatui::Terminal<CrosstermBackend<Stdout>>;

/// Editor mode. Drives both the status bar label and key dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Command,
    Search,
}

impl From<Mode> for StatusMode {
    fn from(m: Mode) -> Self {
        match m {
            Mode::Normal => StatusMode::Normal,
            Mode::Insert => StatusMode::Insert,
            Mode::Command => StatusMode::Command,
            Mode::Search => StatusMode::Search,
        }
    }
}

/// Cursor position. 0-indexed `(line, col)` where `col` is a char offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub line: usize,
    pub col: usize,
}

/// Pending multi-key sequence (e.g. `gg`, `dd`). `None` means no pending.
type Pending = Option<char>;

pub struct App {
    buffer: Buffer,
    dashboard: Box<dyn Dashboard>,
    registry: DashboardRegistry,
    filetype: FileType,
    filetree: FileTree,
    mode: Mode,
    cursor: Cursor,
    scroll: usize,
    pending: Pending,
    palette: Option<CommandPalette>,
    search_query: String,
    config: Config,
    #[allow(dead_code)]
    keymap: Keymap,
    running: bool,
    message: Option<String>,
}

impl App {
    pub fn new(buffer: Buffer, config: Config, explicit_ft: Option<FileType>) -> Result<Self> {
        let keymap = Keymap::from_config(&config);
        let head = buffer.head();
        let ft = explicit_ft.unwrap_or_else(|| {
            filetype::detect(buffer.path().unwrap_or_else(|| Path::new("")), &head)
        });
        let registry = DashboardRegistry::default();
        let dashboard = registry.probe(
            buffer.path().unwrap_or_else(|| Path::new("")),
            &head,
        );
        let filetree = buffer
            .path()
            .and_then(|p| p.parent())
            .map(FileTree::from_dir)
            .unwrap_or_else(FileTree::empty);

        Ok(Self {
            buffer,
            dashboard,
            registry,
            filetype: ft,
            filetree,
            mode: Mode::Normal,
            cursor: Cursor::default(),
            scroll: 0,
            pending: None,
            palette: None,
            search_query: String::new(),
            config,
            keymap,
            running: true,
            message: None,
        })
    }

    /// Runs the main event loop until the user quits.
    pub fn run(&mut self, terminal: &mut Term) -> Result<()> {
        while self.running {
            self.render(terminal)?;
            if !event::poll(Duration::from_millis(250))? {
                continue;
            }
            match event::read()? {
                Event::Key(k) => self.handle_key(k)?,
                Event::Resize(_, _) => {
                    // Next render will pick up the new size.
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn render(&mut self, terminal: &mut Term) -> Result<()> {
        terminal
            .draw(|frame: &mut Frame| self.render_frame(frame))
            .map(|_| ())
            .context("drawing frame")
    }

    fn render_frame(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let show_sidebar = !self.filetree.is_empty();
        let layout = layout::compute(area, show_sidebar);

        // Sync the generic editor's cursor/scroll into the dashboard so it
        // can position the terminal cursor and clip the viewport.
        self.dashboard
            .sync_editor_state(self.cursor.line, self.cursor.col, self.scroll);

        // Render the dashboard inside the editor area. The dashboard owns
        // cursor positioning for its own structured views; the text fallback
        // uses the synced state.
        let editor_area = layout.editor;
        let mut facet_frame = FacetFrame::new(frame);
        self.dashboard
            .render(&self.buffer, editor_area.into(), &mut facet_frame);
        // NLL releases `frame` here; subsequent calls can borrow it again.

        // Sidebar file tree.
        crate::ui::filetree::render(frame, layout.sidebar, &self.filetree, self.buffer.path());

        // Status bar.
        let diags = self.dashboard.diagnostics(&self.buffer);
        let sb = statusbar::StatusBar {
            mode: self.mode.into(),
            path: self.buffer.path(),
            dirty: self.buffer.is_dirty(),
            filetype: self.filetype,
            cursor_line: self.cursor.line,
            cursor_col: self.cursor.col,
            diagnostics: &diags,
            message: self.message.as_deref(),
        };
        statusbar::render(frame, layout.statusbar, &sb);

        // Palette overlay (if open).
        if let Some(palette) = &self.palette {
            command_palette::render(frame, area, palette);
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Result<()> {
        // Ctrl+C always quits, regardless of mode.
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.running = false;
            return Ok(());
        }

        match self.mode {
            Mode::Normal => self.handle_normal(key)?,
            Mode::Insert => self.handle_insert(key)?,
            Mode::Command => self.handle_command(key)?,
            Mode::Search => self.handle_search(key)?,
        }
        Ok(())
    }

    fn handle_normal(&mut self, key: KeyEvent) -> Result<()> {
        // First, give the dashboard a chance to consume the key.
        let facet_key = FacetKey::from_crossterm(key);
        if self.dashboard.on_key(facet_key, &mut self.buffer) == EventOutcome::Consumed {
            self.clamp_cursor();
            return Ok(());
        }

        // Pending multi-key sequences: `gg` (top), `dd` (delete line).
        if let Some(pending_char) = self.pending.take() {
            return self.handle_pending(pending_char, key);
        }

        // Ctrl+Z / Ctrl+R: undo / redo (terminal-friendly variants of the
        // spec's `Ctrl+Z` / `Ctrl+Shift+Z`; `Ctrl+Shift+Z` is not reliably
        // distinguishable from `Ctrl+Z` on most terminals, so we accept both
        // `u` and `Ctrl+R` for redo as well).
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if let KeyCode::Char(c) = key.code {
                match c {
                    'z' => {
                        self.buffer.undo();
                        self.clamp_cursor();
                        self.notify("undo");
                        return Ok(());
                    }
                    'r' => {
                        self.buffer.redo();
                        self.clamp_cursor();
                        self.notify("redo");
                        return Ok(());
                    }
                    _ => {}
                }
            }
        }

        match key.code {
            KeyCode::Char('h') => self.move_cursor(-1, 0),
            KeyCode::Char('j') => self.move_cursor(0, 1),
            KeyCode::Char('k') => self.move_cursor(0, -1),
            KeyCode::Char('l') => self.move_cursor(1, 0),
            KeyCode::Left => self.move_cursor(-1, 0),
            KeyCode::Down => self.move_cursor(0, 1),
            KeyCode::Up => self.move_cursor(0, -1),
            KeyCode::Right => self.move_cursor(1, 0),
            KeyCode::Char('0') => self.cursor.col = 0,
            KeyCode::Char('$') => {
                let len = self.buffer.line_len(self.cursor.line);
                self.cursor.col = len;
            }
            KeyCode::Char('G') => {
                self.cursor.line = self.buffer.len_lines().saturating_sub(1);
                let len = self.buffer.line_len(self.cursor.line);
                self.cursor.col = self.cursor.col.min(len);
                self.maybe_scroll();
            }
            KeyCode::Char('g') => {
                self.pending = Some('g');
            }
            KeyCode::Char('i') => self.mode = Mode::Insert,
            KeyCode::Char('a') => {
                let len = self.buffer.line_len(self.cursor.line);
                if self.cursor.col < len {
                    self.cursor.col += 1;
                }
                self.mode = Mode::Insert;
            }
            KeyCode::Char('A') => {
                self.cursor.col = self.buffer.line_len(self.cursor.line);
                self.mode = Mode::Insert;
            }
            KeyCode::Char('I') => {
                self.cursor.col = 0;
                self.mode = Mode::Insert;
            }
            KeyCode::Char('o') => {
                let ci = self.buffer.char_idx_of(self.cursor.line, self.buffer.line_len(self.cursor.line));
                self.buffer.insert(ci, "\n")?;
                self.cursor.line += 1;
                self.cursor.col = 0;
                self.mode = Mode::Insert;
                self.maybe_scroll();
            }
            KeyCode::Char('O') => {
                let ci = self.buffer.char_idx_of(self.cursor.line, 0);
                self.buffer.insert(ci, "\n")?;
                self.cursor.col = 0;
                self.mode = Mode::Insert;
                self.maybe_scroll();
            }
            KeyCode::Char('x') => {
                let ci = self.buffer.char_idx_of(self.cursor.line, self.cursor.col);
                if ci < self.buffer.len_chars() {
                    self.buffer.remove(ci, ci + 1)?;
                    self.clamp_cursor();
                }
            }
            KeyCode::Char('d') => {
                self.pending = Some('d');
            }
            KeyCode::Char('u') => {
                self.buffer.undo();
                self.clamp_cursor();
                self.notify("undo");
            }
            KeyCode::Char(':') => {
                let dash_cmds = self.dashboard.commands();
                self.palette = Some(CommandPalette::new(
                    command_palette::builtin_commands(),
                    dash_cmds,
                ));
                self.mode = Mode::Command;
            }
            KeyCode::Char('/') => {
                self.search_query.clear();
                self.mode = Mode::Search;
            }
            KeyCode::Char('n') => {
                self.search_next();
            }
            KeyCode::Char('q') => {
                self.running = false;
            }
            KeyCode::Enter => {
                // Move to first non-blank char of next line.
                let last = self.buffer.len_lines().saturating_sub(1);
                if self.cursor.line < last {
                    self.cursor.line += 1;
                    self.cursor.col = 0;
                    self.maybe_scroll();
                }
            }
            KeyCode::Esc => {
                self.pending = None;
                self.notify("");
            }
            _ => {}
        }
        self.clamp_cursor();
        Ok(())
    }

    fn handle_pending(&mut self, pending: char, key: KeyEvent) -> Result<()> {
        match (pending, key.code) {
            ('g', KeyCode::Char('g')) => {
                self.cursor.line = 0;
                self.cursor.col = 0;
                self.scroll = 0;
                self.notify("top");
            }
            ('d', KeyCode::Char('d')) => {
                self.delete_current_line();
                self.notify("line deleted");
            }
            _ => {
                // Unknown sequence; treat the new key as a fresh Normal key.
                // Avoid infinite recursion: only re-dispatch if it's not
                // itself a multi-key prefix.
                if matches!(key.code, KeyCode::Char('g') | KeyCode::Char('d')) {
                    self.pending = Some(key.code.code_to_char_or_default());
                }
            }
        }
        self.clamp_cursor();
        Ok(())
    }

    fn handle_insert(&mut self, key: KeyEvent) -> Result<()> {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                // Move cursor left one (Vim behavior).
                if self.cursor.col > 0 {
                    self.cursor.col -= 1;
                }
            }
            KeyCode::Char(c) => {
                if key.modifiers.contains(KeyModifiers::CONTROL) {
                    if c == 'c' {
                        self.mode = Mode::Normal;
                    } else if c == 'h' {
                        // Ctrl+H = backspace in many terminals.
                        self.do_backspace()?;
                    }
                } else {
                    let ci = self.buffer.char_idx_of(self.cursor.line, self.cursor.col);
                    self.buffer.insert_char(ci, c)?;
                    self.cursor.col += 1;
                }
            }
            KeyCode::Enter => {
                let ci = self.buffer.char_idx_of(self.cursor.line, self.cursor.col);
                self.buffer.insert(ci, "\n")?;
                self.cursor.line += 1;
                self.cursor.col = 0;
                self.maybe_scroll();
            }
            KeyCode::Backspace => {
                self.do_backspace()?;
            }
            KeyCode::Tab => {
                let ci = self.buffer.char_idx_of(self.cursor.line, self.cursor.col);
                self.buffer.insert(ci, "    ")?;
                self.cursor.col += 4;
            }
            _ => {}
        }
        self.clamp_cursor();
        Ok(())
    }

    fn handle_command(&mut self, key: KeyEvent) -> Result<()> {
        let Some(palette) = self.palette.as_mut() else {
            self.mode = Mode::Normal;
            return Ok(());
        };
        match key.code {
            KeyCode::Esc => {
                self.palette = None;
                self.mode = Mode::Normal;
            }
            KeyCode::Enter => {
                let action = palette.execute();
                self.palette = None;
                self.mode = Mode::Normal;
                self.run_palette_action(action)?;
            }
            KeyCode::Up => palette.up(),
            KeyCode::Down => palette.down(),
            KeyCode::Backspace => {
                if palette.query().is_empty() {
                    self.palette = None;
                    self.mode = Mode::Normal;
                } else {
                    palette.backspace();
                }
            }
            KeyCode::Char(c) if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if c == 'c' {
                    self.palette = None;
                    self.mode = Mode::Normal;
                }
            }
            KeyCode::Char(c) => {
                palette.push_char(c);
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_search(&mut self, key: KeyEvent) -> Result<()> {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.search_query.clear();
            }
            KeyCode::Enter => {
                self.search_next();
                self.mode = Mode::Normal;
            }
            KeyCode::Backspace => {
                if self.search_query.is_empty() {
                    self.mode = Mode::Normal;
                } else {
                    self.search_query.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.search_query.push(c);
            }
            _ => {}
        }
        Ok(())
    }

    fn run_palette_action(&mut self, action: PaletteAction) -> Result<()> {
        match action {
            PaletteAction::Save => {
                self.save_buffer()?;
            }
            PaletteAction::Quit => {
                self.running = false;
            }
            PaletteAction::SaveQuit => {
                self.save_buffer()?;
                self.running = false;
            }
            PaletteAction::Cancel => {
                self.notify("cancelled");
            }
            PaletteAction::Dashboard(id) => {
                // Surface dashboard messages/errors to the status bar via
                // the Ctx callback.
                let mut notify: Option<String> = None;
                let mut on_msg = |msg: String| notify = Some(msg);
                let result = {
                    let mut ctx = Ctx::new(&mut on_msg);
                    self.dashboard.run_command(&id, &mut self.buffer, &mut ctx)
                };
                match result {
                    Ok(()) => {
                        if let Some(msg) = notify {
                            self.notify(msg);
                        } else {
                            self.notify(format!("ran {id}"));
                        }
                    }
                    Err(e) => self.notify(e),
                }
            }
        }
        Ok(())
    }

    fn save_buffer(&mut self) -> Result<()> {
        match self.buffer.save() {
            Ok(()) => self.notify("saved"),
            Err(e) => self.notify(format!("save failed: {e}")),
        }
        Ok(())
    }

    fn do_backspace(&mut self) -> Result<(), BufferError> {
        if self.cursor.col == 0 {
            if self.cursor.line > 0 {
                // Merge with previous line.
                let prev_len = self.buffer.line_len(self.cursor.line - 1);
                let ci = self.buffer.char_idx_of(self.cursor.line, 0);
                self.buffer.backspace(ci)?;
                self.cursor.line -= 1;
                self.cursor.col = prev_len;
            }
            return Ok(());
        }
        let ci = self.buffer.char_idx_of(self.cursor.line, self.cursor.col);
        let new_ci = self.buffer.backspace(ci)?;
        let (line, col) = self.buffer.pos_of(new_ci);
        self.cursor.line = line;
        self.cursor.col = col;
        Ok(())
    }

    fn delete_current_line(&mut self) {
        let line = self.cursor.line;
        let start = self.buffer.char_idx_of(line, 0);
        let next_line_start = self
            .buffer
            .char_idx_of(line + 1, 0);
        let end = if next_line_start > start {
            next_line_start
        } else {
            self.buffer.len_chars()
        };
        if start == end {
            return;
        }
        let _ = self.buffer.remove(start, end);
        let last = self.buffer.len_lines().saturating_sub(1);
        if self.cursor.line > last {
            self.cursor.line = last;
        }
        self.cursor.col = 0;
        self.clamp_cursor();
    }

    fn move_cursor(&mut self, dx: i32, dy: i32) {
        if dx != 0 {
            let len = self.buffer.line_len(self.cursor.line);
            // In Normal mode the cursor sits on a character; in Insert mode
            // it may legally rest one past the last char (EOL append).
            let max_col = if self.mode == Mode::Insert {
                len
            } else {
                len.saturating_sub(1)
            };
            let new_col = self.cursor.col as i32 + dx;
            self.cursor.col = new_col.clamp(0, max_col as i32) as usize;
        }
        if dy != 0 {
            let last = self.buffer.len_lines().saturating_sub(1);
            let new_line = self.cursor.line as i32 + dy;
            self.cursor.line = new_line.clamp(0, last as i32) as usize;
            let len = self.buffer.line_len(self.cursor.line);
            let max_col = if self.mode == Mode::Insert {
                len
            } else {
                len.saturating_sub(1)
            };
            if self.cursor.col > max_col {
                self.cursor.col = max_col;
            }
            self.maybe_scroll();
        }
    }

    fn clamp_cursor(&mut self) {
        let last = self.buffer.len_lines().saturating_sub(1);
        if self.cursor.line > last {
            self.cursor.line = last;
        }
        let len = self.buffer.line_len(self.cursor.line);
        if self.mode == Mode::Insert {
            // In insert mode, the cursor may legally be one past the last
            // char of the line (appending at EOL).
            if self.cursor.col > len {
                self.cursor.col = len;
            }
        } else if self.cursor.col > len.saturating_sub(1) {
            self.cursor.col = len.saturating_sub(1);
            // Empty line: cursor stays at col 0.
            if self.cursor.col > 0 && len == 0 {
                self.cursor.col = 0;
            }
        }
        self.maybe_scroll();
    }

    fn maybe_scroll(&mut self) {
        // Keep the cursor within the visible viewport. We don't know the
        // viewport height here without ratatui state; the dashboard's render
        // clips anyway. For MVP we maintain a coarse scroll that keeps the
        // cursor within [scroll, scroll + 50) (a reasonable default terminal
        // height). A proper implementation will read the actual area.height
        // during render and adjust.
        const ASSUMED_HEIGHT: usize = 40;
        if self.cursor.line < self.scroll {
            self.scroll = self.cursor.line;
        } else if self.cursor.line >= self.scroll + ASSUMED_HEIGHT {
            self.scroll = self.cursor.line + 1 - ASSUMED_HEIGHT;
        }
    }

    fn search_next(&mut self) {
        if self.search_query.is_empty() {
            return;
        }
        let needle = self.search_query.as_str();
        let start_line = self.cursor.line + 1;
        let total = self.buffer.len_lines();
        for offset in 0..total {
            let line = (start_line + offset) % total;
            let content = self.buffer.line(line);
            if let Some(idx) = content.find(needle) {
                self.cursor.line = line;
                self.cursor.col = content[..idx].chars().count();
                self.maybe_scroll();
                return;
            }
        }
        self.notify("no match");
    }

    fn notify(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        if s.is_empty() {
            self.message = None;
        } else {
            self.message = Some(s);
        }
    }
}

trait KeyCodeExt {
    fn code_to_char_or_default(self) -> char;
}
impl KeyCodeExt for KeyCode {
    fn code_to_char_or_default(self) -> char {
        match self {
            KeyCode::Char(c) => c,
            _ => '\0',
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_app(text: &str) -> App {
        let mut buf = Buffer::scratch();
        buf.insert(0, text).unwrap();
        // Don't care about dirty/undo state for these tests; App::new accepts
        // the buffer as-is.
        App::new(buf, Config::default(), None).unwrap()
    }

    #[test]
    fn app_starts_in_normal_mode() {
        let app = make_app("hello");
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn app_attaches_text_dashboard_for_unknown_file() {
        let app = make_app("hello world\n");
        assert_eq!(app.dashboard.id(), crate::dashboard::FacetId("text"));
    }

    #[test]
    fn move_cursor_clamps_at_eof() {
        let mut app = make_app("ab\ncd");
        app.move_cursor(0, 5); // try to move past last line
        assert_eq!(app.cursor.line, 1); // clamped to last line
    }

    #[test]
    fn move_cursor_clamps_col() {
        let mut app = make_app("ab\ncd");
        app.move_cursor(10, 0); // try to move past end of line "ab"
        assert_eq!(app.cursor.col, 1); // clamped to last char (col 1)
    }

    #[test]
    fn clamp_cursor_in_normal_mode_stays_on_char() {
        let mut app = make_app("ab\ncd");
        app.cursor.col = 99;
        app.clamp_cursor();
        assert_eq!(app.cursor.col, 1);
    }

    #[test]
    fn clamp_cursor_in_insert_mode_can_be_at_eol() {
        let mut app = make_app("ab\ncd");
        app.mode = Mode::Insert;
        app.cursor.col = 99;
        app.clamp_cursor();
        assert_eq!(app.cursor.col, 2); // one past last char
    }

    #[test]
    fn move_down_then_up_round_trip() {
        let mut app = make_app("ab\ncd\nef");
        app.move_cursor(0, 1);
        assert_eq!(app.cursor.line, 1);
        app.move_cursor(0, -1);
        assert_eq!(app.cursor.line, 0);
    }

    #[test]
    fn maybe_scroll_keeps_cursor_in_viewport() {
        let mut app = make_app(&"x\n".repeat(100));
        app.cursor.line = 60;
        app.maybe_scroll();
        // Cursor should be within [scroll, scroll + ASSUMED_HEIGHT).
        assert!(app.cursor.line >= app.scroll);
        assert!(app.cursor.line < app.scroll + 40);
    }

    #[test]
    fn search_finds_next_match() {
        let mut app = make_app("foo bar\nbaz foo\nend");
        app.search_query = "foo".to_string();
        app.cursor.line = 0;
        app.cursor.col = 0;
        app.search_next();
        // Next match should be on line 1, col 4.
        assert_eq!(app.cursor.line, 1);
        assert_eq!(app.cursor.col, 4);
    }

    #[test]
    fn search_wraps_around() {
        let mut app = make_app("foo\nbar\nfoo");
        app.search_query = "foo".to_string();
        app.cursor.line = 2;
        app.cursor.col = 0;
        app.search_next();
        // Should wrap to line 0.
        assert_eq!(app.cursor.line, 0);
    }

    #[test]
    fn search_no_match_notifies() {
        let mut app = make_app("hello");
        app.search_query = "xyz".to_string();
        app.search_next();
        assert_eq!(app.message.as_deref(), Some("no match"));
    }

    #[test]
    fn handle_pending_gg_moves_to_top() {
        let mut app = make_app(&"x\n".repeat(20));
        app.cursor.line = 15;
        // Simulate pressing 'g' twice (Normal mode already has pending='g').
        app.pending = Some('g');
        app.handle_pending('g', KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.cursor.line, 0);
    }
}
