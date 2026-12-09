//! The Dashboard contract and registry.
//!
//! A [`Dashboard`] is a structured view + editor over a [`Buffer`]. The buffer
//! is always the source of truth; the dashboard reads from it on render and
//! writes structured edits back via `on_key` / `run_command`.
//!
//! # Encapsulation rule (forward-compat for plugins)
//!
//! The trait's public signatures reference **only** Facet-owned types:
//! [`FacetKey`], [`FacetCode`], [`FacetModifiers`], [`FacetRect`],
//! [`FacetStyle`], [`FacetColor`], [`FacetFrame`], [`FacetLine`],
//! [`FacetSpan`], [`Buffer`], [`Diagnostic`], [`Command`], [`EventOutcome`].
//!
//! No type from `ratatui` or `crossterm` appears in any trait method
//! signature. Conversions from `crossterm::event::KeyEvent` and to internal
//! ratatui primitives are encapsulated in the wrapper structs'
//! `from_crossterm` / `Into<ratatui::...>` impls.

use std::path::Path;

use crate::buffer::Buffer;

pub mod text_view;

// =====================================================================
// Identifiers and outcome
// =====================================================================

/// Stable dashboard identifier (`"env"`, `"json"`, `"text"`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FacetId(pub &'static str);

impl std::fmt::Display for FacetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What a dashboard did with a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventOutcome {
    /// The key was handled; do not propagate.
    Consumed,
    /// The dashboard declined; fall through to the generic text editor.
    Ignored,
}

// =====================================================================
// Diagnostics and commands
// =====================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub line: Option<usize>,
}

