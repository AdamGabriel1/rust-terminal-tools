//! Largura de grafemas em células de terminal.

use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

pub const TAB_WIDTH: usize = 4;

/// Forma segura de exibir um grafema: controles viram símbolos visíveis, para que o
/// conteúdo de uma nota nunca chegue ao terminal como sequência de escape.
/// TAB não é tratado aqui, porque sua largura depende da coluna.
pub fn display_grapheme(g: &str) -> Cow<'_, str> {
    fn unsafe_char(c: char) -> bool {
        c.is_control()
            || matches!(c, '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    }
    if !g.contains(unsafe_char) {
        // Marca combinante sem base (largura 0) ganha um círculo para ocupar uma célula.
        return if g.width() == 0 {
            Cow::Owned(format!("\u{25CC}{g}"))
        } else {
            Cow::Borrowed(g)
        };
    }
    Cow::Owned(
        g.chars()
            .map(|c| match c {
                '\0'..='\x1F' => char::from_u32(0x2400 + c as u32).unwrap_or('\u{FFFD}'),
                '\x7F' => '\u{2421}',
                c if unsafe_char(c) => '\u{FFFD}',
                c => c,
            })
            .collect(),
    )
}

/// Células ocupadas por `g` quando desenhado na coluna `col`. Nunca é zero.
pub fn cell_width(g: &str, col: usize) -> usize {
    if g == "\t" {
        return TAB_WIDTH - col % TAB_WIDTH;
    }
    display_grapheme(g).width().max(1)
}
