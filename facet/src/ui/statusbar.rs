//! Bottom status bar: mode | path [+ if dirty] | filetype | L:C | E:n W:n.

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::dashboard::{Diagnostic, Severity};
use crate::filetype::FileType;

/// Editor mode shown in the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusMode {
    Normal,
    Insert,
    Command,
    Search,
}

impl StatusMode {
    pub fn label(self) -> &'static str {
        match self {
            StatusMode::Normal => "NORMAL",
            StatusMode::Insert => "INSERT",
            StatusMode::Command => "COMMAND",
            StatusMode::Search => "SEARCH",
        }
    }

    pub fn color(self) -> Color {
        match self {
            StatusMode::Normal => Color::Blue,
            StatusMode::Insert => Color::Green,
            StatusMode::Command => Color::Magenta,
            StatusMode::Search => Color::Cyan,
        }
    }
}

/// Inputs to the status bar render.
pub struct StatusBar<'a> {
    pub mode: StatusMode,
    pub path: Option<&'a std::path::Path>,
    pub dirty: bool,
    pub filetype: FileType,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub diagnostics: &'a [Diagnostic],
    pub message: Option<&'a str>,
}

pub fn render(frame: &mut Frame, area: Rect, sb: &StatusBar<'_>) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let (errors, warnings) = count_severities(sb.diagnostics);

    let mode_span = Span::styled(
        format!(" {} ", sb.mode.label()),
        Style::default()
            .fg(Color::Black)
            .bg(sb.mode.color())
            .add_modifier(Modifier::BOLD),
    );
    let sep = Span::raw(" ");

    let path_str = sb
        .path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "[scratch]".to_string());
    let dirty_marker = if sb.dirty { " [+]" } else { "" };
    let path_span = Span::styled(
        format!("{path_str}{dirty_marker}"),
        Style::default().fg(Color::Yellow),
    );

    let ft_span = Span::styled(
        format!(" {} ", sb.filetype.label()),
        Style::default().fg(Color::Black).bg(Color::DarkGray),
    );

    let pos_span = Span::raw(format!(
        " {}:{} ",
        sb.cursor_line + 1,
        sb.cursor_col + 1
    ));

    let (err_color, warn_color) = if errors > 0 {
        (Color::LightRed, Color::Yellow)
    } else if warnings > 0 {
        (Color::Red, Color::Yellow)
    } else {
        (Color::DarkGray, Color::DarkGray)
    };
    let err_span = Span::styled(format!(" E:{errors} "), Style::default().fg(err_color));
    let warn_span = Span::styled(format!(" W:{warnings} "), Style::default().fg(warn_color));

    let mut line_spans = vec![
        mode_span,
        sep.clone(),
        path_span,
        sep.clone(),
        ft_span,
        sep,
        pos_span,
        err_span,
        warn_span,
    ];

    if let Some(msg) = sb.message {
        line_spans.push(Span::raw(" "));
        line_spans.push(Span::styled(
            msg.to_string(),
            Style::default().fg(Color::Cyan),
        ));
    }

    let line = Line::from(line_spans);
    let p = Paragraph::new(line).style(Style::default().bg(Color::Black));
    frame.render_widget(p, area);
}

fn count_severities(d: &[Diagnostic]) -> (usize, usize) {
    let mut e = 0;
    let mut w = 0;
    for diag in d {
        match diag.severity {
            Severity::Error => e += 1,
            Severity::Warning => w += 1,
            Severity::Info => {}
        }
    }
    (e, w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::Diagnostic;

    #[test]
    fn counts_errors_and_warnings() {
        let d = vec![
            Diagnostic::error("e1", None),
            Diagnostic::error("e2", None),
            Diagnostic::warning("w1", None),
            Diagnostic::info("i1", None),
        ];
        let (e, w) = count_severities(&d);
        assert_eq!((e, w), (2, 1));
    }
}