impl Diagnostic {
    pub fn error(msg: impl Into<String>, line: Option<usize>) -> Self {
        Self { severity: Severity::Error, message: msg.into(), line }
    }
    pub fn warning(msg: impl Into<String>, line: Option<usize>) -> Self {
        Self { severity: Severity::Warning, message: msg.into(), line }
    }
    pub fn info(msg: impl Into<String>, line: Option<usize>) -> Self {
        Self { severity: Severity::Info, message: msg.into(), line }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub keybinding: Option<KeyChord>,
}

impl Command {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), keybinding: None }
    }
    pub fn with_key(mut self, k: KeyChord) -> Self {
        self.keybinding = Some(k);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyChord {
    pub key: FacetKey,
}

// =====================================================================
// Encapsulated input: FacetKey
// =====================================================================

/// A keyboard event, decoupled from `crossterm::event::KeyEvent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FacetKey {
    pub code: FacetCode,
    pub modifiers: FacetModifiers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacetCode {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Esc,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    Insert,
    F(u8),
    Null,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FacetModifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

impl FacetModifiers {
    pub fn none() -> Self {
        Self::default()
    }
    pub fn ctrl() -> Self {
        Self { control: true, ..Self::default() }
    }
}

impl FacetKey {
    /// Constructs a plain character key (no modifiers).
    pub fn char(c: char) -> Self {
        Self { code: FacetCode::Char(c), modifiers: FacetModifiers::none() }
    }

    /// Constructs a Ctrl+<char> key.
    pub fn ctrl(c: char) -> Self {
        Self {
            code: FacetCode::Char(c),
            modifiers: FacetModifiers::ctrl(),
        }
    }

    /// Constructs from a `crossterm::event::KeyEvent`. This is the **only**
    /// place in the crate that touches `crossterm::event`; the rest of the
    /// code works with [`FacetKey`].
    pub fn from_crossterm(ev: crossterm::event::KeyEvent) -> Self {
        use crossterm::event::{KeyCode as C, KeyModifiers as M};
        let code = match ev.code {
            C::Char(c) => FacetCode::Char(c),
            C::Enter => FacetCode::Enter,
            C::Tab => FacetCode::Tab,
            C::BackTab => FacetCode::Tab,
            C::Backspace => FacetCode::Backspace,
            C::Esc => FacetCode::Esc,
            C::Left => FacetCode::Left,
            C::Right => FacetCode::Right,
            C::Up => FacetCode::Up,
            C::Down => FacetCode::Down,
            C::Home => FacetCode::Home,
            C::End => FacetCode::End,
            C::PageUp => FacetCode::PageUp,
            C::PageDown => FacetCode::PageDown,
            C::Delete => FacetCode::Delete,
            C::Insert => FacetCode::Insert,
            C::F(n) => FacetCode::F(n),
            C::Null | C::CapsLock | C::ScrollLock | C::NumLock | C::PrintScreen
            | C::Pause | C::Menu | C::KeypadBegin | C::Media(_) | C::Modifier(_) => {
                FacetCode::Null
            }
        };
        let mods = ev.modifiers;
        FacetKey {
            code,
            modifiers: FacetModifiers {
                shift: mods.contains(M::SHIFT),
                control: mods.contains(M::CONTROL),
                alt: mods.contains(M::ALT),
            },
        }
    }
}

// =====================================================================
// Encapsulated render geometry: FacetRect
// =====================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FacetRect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl FacetRect {
    pub fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self { x, y, width, height }
    }
    /// Returns true if width or height is 0.
    pub fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

impl From<ratatui::layout::Rect> for FacetRect {
    fn from(r: ratatui::layout::Rect) -> Self {
        Self { x: r.x, y: r.y, width: r.width, height: r.height }
    }
}

impl From<FacetRect> for ratatui::layout::Rect {
    fn from(r: FacetRect) -> Self {
        Self { x: r.x, y: r.y, width: r.width, height: r.height }
    }
}

// =====================================================================
// Encapsulated styling: FacetStyle / FacetColor
// =====================================================================

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FacetStyle {
    pub fg: Option<FacetColor>,
    pub bg: Option<FacetColor>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
    pub reversed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacetColor {
    Reset,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    Gray,
    DarkGray,
    LightRed,
    LightGreen,
    LightYellow,
    LightBlue,
    LightMagenta,
    LightCyan,
    White,
    Rgb(u8, u8, u8),
    Indexed(u8),
}

impl From<FacetColor> for ratatui::style::Color {
    fn from(c: FacetColor) -> Self {
        use ratatui::style::Color as C;
        match c {
            FacetColor::Reset => C::Reset,
            FacetColor::Black => C::Black,
            FacetColor::Red => C::Red,
            FacetColor::Green => C::Green,
            FacetColor::Yellow => C::Yellow,
            FacetColor::Blue => C::Blue,
            FacetColor::Magenta => C::Magenta,
            FacetColor::Cyan => C::Cyan,
            FacetColor::Gray => C::Gray,
            FacetColor::DarkGray => C::DarkGray,
            FacetColor::LightRed => C::LightRed,
            FacetColor::LightGreen => C::LightGreen,
            FacetColor::LightYellow => C::LightYellow,
            FacetColor::LightBlue => C::LightBlue,
            FacetColor::LightMagenta => C::LightMagenta,
            FacetColor::LightCyan => C::LightCyan,
            FacetColor::White => C::White,
            FacetColor::Rgb(r, g, b) => C::Rgb(r, g, b),
            FacetColor::Indexed(i) => C::Indexed(i),
        }
    }
}

impl From<FacetStyle> for ratatui::style::Style {
    fn from(s: FacetStyle) -> Self {
        use ratatui::style::Modifier;
        let mut style = ratatui::style::Style::default();
        if let Some(fg) = s.fg {
            style = style.fg(fg.into());
        }
        if let Some(bg) = s.bg {
            style = style.bg(bg.into());
        }
        if s.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if s.italic {
            style = style.add_modifier(Modifier::ITALIC);
        }
        if s.underline {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        if s.dim {
            style = style.add_modifier(Modifier::DIM);
        }
        if s.reversed {
            style = style.add_modifier(Modifier::REVERSED);
        }
        style
    }
}

// =====================================================================
// Encapsulated text: FacetLine / FacetSpan
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct FacetLine {
    pub spans: Vec<FacetSpan>,
    pub style: FacetStyle,
}

impl FacetLine {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { spans: vec![FacetSpan::plain(text)], style: FacetStyle::default() }
    }
    pub fn styled(text: impl Into<String>, style: FacetStyle) -> Self {
        Self { spans: vec![FacetSpan { text: text.into(), style }], style: FacetStyle::default() }
    }
    pub fn from_spans(spans: Vec<FacetSpan>) -> Self {
        Self { spans, style: FacetStyle::default() }
    }
}

impl From<FacetLine> for ratatui::text::Line<'static> {
    fn from(line: FacetLine) -> Self {
        let spans: Vec<ratatui::text::Span> =
            line.spans.into_iter().map(Into::into).collect();
        let mut l = ratatui::text::Line::from(spans);
        l.style = line.style.into();
        l
    }
}

#[derive(Debug, Clone)]
pub struct FacetSpan {
    pub text: String,
    pub style: FacetStyle,
}

impl FacetSpan {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), style: FacetStyle::default() }
    }
    pub fn styled(text: impl Into<String>, style: FacetStyle) -> Self {
        Self { text: text.into(), style }
    }
}

impl From<FacetSpan> for ratatui::text::Span<'static> {
    fn from(span: FacetSpan) -> Self {
        ratatui::text::Span::styled(span.text, span.style)
    }
}

// =====================================================================
// Encapsulated Frame: FacetFrame
// =====================================================================

