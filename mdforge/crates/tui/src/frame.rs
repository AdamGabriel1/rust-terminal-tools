//! Tela em memória. Desenhar aqui não depende de terminal; `paint` emite só o que mudou.

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::{Attribute, Color, Print, SetAttribute, SetForegroundColor};
use crossterm::terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate};
use std::io::{self, Write};
use textbuf::{cell_width, display_grapheme};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Text,
    Dim,
    Heading,
    Link,
    Tag,
    Code,
    Bar,
    Selected,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Cell {
    /// Um grafema; vazio é um espaço.
    text: String,
    style: Style,
    /// Segunda metade de um caractere largo desenhado na célula anterior.
    tail: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    width: usize,
    height: usize,
    cells: Vec<Cell>,
    pub cursor: Option<(usize, usize)>,
}

/// Área retangular da tela.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Frame {
    pub fn new(width: u16, height: u16) -> Self {
        let (width, height) = (usize::from(width), usize::from(height));
        Self {
            width,
            height,
            cells: vec![Cell::default(); width * height],
            cursor: None,
        }
    }

    pub(crate) fn fill(&mut self, area: Rect, style: Style) {
        for y in area.y..(area.y + area.h).min(self.height) {
            for x in area.x..(area.x + area.w).min(self.width) {
                self.cells[y * self.width + x] = Cell {
                    style,
                    ..Cell::default()
                };
            }
        }
    }

    /// Escreve na linha `row` da área, a partir da coluna `skip` do texto. `style` recebe o
    /// offset de cada grafema. Devolve quantas células da área foram usadas.
    pub(crate) fn text(
        &mut self,
        area: Rect,
        row: usize,
        skip: usize,
        text: &str,
        style: impl Fn(usize) -> Style,
    ) -> usize {
        let y = area.y + row;
        if row >= area.h || y >= self.height {
            return 0;
        }
        let right = skip + area.w.min(self.width.saturating_sub(area.x));
        let mut col = 0;
        for (offset, g) in text.grapheme_indices(true) {
            let w = cell_width(g, col);
            let end = col + w;
            if col >= right {
                break;
            }
            let fits = col >= skip && end <= right && g != "\t";
            for c in col.max(skip)..end.min(right) {
                let first = fits && c == col;
                self.cells[y * self.width + area.x + c - skip] = Cell {
                    // Um caractere largo cortado pela borda vira espaço.
                    text: if first {
                        display_grapheme(g).into_owned()
                    } else {
                        String::new()
                    },
                    style: style(offset),
                    tail: fits && !first,
                };
            }
            col = end;
        }
        col.min(right).saturating_sub(skip)
    }

    /// Conteúdo da tela em texto, uma linha por linha de tela, sem espaços à direita.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for y in 0..self.height {
            let mut line = String::new();
            for cell in &self.cells[y * self.width..(y + 1) * self.width] {
                match (cell.tail, cell.text.as_str()) {
                    (true, _) => {}
                    (_, "") => line.push(' '),
                    (_, text) => line.push_str(text),
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    pub fn style_at(&self, x: usize, y: usize) -> Option<Style> {
        let inside = x < self.width && y < self.height;
        inside.then(|| self.cells[y * self.width + x].style)
    }
}

fn set_style(out: &mut impl Write, style: Style) -> io::Result<()> {
    queue!(out, SetAttribute(Attribute::Reset))?;
    // Só as cores básicas do terminal, para respeitar o tema claro ou escuro do usuário.
    match style {
        Style::Text => Ok(()),
        Style::Dim => queue!(out, SetForegroundColor(Color::DarkGrey)),
        Style::Heading => queue!(out, SetAttribute(Attribute::Bold)),
        Style::Link => queue!(
            out,
            SetForegroundColor(Color::DarkCyan),
            SetAttribute(Attribute::Underlined)
        ),
        Style::Tag => queue!(out, SetForegroundColor(Color::DarkMagenta)),
        Style::Code => queue!(out, SetForegroundColor(Color::DarkGreen)),
        Style::Bar | Style::Selected => queue!(out, SetAttribute(Attribute::Reverse)),
        Style::Error => queue!(
            out,
            SetForegroundColor(Color::DarkRed),
            SetAttribute(Attribute::Bold)
        ),
    }
}

/// Leva o terminal de `old` para `new`. Sem `old`, ou com outro tamanho, redesenha tudo.
pub fn paint(out: &mut impl Write, old: Option<&Frame>, new: &Frame) -> io::Result<()> {
    let old = old.filter(|o| (o.width, o.height) == (new.width, new.height));
    queue!(out, BeginSynchronizedUpdate, Hide)?;
    if old.is_none() {
        queue!(out, SetAttribute(Attribute::Reset), Clear(ClearType::All))?;
    }
    let blank = Cell::default();
    let mut style = None;
    let mut at = None; // onde o cursor do terminal está, se for certo
    for (i, cell) in new.cells.iter().enumerate() {
        let before = old.map_or(&blank, |o| &o.cells[i]);
        if cell == before || cell.tail {
            continue;
        }
        if at != Some(i) {
            queue!(out, MoveTo((i % new.width) as u16, (i / new.width) as u16))?;
        }
        if style != Some(cell.style) {
            set_style(out, cell.style)?;
            style = Some(cell.style);
        }
        let text = if cell.text.is_empty() {
            " "
        } else {
            &cell.text
        };
        queue!(out, Print(text))?;
        // Terminais divergem na largura de emojis; depois de um não ASCII, reposiciona.
        // No fim da linha a posição também depende do terminal.
        at = (text.is_ascii() && (i + 1) % new.width != 0).then_some(i + 1);
    }
    queue!(out, SetAttribute(Attribute::Reset))?;
    if let Some((x, y)) = new.cursor {
        queue!(out, MoveTo(x as u16, y as u16), Show)?;
    }
    queue!(out, EndSynchronizedUpdate)
}
