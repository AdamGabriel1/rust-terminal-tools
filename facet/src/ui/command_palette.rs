//! Command palette with fuzzy matching via `nucleo-matcher`.
//!
//! MVP M2 ships the built-in commands `w` (save), `q` (quit), `wq` (save and
//! quit). Dashboard commands (empty for the text fallback) are merged in when
//! the palette opens. Fuzzy filtering uses `nucleo-matcher`'s `Pattern` API.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32String};
use ratatui::layout::{Constraint, Direction, Layout as RLayout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph};
use ratatui::Frame;

use crate::dashboard::Command;

/// Outcome of executing a palette command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    /// Save the current buffer.
    Save,
    /// Quit the app.
    Quit,
    /// Save then quit.
    SaveQuit,
    /// Run a dashboard command by id.
    Dashboard(String),
    /// No action (palette dismissed without selection).
    Cancel,
}

/// The palette state. Owned by the [`crate::app::App`] when the user opens it
/// with `:`.
pub struct CommandPalette {
    items: Vec<Command>,
    query: String,
    selected: usize,
    matched: Vec<usize>, // indices into items
}

impl CommandPalette {
    /// Builds a fresh palette from built-in + dashboard commands.
    pub fn new(builtin: Vec<Command>, dashboard: Vec<Command>) -> Self {
        let mut items = builtin;
        items.extend(dashboard);
        let mut p = Self {
            items,
            query: String::new(),
            selected: 0,
            matched: Vec::new(),
        };
        p.recompute();
        p
    }

    /// Appends a character to the query and recomputes matches.
    pub fn push_char(&mut self, c: char) {
        self.query.push(c);
        self.recompute();
    }

    /// Removes the last character of the query.
    pub fn backspace(&mut self) {
        self.query.pop();
        self.recompute();
    }

    /// Moves the selection up (wraps around).
    pub fn up(&mut self) {
        if !self.matched.is_empty() {
            self.selected = (self.selected + self.matched.len() - 1) % self.matched.len();
        }
    }

    /// Moves the selection down (wraps around).
    pub fn down(&mut self) {
        if !self.matched.is_empty() {
            self.selected = (self.selected + 1) % self.matched.len();
        }
    }

    /// Returns the action for the currently selected match, or `Cancel` if
    /// there are no matches.
    pub fn execute(&self) -> PaletteAction {
        let Some(&idx) = self.matched.get(self.selected) else {
            return PaletteAction::Cancel;
        };
        let cmd = &self.items[idx];
        match cmd.id.as_str() {
            "w" => PaletteAction::Save,
            "q" => PaletteAction::Quit,
            "wq" => PaletteAction::SaveQuit,
            other => PaletteAction::Dashboard(other.to_string()),
        }
    }

    fn recompute(&mut self) {
        if self.query.is_empty() {
            self.matched = (0..self.items.len()).collect();
            self.selected = 0;
            return;
        }
        let mut matcher = Matcher::new(Config::DEFAULT);
        let pattern = Pattern::parse(
            &self.query,
            CaseMatching::Smart,
            Normalization::default(),
        );
        // Score each command. We match the query against both the command
        // `id` (e.g. "w", "wq", "env.compare_with") and the human-readable
        // `label` (e.g. "save buffer"), keeping the higher score. This lets
        // the user type either form to filter.
        let mut matched: Vec<(usize, u32)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, cmd)| {
                let id_haystack = Utf32String::from(cmd.id.as_str());
                let label_haystack = Utf32String::from(cmd.label.as_str());
                let id_score = pattern.score(id_haystack.slice(..), &mut matcher);
                let label_score = pattern.score(label_haystack.slice(..), &mut matcher);
                id_score.max(label_score).map(|score| (i, score))
            })
            .collect();
        // Higher score first.
        matched.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        self.matched = matched.into_iter().map(|(i, _)| i).collect();
        if self.selected >= self.matched.len() {
            self.selected = 0;
        }
    }

    /// Current query string (for rendering).
    pub fn query(&self) -> &str {
        &self.query
    }
}

