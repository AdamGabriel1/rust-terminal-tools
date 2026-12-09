//! Sidebar file tree. Lists entries in the directory containing the current
//! buffer's path (or the CWD if no path). Read-only in the MVP — navigation
//! and open-on-Enter land in a later milestone.

use std::path::{Path, PathBuf};

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;

/// A simple sorted file list. Directories first, then files, alphabetical.
pub struct FileTree {
    entries: Vec<PathBuf>,
    base: Option<PathBuf>,
    selected: usize,
}

impl FileTree {
    /// Builds a file tree by listing `dir`. Falls back to an empty tree if
    /// the directory cannot be read.
    pub fn from_dir(dir: &Path) -> Self {
        let mut entries: Vec<PathBuf> = match std::fs::read_dir(dir) {
            Ok(rd) => rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .collect(),
            Err(_) => Vec::new(),
        };
        entries.sort_by(|a, b| {
            let a_is_dir = a.is_dir();
            let b_is_dir = b.is_dir();
            b_is_dir
                .cmp(&a_is_dir)
                .then_with(|| a.file_name().cmp(&b.file_name()))
        });
        Self {
            entries,
            base: Some(dir.to_path_buf()),
            selected: 0,
        }
    }

    /// Builds an empty tree (no path / no directory).
    pub fn empty() -> Self {
        Self {
            entries: Vec::new(),
            base: None,
            selected: 0,
        }
    }

    /// Returns the path of the selected entry, if any.
    pub fn selected_path(&self) -> Option<&Path> {
        self.entries.get(self.selected).map(|p| p.as_path())
    }

    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns true if the tree has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Moves the selection up (clamped at 0).
    pub fn move_up(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        }
    }

    /// Moves the selection down (clamped at the last entry).
    pub fn move_down(&mut self) {
        if self.selected + 1 < self.entries.len() {
            self.selected += 1;
        }
    }

    /// Returns the base directory, if any.
    pub fn base(&self) -> Option<&Path> {
        self.base.as_deref()
    }
}

pub fn render(frame: &mut Frame, area: Rect, tree: &FileTree, current: Option<&Path>) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let title = tree
        .base()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "(no dir)".to_string());

    let mut lines: Vec<Line> = Vec::with_capacity(tree.len());
    for (i, entry) in tree.entries.iter().enumerate() {
        let name = entry
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("(invalid)");
        let is_dir = entry.is_dir();
        let marker = if is_dir { "/" } else { " " };
        let label = format!("{marker}{name}");

        let is_current = current
            .and_then(|c| c.canonicalize().ok())
            .and_then(|c| entry.canonicalize().ok().map(|e| e == c))
            .unwrap_or(false);

        let is_selected = i == tree.selected;

        let style = if is_selected {
            Style::default().bg(Color::DarkGray).add_modifier(Modifier::BOLD)
        } else if is_current {
            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
        } else if is_dir {
            Style::default().fg(Color::Blue)
        } else {
            Style::default().fg(Color::Reset)
        };

        let span = Span::styled(label, style);
        lines.push(Line::from(span));
    }

    let block = Block::default()
        .borders(Borders::LEFT)
        .title(format!(" {title} "))
        .style(Style::default().fg(Color::DarkGray));
    let p = Paragraph::new(lines).block(block);
    frame.render_widget(p, area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_tree() {
        let t = FileTree::empty();
        assert!(t.is_empty());
        assert_eq!(t.len(), 0);
        assert!(t.selected_path().is_none());
    }

    #[test]
    fn move_down_clamps() {
        let mut t = FileTree {
            entries: vec![PathBuf::from("a"), PathBuf::from("b")],
            base: None,
            selected: 0,
        };
        t.move_down();
        assert_eq!(t.selected, 1);
        t.move_down();
        assert_eq!(t.selected, 1);
    }

    #[test]
    fn move_up_clamps() {
        let mut t = FileTree {
            entries: vec![PathBuf::from("a"), PathBuf::from("b")],
            base: None,
            selected: 1,
        };
        t.move_up();
        assert_eq!(t.selected, 0);
        t.move_up();
        assert_eq!(t.selected, 0);
    }
}