/// Wrapper around `ratatui::Frame`. The dashboard only ever interacts with
/// the frame through these methods; the ratatui type is private.
pub struct FacetFrame<'f, 'a> {
    inner: &'f mut ratatui::Frame<'a>,
}

impl<'f, 'a> FacetFrame<'f, 'a> {
    /// Wraps a `ratatui::Frame`. Called by the app's render loop.
    pub fn new(frame: &'f mut ratatui::Frame<'a>) -> Self {
        Self { inner: frame }
    }

    /// Full drawable area available to this frame.
    pub fn area(&self) -> FacetRect {
        self.inner.area().into()
    }

    /// Positions the terminal cursor (visible if the terminal supports it).
    pub fn set_cursor(&mut self, x: u16, y: u16) {
        self.inner.set_cursor_position((x, y));
    }

    /// Clears the area (fills with spaces).
    pub fn clear(&mut self, area: FacetRect) {
        let r: ratatui::layout::Rect = area.into();
        self.inner.render_widget(ratatui::widgets::Clear, r);
    }

    /// Renders plain text in the area with the given style.
    pub fn render_text(&mut self, area: FacetRect, text: &str, style: FacetStyle) {
        let r: ratatui::layout::Rect = area.into();
        let p = ratatui::widgets::Paragraph::new(text).style(style);
        self.inner.render_widget(p, r);
    }

    /// Renders multiple styled lines in the area.
    pub fn render_lines(&mut self, area: FacetRect, lines: Vec<FacetLine>) {
        let r: ratatui::layout::Rect = area.into();
        let ratatui_lines: Vec<ratatui::text::Line> =
            lines.into_iter().map(Into::into).collect();
        let p = ratatui::widgets::Paragraph::new(ratatui_lines);
        self.inner.render_widget(p, r);
    }

    /// Renders a single line of plain text at the top of `area`, with an
    /// optional background color. Convenience for status-like rows.
    pub fn render_status_row(
        &mut self,
        area: FacetRect,
        segments: &[(&str, FacetStyle)],
    ) {
        if area.is_empty() {
            return;
        }
        let spans: Vec<ratatui::text::Span> = segments
            .iter()
            .map(|(t, s)| ratatui::text::Span::styled(*t, *s))
            .collect();
        let line = ratatui::text::Line::from(spans);
        let r: ratatui::layout::Rect = area.into();
        self.inner
            .render_widget(ratatui::widgets::Paragraph::new(line), r);
    }
}

// =====================================================================
// Command execution context
// =====================================================================

/// Context passed to [`Dashboard::run_command`]. Allows the dashboard to ask
/// the app to surface a notification in the status bar without depending on
/// the app's concrete type.
pub struct Ctx<'a> {
    notify: &'a mut dyn FnMut(String),
}

impl<'a> Ctx<'a> {
    pub fn new(notify: &'a mut dyn FnMut(String)) -> Self {
        Self { notify }
    }
    /// Surface a message in the status bar.
    pub fn notify(&mut self, msg: impl Into<String>) {
        (self.notify)(msg.into());
    }
}

// =====================================================================
// The trait
// =====================================================================

/// A structured view + editor over a [`Buffer`].
///
/// Implementors:
/// - provide `probe` to declare whether they handle a given file,
/// - render the buffer's "face" via `render`,
/// - handle keys via `on_key` (returning `Ignored` to defer to the generic
///   editor),
/// - emit `Diagnostic`s for the status bar,
/// - expose `Command`s to the palette and execute them via `run_command`.
///
/// The buffer is always the source of truth. Dashboards do not own the text;
/// they mutate the buffer through `&mut Buffer`.
pub trait Dashboard: Send {
    /// Stable identifier.
    fn id(&self) -> FacetId;

    /// Returns `Some(self)` if this dashboard handles `path` (with leading
    /// content `head`). Returns `None` otherwise.
    fn probe(path: &Path, head: &str) -> Option<Box<dyn Dashboard>>
    where
        Self: Sized;

    /// Render the dashboard inside `area`. Must not mutate `buf`.
    ///
    /// The dashboard is responsible for setting the terminal cursor (via
    /// [`FacetFrame::set_cursor`]) if it has a cursor of its own. The text
    /// fallback uses [`Dashboard::sync_editor_state`] to receive the generic
    /// editor's cursor before render.
    fn render(&mut self, buf: &Buffer, area: FacetRect, frame: &mut FacetFrame);

    /// Handle `key`. May mutate `buf` for structured edits. Returns
    /// [`EventOutcome::Consumed`] if handled, [`EventOutcome::Ignored`] to
    /// fall through to the generic editor.
    fn on_key(&mut self, key: FacetKey, buf: &mut Buffer) -> EventOutcome;

