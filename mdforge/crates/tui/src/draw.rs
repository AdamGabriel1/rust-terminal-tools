//! Desenho da interface em um `Frame`.

use crate::app::{App, Mode, PickerKind};
use crate::frame::{Frame, Rect, Style};
use mdgraph::parse;
use std::ops::Range;
use textbuf::cell_width;
use unicode_segmentation::UnicodeSegmentation;

const HELP: &str = "\
MDFORGE: TECLAS (qualquer tecla fecha)

h j k l, setas      mover            i a o            inserir
w b                 por palavra      x dd             apagar
0 $ gg G            pontas           u Ctrl-r         desfazer, refazer
Ctrl-d Ctrl-u       meia página      Ctrl-s           salvar

Enter               seguir [[link]]  Ctrl-o           voltar
B                   backlinks        Ctrl-p           escolher nota
/                   buscar conteúdo  F5               reindexar

:w  :w nome  :w!    salvar, com nome ou cópia, sobrescrever
:e nota  :e!        abrir ou criar, recarregar do disco
:q  :q!  :wq        sair, sair sem salvar, salvar e sair
:42                 ir para a linha 42";

fn text_width(text: &str) -> usize {
    text.graphemes(true)
        .fold(0, |col, g| col + cell_width(g, col))
}

struct Layout {
    text: Rect,
    panel: Option<Rect>,
    status: Option<Rect>,
    /// Linha de mensagem e de comando.
    line: Option<Rect>,
}

fn layout(app: &App, w: usize, h: usize) -> Layout {
    let row = |y| Rect { x: 0, y, w, h: 1 };
    let (body, status, line) = match h {
        // Uma linha só: o comando em digitação tem prioridade sobre o texto.
        1 if app.mode == Mode::Command => (0, None, Some(row(0))),
        0 | 1 => (h, None, None),
        2 => (1, None, Some(row(1))),
        _ => (h - 2, Some(row(h - 2)), Some(row(h - 1))),
    };
    let mut text = Rect {
        x: 0,
        y: 0,
        w,
        h: body,
    };
    let panel = if !app.panel {
        None
    } else if w >= 80 {
        let pw = (w / 3).min(60);
        text.w = w - pw - 1; // uma coluna de respiro entre os dois
        Some(Rect {
            x: w - pw,
            w: pw,
            ..text
        })
    } else if body >= 12 {
        let ph = body / 3;
        text.h = body - ph;
        Some(Rect {
            y: text.h,
            h: ph,
            ..text
        })
    } else if app.mode == Mode::Backlinks {
        Some(text)
    } else {
        None
    };
    Layout {
        text,
        panel,
        status,
        line,
    }
}

pub(crate) fn render(app: &mut App, width: u16, height: u16) -> Frame {
    let mut frame = Frame::new(width, height);
    let layout = layout(app, usize::from(width), usize::from(height));
    if app.help {
        for (row, line) in HELP.lines().enumerate() {
            let style = if row == 0 {
                Style::Heading
            } else {
                Style::Text
            };
            frame.text(layout.text, row, 0, line, |_| style);
        }
    } else if app.mode == Mode::Search {
        draw_picker(app, &mut frame, layout.text);
    } else {
        draw_text(app, &mut frame, layout.text);
        if let Some(area) = layout.panel {
            draw_backlinks(app, &mut frame, area);
        }
    }
    if let Some(area) = layout.status {
        draw_status(app, &mut frame, area);
    }
    if let Some(area) = layout.line {
        draw_line(app, &mut frame, area, layout.status.is_none());
    }
    frame
}

