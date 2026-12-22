//! Movimentos de cursor sobre a rope. Toda posição devolvida é limite de grafema.

use crate::{cell_width, Rope};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub byte: usize,
    /// Coluna visual desejada ao subir e descer; `None` até o primeiro movimento vertical.
    goal: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up(usize),
    Down(usize),
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    BufferStart,
    BufferEnd,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

impl Cursor {
    pub fn at(byte: usize) -> Self {
        Self { byte, goal: None }
    }

    pub fn moved(self, rope: &Rope, motion: Motion) -> Self {
        let line = rope.byte_to_line(self.byte).unwrap_or(0);
        let range = rope.line_range(line).unwrap_or(0..0);
        Self::at(match motion {
            Motion::Up(n) => return self.vertical(rope, line, line.saturating_sub(n)),
            Motion::Down(n) => {
                return self.vertical(rope, line, (line + n).min(rope.len_lines() - 1))
            }
            Motion::Left => rope.prev_grapheme(self.byte),
            Motion::Right => rope.next_grapheme(self.byte),
            Motion::LineStart => range.start,
            Motion::LineEnd => range.end,
            Motion::BufferStart => 0,
            Motion::BufferEnd => rope.len_bytes(),
            Motion::WordRight => {
                let mut chars = rope.chars_from(self.byte).peekable();
                let mut to = self.byte;
                if let Some(first) = chars.peek().map(|&c| class(c)) {
                    while let Some(c) = chars.next_if(|&c| class(c) == first) {
                        to += c.len_utf8();
                    }
                    while let Some(c) = chars.next_if(|&c| class(c) == Class::Space) {
                        to += c.len_utf8();
                    }
                }
                rope.grapheme_floor(to).max(rope.next_grapheme(self.byte))
            }
            Motion::WordLeft => {
                let mut chars = rope.chars_before(self.byte).peekable();
                let mut to = self.byte;
                while let Some(c) = chars.next_if(|&c| class(c) == Class::Space) {
                    to -= c.len_utf8();
                }
                if let Some(first) = chars.peek().map(|&c| class(c)) {
                    while let Some(c) = chars.next_if(|&c| class(c) == first) {
                        to -= c.len_utf8();
                    }
                }
                rope.grapheme_floor(to)
            }
        })
    }

    fn vertical(self, rope: &Rope, from: usize, to: usize) -> Self {
        let goal = self.goal.unwrap_or_else(|| {
            let start = rope.line_to_byte(from).unwrap_or(0);
            let before = rope.slice(start..self.byte).unwrap_or_default();
            before
                .graphemes(true)
                .fold(0, |col, g| col + cell_width(g, col))
        });
        let mut byte = rope.line_to_byte(to).unwrap_or(0);
        let mut col = 0;
        for g in rope.line(to).unwrap_or_default().graphemes(true) {
            col += cell_width(g, col);
            if col > goal {
                break;
            }
            byte += g.len();
        }
        Self {
            byte,
            goal: Some(goal),
        }
    }
}

impl Rope {
    pub fn next_grapheme(&self, byte: usize) -> usize {
        self.grapheme(byte, true)
    }

    pub fn prev_grapheme(&self, byte: usize) -> usize {
        self.grapheme(byte, false)
    }

    /// `byte`, ou o início do grafema que o contém.
    pub fn grapheme_floor(&self, byte: usize) -> usize {
        if byte == 0 || byte >= self.len_bytes() {
            return byte.min(self.len_bytes());
        }
        let prev = self.prev_grapheme(byte);
        if self.next_grapheme(prev) == byte {
            byte
        } else {
            prev
        }
    }

    fn grapheme(&self, byte: usize, forward: bool) -> usize {
        let len = self.len_bytes();
        let mut cursor = GraphemeCursor::new(byte.min(len), len, true);
        // Para trás, o pedaço de interesse é o que termina em `byte`.
        let (mut chunk, mut start) = self.chunk_at(if forward {
            byte
        } else {
            byte.saturating_sub(1)
        });
        loop {
            let step = if forward {
                cursor.next_boundary(chunk, start)
            } else {
                cursor.prev_boundary(chunk, start)
            };
            match step {
                Ok(Some(at)) => return at,
                Ok(None) => return if forward { len } else { 0 },
                Err(GraphemeIncomplete::NextChunk) => {
                    (chunk, start) = self.chunk_at(start + chunk.len());
                }
                Err(GraphemeIncomplete::PrevChunk) => {
                    (chunk, start) = self.chunk_at(start - 1);
                }
                Err(GraphemeIncomplete::PreContext(end)) => {
                    let (context, at) = self.chunk_at(end - 1);
                    cursor.provide_context(&context[..end - at], at);
                }
                // Só ocorre se o pedaço não contém o cursor, o que os ramos acima impedem.
                Err(GraphemeIncomplete::InvalidOffset) => return byte,
            }
        }
    }
}