    /// Recompute diagnostics. Called after every buffer mutation.
    fn diagnostics(&self, buf: &Buffer) -> Vec<Diagnostic>;

    /// Push the generic editor's cursor and scroll position into the
    /// dashboard. Called by the app before `render`. Dashboards that own
    /// their own cursor (env, json) can ignore this; the text fallback uses
    /// it to position the cursor and clip the viewport.
    fn sync_editor_state(
        &mut self,
        _cursor_line: usize,
        _cursor_col: usize,
        _scroll: usize,
    ) {
    }

    /// Commands exposed in the palette (e.g. `"env.compare_with"`,
    /// `"json.format"`). Empty by default.
    fn commands(&self) -> Vec<Command> {
        Vec::new()
    }

    /// Execute a command by id. Errors become a status-bar notification.
    fn run_command(
        &mut self,
        id: &str,
        buf: &mut Buffer,
        ctx: &mut Ctx,
    ) -> Result<(), String> {
        let _ = (id, buf, ctx);
        Err(format!("unknown command: {id}"))
    }
}

// =====================================================================
// Registry
// =====================================================================

/// Function pointer for a dashboard probe.
type ProbeFn = fn(&Path, &str) -> Option<Box<dyn Dashboard>>;

/// Holds registered dashboard probes, tried in registration order. The first
/// match wins. If no probe matches, the registry falls back to a fresh
/// [`text_view::TextViewDashboard`].
pub struct DashboardRegistry {
    probes: Vec<ProbeFn>,
}

impl DashboardRegistry {
    pub fn new() -> Self {
        Self { probes: Vec::new() }
    }

    /// Register a dashboard type. Probes are tried in registration order.
    pub fn register<D>(&mut self)
    where
        D: Dashboard + Default + Send + 'static,
    {
        self.probes.push(D::probe);
    }

    /// Try each registered probe and return the first match. If none match,
    /// return a fresh `TextViewDashboard` (the fallback).
    pub fn probe(&self, path: &Path, head: &str) -> Box<dyn Dashboard> {
        for p in &self.probes {
            if let Some(d) = p(path, head) {
                tracing::debug!(dashboard = %d.id(), "matched dashboard");
                return d;
            }
        }
        tracing::debug!("no dashboard matched; falling back to text_view");
        Box::new(text_view::TextViewDashboard::default())
    }
}

impl Default for DashboardRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trivial test dashboard: probe always returns None (so the registry's
    /// fallback is exercised); render/on_key are no-ops.
    #[derive(Default)]
    struct Stub;

    impl Dashboard for Stub {
        fn id(&self) -> FacetId {
            FacetId("stub")
        }
        fn probe(_path: &Path, _head: &str) -> Option<Box<dyn Dashboard>> {
            None
        }
        fn render(&mut self, _buf: &Buffer, _area: FacetRect, _frame: &mut FacetFrame) {}
        fn on_key(&mut self, _key: FacetKey, _buf: &mut Buffer) -> EventOutcome {
            EventOutcome::Ignored
        }
        fn diagnostics(&self, _buf: &Buffer) -> Vec<Diagnostic> {
            Vec::new()
        }
    }

    #[test]
    fn registry_falls_back_to_text_view() {
        let reg = DashboardRegistry::default();
        let d = reg.probe(Path::new("/nope"), "");
        assert_eq!(d.id(), FacetId("text"));
    }

    #[test]
    fn registry_returns_first_match() {
        let mut reg = DashboardRegistry::new();
        reg.register::<Stub>();
        // Stub.probe returns None, so the registry still falls back to text.
        let d = reg.probe(Path::new("/x"), "");
        assert_eq!(d.id(), FacetId("text"));
    }

    #[test]
    fn facet_key_from_crossterm_char() {
        let ev = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('a'),
            crossterm::event::KeyModifiers::NONE,
        );
        let k = FacetKey::from_crossterm(ev);
        assert_eq!(k.code, FacetCode::Char('a'));
        assert_eq!(k.modifiers, FacetModifiers::none());
    }

    #[test]
    fn facet_key_ctrl_c() {
        let ev = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('c'),
            crossterm::event::KeyModifiers::CONTROL,
        );
        let k = FacetKey::from_crossterm(ev);
        assert_eq!(k.code, FacetCode::Char('c'));
        assert!(k.modifiers.control);
    }

    #[test]
    fn facet_rect_round_trip() {
        let r = FacetRect::new(1, 2, 3, 4);
        let rr: ratatui::layout::Rect = r.into();
        assert_eq!(rr.x, 1);
        assert_eq!(rr.y, 2);
        assert_eq!(rr.width, 3);
        assert_eq!(rr.height, 4);
        let back: FacetRect = rr.into();
        assert_eq!(back, r);
    }
}