fn draw_text(app: &mut App, frame: &mut Frame, area: Rect) {
    if area.w == 0 || area.h == 0 {
        return;
    }
    let rope = app.doc.rope().clone();
    let lines = rope.len_lines();
    let digits = lines.to_string().len().max(3);
    let gutter = if area.w >= 40 { digits + 1 } else { 0 };
    let body = Rect {
        x: area.x + gutter,
        w: area.w - gutter,
        ..area
    };

    // Rola o mínimo para o cursor ficar visível.
    let point = app.doc.point();
    let line_start = rope.line_to_byte(point.line).unwrap_or(0);
    let before = rope.slice(line_start..app.doc.cursor.byte);
    let col = text_width(&before.unwrap_or_default());
    app.page = area.h;
    app.top = app
        .top
        .clamp((point.line + 1).saturating_sub(area.h), point.line);
    app.left = app.left.clamp((col + 1).saturating_sub(body.w), col);

    let parsed = app.doc.path.as_ref().and_then(|path| {
        let index = app.ws.index.read();
        index.graph.get(path).cloned()
    });
    for row in 0..area.h {
        let number = app.top + row;
        if number >= lines {
            frame.text(area, row, 0, "~", |_| Style::Dim);
            continue;
        }
        if gutter > 0 {
            let label = format!("{:>digits$}", number + 1);
            frame.text(area, row, 0, &label, |_| Style::Dim);
        }
        let line = rope.line(number).unwrap_or_default();
        let in_fence = parsed.as_ref().is_some_and(|d| d.is_code(number));
        let spans = highlight(&line, in_fence);
        frame.text(body, row, app.left, &line, |byte| {
            let span = spans.iter().find(|(range, _)| range.contains(&byte));
            span.map_or(Style::Text, |(_, style)| *style)
        });
    }
    if app.mode != Mode::Backlinks && app.mode != Mode::Command {
        frame.cursor = Some((body.x + col - app.left, body.y + point.line - app.top));
    }
}

/// Trechos com estilo próprio; os primeiros têm prioridade.
fn highlight(line: &str, in_fence: bool) -> Vec<(Range<usize>, Style)> {
    let whole = 0..line.len();
    let doc = parse([line]);
    if in_fence || !doc.code.is_empty() {
        return vec![(whole, Style::Code)];
    }
    let links = doc.links.iter().map(|l| (l.start..l.end, Style::Link));
    let tags = doc.tags.iter().map(|t| (t.start..t.end, Style::Tag));
    let mut spans: Vec<_> = links.chain(tags).collect();
    if !doc.headings.is_empty() {
        spans.push((whole, Style::Heading));
    }
    spans
}

/// Primeiro item visível para que `selected` apareça em uma lista de `height` itens.
fn list_top(selected: usize, height: usize) -> usize {
    (selected + 1).saturating_sub(height.max(1))
}

fn draw_picker(app: &App, frame: &mut Frame, area: Rect) {
    let picker = &app.picker;
    let label = match picker.kind {
        PickerKind::Notes => "Notas> ",
        PickerKind::Content => "Conteúdo> ",
    };
    draw_input(frame, area, label, &picker.input);
    let list = Rect {
        y: area.y + 1,
        h: area.h.saturating_sub(1),
        ..area
    };
    if picker.items.is_empty() {
        let text = if picker.searching.is_some() {
            "buscando…"
        } else if picker.kind == PickerKind::Content && picker.input.trim().is_empty() {
            "digite um ou mais termos"
        } else if app.progress.is_some() {
            "indexando…"
        } else {
            "nenhuma nota encontrada; Esc e :e nome cria uma"
        };
        frame.text(list, 0, 0, text, |_| Style::Dim);
        return;
    }
    let top = list_top(picker.selected, list.h);
    for (row, item) in picker.items.iter().skip(top).take(list.h).enumerate() {
        let selected = top + row == picker.selected;
        let pick = |style| if selected { Style::Selected } else { style };
        if selected {
            frame.fill(
                Rect {
                    y: list.y + row,
                    h: 1,
                    ..list
                },
                Style::Selected,
            );
        }
        let used = frame.text(list, row, 0, &item.path, |_| pick(Style::Text));
        let rest = Rect {
            x: list.x + used + 2,
            w: list.w.saturating_sub(used + 2),
            ..list
        };
        frame.text(rest, row, 0, &item.detail, |_| pick(Style::Dim));
    }
}