/// Renders the palette as a centered overlay near the bottom of the screen.
pub fn render(frame: &mut Frame, area: Rect, palette: &CommandPalette) {
    if area.width < 20 || area.height < 3 {
        return;
    }
    // Center the palette horizontally, anchored at the bottom.
    let width = area.width.min(60);
    let height: u16 = 8;
    let x = area.x + (area.width - width) / 2;
    let y = area.y + area.height.saturating_sub(height + 1);
    let popup = Rect::new(x, y, width, height);

    // Clear the popup area.
    frame.render_widget(Clear, popup);

    let chunks = RLayout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(popup);

    let input_block = Block::default()
        .borders(Borders::ALL)
        .title(" Command ")
        .style(Style::default().fg(Color::Cyan));
    let input = Paragraph::new(format!(":{}", palette.query())).block(input_block);
    frame.render_widget(input, chunks[0]);

    let items: Vec<ListItem> = palette
        .matched
        .iter()
        .enumerate()
        .map(|(rank, &idx)| {
            let cmd = &palette.items[idx];
            let style = if rank == palette.selected {
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let line = Line::from(vec![
                Span::styled(format!(" {} ", cmd.id), Style::default().fg(Color::Yellow)),
                Span::styled(cmd.label.clone(), style),
            ]);
            ListItem::new(line)
        })
        .collect();
    let list = List::new(items).block(Block::default().borders(Borders::ALL));
    frame.render_widget(list, chunks[1]);
}

/// Returns the built-in commands available in every palette instance.
pub fn builtin_commands() -> Vec<Command> {
    vec![
        Command::new("w", "save buffer"),
        Command::new("q", "quit facet"),
        Command::new("wq", "save and quit"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmds() -> Vec<Command> {
        builtin_commands()
    }

    #[test]
    fn empty_query_matches_all() {
        let p = CommandPalette::new(cmds(), vec![]);
        assert_eq!(p.matched.len(), 3);
    }

    #[test]
    fn exact_prefix_match() {
        let mut p = CommandPalette::new(cmds(), vec![]);
        p.push_char('w');
        // Should match "w" and "wq".
        assert!(p.matched.len() >= 2);
        assert_eq!(p.execute(), PaletteAction::Save);
    }

    #[test]
    fn exact_wq_match() {
        let mut p = CommandPalette::new(cmds(), vec![]);
        for c in "wq".chars() {
            p.push_char(c);
        }
        assert!(!p.matched.is_empty());
        // The top match must be wq (highest score).
        assert_eq!(p.execute(), PaletteAction::SaveQuit);
    }

    #[test]
    fn q_matches_quit() {
        let mut p = CommandPalette::new(cmds(), vec![]);
        p.push_char('q');
        // wq also fuzzy-matches "q" (since "wq" contains "q"); pick the first.
        let action = p.execute();
        assert!(matches!(action, PaletteAction::Quit | PaletteAction::SaveQuit));
    }

    #[test]
    fn down_and_up_wrap() {
        let mut p = CommandPalette::new(cmds(), vec![]);
        let before = p.selected;
        p.down();
        p.down();
        p.down();
        p.up();
        // Selection is somewhere in [0, matched.len()).
        assert!(p.selected < p.matched.len());
        let _ = before;
    }

    #[test]
    fn dashboard_commands_merged() {
        let dash = vec![Command::new("env.compare_with", "compare with another env")];
        let p = CommandPalette::new(cmds(), dash);
        // 3 built-in + 1 dashboard
        assert_eq!(p.items.len(), 4);
    }

    #[test]
    fn execute_unknown_dashboard_command() {
        let dash = vec![Command::new("env.compare_with", "compare")];
        let mut p = CommandPalette::new(cmds(), dash);
        for c in "envcompare".chars() {
            p.push_char(c);
        }
        if let PaletteAction::Dashboard(id) = p.execute() {
            assert_eq!(id, "env.compare_with");
        } else {
            panic!("expected Dashboard action");
        }
    }

    #[test]
    fn no_match_returns_cancel() {
        let mut p = CommandPalette::new(cmds(), vec![]);
        for c in "zzz".chars() {
            p.push_char(c);
        }
        assert!(p.matched.is_empty());
        assert_eq!(p.execute(), PaletteAction::Cancel);
    }
}
