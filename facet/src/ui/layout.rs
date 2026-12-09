//! Top-level layout: sidebar (file tree) | editor (dashboard) | status bar.

use ratatui::layout::{Constraint, Direction, Layout as RLayout, Rect};

/// Three-pane layout for the main editor view.
#[derive(Debug, Clone, Copy)]
pub struct AppLayout {
    /// File tree sidebar. May be zero-sized when hidden.
    pub sidebar: Rect,
    /// Main editor area where the dashboard renders.
    pub editor: Rect,
    /// Bottom status bar (1 row).
    pub statusbar: Rect,
}

const SIDEBAR_WIDTH: u16 = 24;
const STATUSBAR_HEIGHT: u16 = 1;

/// Computes the layout for the given terminal area.
///
/// `sidebar_visible` controls whether the file tree is shown. When hidden,
/// the sidebar rect is zero-sized and the editor takes the full width.
pub fn compute(area: Rect, sidebar_visible: bool) -> AppLayout {
    let cols = if sidebar_visible {
        vec![Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(1)]
    } else {
        vec![Constraint::Length(0), Constraint::Min(1)]
    };
    let outer = RLayout::default()
        .direction(Direction::Horizontal)
        .constraints(cols)
        .split(area);
    let sidebar = outer[0];

    let inner = RLayout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),
            Constraint::Length(STATUSBAR_HEIGHT),
        ])
        .split(outer[1]);

    AppLayout {
        sidebar,
        editor: inner[0],
        statusbar: inner[1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_with_sidebar() {
        let l = compute(Rect::new(0, 0, 80, 24), true);
        assert_eq!(l.sidebar.width, SIDEBAR_WIDTH);
        assert_eq!(l.sidebar.height, 24);
        assert_eq!(l.editor.width, 80 - SIDEBAR_WIDTH);
        assert_eq!(l.editor.height, 23);
        assert_eq!(l.statusbar.width, 80 - SIDEBAR_WIDTH);
        assert_eq!(l.statusbar.height, 1);
    }

    #[test]
    fn layout_without_sidebar() {
        let l = compute(Rect::new(0, 0, 80, 24), false);
        assert_eq!(l.sidebar.width, 0);
        assert_eq!(l.editor.width, 80);
        assert_eq!(l.editor.height, 23);
        assert_eq!(l.statusbar.height, 1);
    }
}