fn draw_backlinks(app: &App, frame: &mut Frame, area: Rect) {
    frame.fill(area, Style::Text);
    let title = format!("BACKLINKS ({})", app.backlinks.len());
    frame.text(area, 0, 0, &title, |_| Style::Heading);
    let list = Rect {
        y: area.y + 1,
        h: area.h.saturating_sub(1),
        ..area
    };
    if app.backlinks.is_empty() {
        frame.text(list, 0, 0, "nenhuma nota aponta para esta", |_| Style::Dim);
        return;
    }
    // Cada item ocupa duas linhas: origem e contexto.
    let visible = (list.h / 2).max(1);
    let top = list_top(app.backlink, visible);
    for (i, b) in app.backlinks.iter().skip(top).take(visible).enumerate() {
        let focused = app.mode == Mode::Backlinks && top + i == app.backlink;
        if focused {
            let row = Rect {
                y: list.y + i * 2,
                h: 1,
                ..list
            };
            frame.fill(row, Style::Selected);
        }
        let style = if focused {
            Style::Selected
        } else {
            Style::Link
        };
        let source = format!("{}:{}", b.source, b.link.line + 1);
        frame.text(list, i * 2, 0, &source, |_| style);
        frame.text(list, i * 2 + 1, 0, &format!("  {}", b.link.context), |_| {
            Style::Dim
        });
    }
}

fn mode_and_name(app: &App) -> String {
    let mode = match app.mode {
        Mode::Normal => "NORMAL",
        Mode::Insert => "INSERT",
        Mode::Command => "COMMAND",
        Mode::Search => "SEARCH",
        Mode::Backlinks => "BACKLINKS",
    };
    let name = app.doc.path.as_deref().unwrap_or("[sem nome]");
    let mark = if app.doc.buffer.is_modified() {
        " [+]"
    } else {
        ""
    };
    format!(" {mode}  {name}{mark}")
}

fn draw_status(app: &App, frame: &mut Frame, area: Rect) {
    frame.fill(area, Style::Bar);
    let left = frame.text(area, 0, 0, &mode_and_name(app), |_| Style::Bar);
    let point = app.doc.point();
    let mut right = format!("{}:{} ", point.line + 1, point.col + 1);
    if app.doc.format.crlf {
        right.insert_str(0, "CRLF  ");
    }
    right.insert_str(0, &format!("{} backlinks  ", app.backlinks.len()));
    if let Some((done, total)) = app.progress {
        right.insert_str(0, &format!("indexando {done}/{total}  "));
    }
    let width = text_width(&right);
    // Sem espaço para os dois, o modo e o nome ficam.
    if left + 2 + width <= area.w {
        let at = Rect {
            x: area.x + area.w - width,
            w: width,
            ..area
        };
        frame.text(at, 0, 0, &right, |_| Style::Bar);
    }
}

fn draw_line(app: &App, frame: &mut Frame, area: Rect, no_status: bool) {
    if app.mode == Mode::Command {
        draw_input(frame, area, ":", &app.command);
    } else if no_status && !app.message.error {
        frame.text(area, 0, 0, &mode_and_name(app), |_| Style::Text);
    } else {
        let style = if app.message.error {
            Style::Error
        } else {
            Style::Text
        };
        frame.text(area, 0, 0, &app.message.text, |_| style);
    }
}

/// Campo de entrada com o cursor no fim, rolando se o texto não couber.
fn draw_input(frame: &mut Frame, area: Rect, label: &str, input: &str) {
    if area.w == 0 || area.h == 0 {
        return;
    }
    let text = format!("{label}{input}");
    let width = text_width(&text);
    let skip = (width + 1).saturating_sub(area.w);
    frame.text(area, 0, skip, &text, |_| Style::Text);
    frame.cursor = Some((area.x + width - skip, area.y));
}
