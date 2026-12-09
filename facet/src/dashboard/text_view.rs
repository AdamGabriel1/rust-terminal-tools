//! The trivial "text" dashboard. Used as the fallback when no specific
//! dashboard matches a file. Also serves as the contract sanity-check: if
//! `TextViewDashboard` fits the [`Dashboard`] trait cleanly, the trait is
//! sound for the more structured dashboards (`env`, `json`).
//!
//! `TextViewDashboard` never consumes keys (every `on_key` returns
//! [`EventOutcome::Ignored`]); the app's generic editor handles all editing.
//! It does, however, position the terminal cursor at the editor's cursor
//! using state pushed in via [`Dashboard::sync_editor_state`].

use std::path::Path;

use crate::buffer::Buffer;
use crate::dashboard::{
    Diagnostic, Dashboard, EventOutcome, FacetFrame, FacetId, FacetLine, FacetRect,
};

/// Plain-text fallback dashboard.
#[derive(Debug, Default)]
pub struct TextViewDashboard {
    cursor_line: usize,
    cursor_col: usize,
    scroll: usize,
}

impl TextViewDashboard {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Dashboard for TextViewDashboard {
    fn id(&self) -> FacetId {
        FacetId("text")
    }

    fn probe(_path: &Path, _head: &str) -> Option<Box<dyn Dashboard>> {
        // text_view is the fallback; it never actively matches. The registry
        // constructs it when no other dashboard matches.
        None
    }

    fn render(&mut self, buf: &Buffer, area: FacetRect, frame: &mut FacetFrame) {
        if area.is_empty() {
            return;
        }
        let height = area.height as usize;
        let total = buf.len_lines();
        // Build the visible window of lines, starting at `scroll` and clipped
        // to `area.height`. We intentionally do not wrap long lines (matches
        // Vim's default `nowrap`); the app may add wrapping in a later
        // milestone.
        let end = (self.scroll + height).min(total).max(self.scroll);
        let mut lines: Vec<FacetLine> = Vec::with_capacity(end - self.scroll);
        for i in self.scroll..end {
            lines.push(FacetLine::plain(buf.line(i)));
        }
        frame.render_lines(area, lines);

        // Position the terminal cursor at (cursor_col, cursor_line - scroll),
        // clipped to the visible viewport.
        let visible_line = self.cursor_line.saturating_sub(self.scroll);
        if visible_line < height {
            let max_col = area.width.saturating_sub(1);
            let cx = area.x + (self.cursor_col as u16).min(max_col);
            let cy = area.y + visible_line as u16;
            frame.set_cursor(cx, cy);
        }
    }

    fn on_key(&mut self, _key: crate::dashboard::FacetKey, _buf: &mut Buffer) -> EventOutcome {
        // text_view defers all key handling to the generic editor.
        EventOutcome::Ignored
    }

    fn diagnostics(&self, _buf: &Buffer) -> Vec<Diagnostic> {
        // Plain text has no structural diagnostics.
        Vec::new()
    }

    fn sync_editor_state(
        &mut self,
        cursor_line: usize,
        cursor_col: usize,
        scroll: usize,
    ) {
        self.cursor_line = cursor_line;
        self.cursor_col = cursor_col;
        self.scroll = scroll;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;
    use crate::dashboard::{Dashboard, FacetFrame, FacetRect};

    fn buf_with(s: &str) -> Buffer {
        let mut b = Buffer::scratch();
        b.insert(0, s).unwrap();
        b
    }

    #[test]
    fn id_is_text() {
        assert_eq!(TextViewDashboard::default().id(), FacetId("text"));
    }

    #[test]
    fn probe_returns_none() {
        assert!(TextViewDashboard::probe(std::path::Path::new(".env"), "").is_none());
    }

    #[test]
    fn on_key_always_ignored() {
        let mut d = TextViewDashboard::default();
        let mut b = buf_with("hi");
        let k = crate::dashboard::FacetKey::char('a');
        assert_eq!(d.on_key(k, &mut b), EventOutcome::Ignored);
    }

    #[test]
    fn diagnostics_empty() {
        let d = TextViewDashboard::default();
        let b = buf_with("hi");
        assert!(d.diagnostics(&b).is_empty());
    }

    /// Render smoke test: draws the dashboard into a `TestBackend` and asserts
    /// the buffer actually received the text. This exercises the full
    /// `FacetFrame` → `ratatui::Frame` → `Buffer` path and is the closest we
    /// get to a visual check without a real PTY.
    #[test]
    fn render_writes_text_into_test_backend() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let buf = buf_with("alpha\nbeta\ngamma\n");
        let mut dash = TextViewDashboard::default();
        dash.sync_editor_state(0, 0, 0);

        let backend = TestBackend::new(20, 4);
        let mut term = Terminal::new(backend).unwrap();
        term.draw(|frame| {
            let area: FacetRect = frame.area().into();
            let mut ff = FacetFrame::new(frame);
            dash.render(&buf, area, &mut ff);
        })
        .unwrap();

        let rendered: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered.contains("alpha"), "expected 'alpha' in render");
        assert!(rendered.contains("beta"), "expected 'beta' in render");
        assert!(rendered.contains("gamma"), "expected 'gamma' in render");
    }

    /// Cursor positioning: with the cursor at line 2 col 3 (within the
    /// visible viewport), `render` should call `set_cursor` at the matching
    /// screen position.
    #[test]
    fn render_sets_cursor_at_editor_position() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let buf = buf_with("hello\nworld\n");
        let mut dash = TextViewDashboard::default();
        // Cursor on "world" (line 1), col 2 ('r').
        dash.sync_editor_state(1, 2, 0);

        let backend = TestBackend::new(20, 4);
        let mut term = Terminal::new(backend).unwrap();
        term.draw(|frame| {
            let area: FacetRect = frame.area().into();
            let mut ff = FacetFrame::new(frame);
            dash.render(&buf, area, &mut ff);
        })
        .unwrap();

        // TestBackend stores the cursor position set via set_cursor_position.
        let pos = term.backend().cursor_position();
        assert_eq!(pos.x, 2, "cursor x should be col 2");
        assert_eq!(pos.y, 1, "cursor y should be line 1 (relative to viewport)");
    }

    /// Scroll: with scroll=1, the first visible line should be the second
    /// line of the buffer.
    #[test]
    fn render_respects_scroll_offset() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let buf = buf_with("line0\nline1\nline2\nline3\n");
        let mut dash = TextViewDashboard::default();
        dash.sync_editor_state(2, 0, 1); // scroll past line 0

        let backend = TestBackend::new(20, 4);
        let mut term = Terminal::new(backend).unwrap();
        term.draw(|frame| {
            let area: FacetRect = frame.area().into();
            let mut ff = FacetFrame::new(frame);
            dash.render(&buf, area, &mut ff);
        })
        .unwrap();

        let rendered: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(!rendered.contains("line0"), "line0 should be scrolled out");
        assert!(rendered.contains("line1"), "line1 should be visible");
        assert!(rendered.contains("line2"), "line2 should be visible");
    }
}
