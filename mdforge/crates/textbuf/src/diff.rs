//! Faixa alterada entre dois textos: prefixo e sufixo comuns.

use crate::Rope;

/// `start..old_end` no texto antigo virou `start..new_end` no novo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

/// Bytes iguais no começo das duas sequências de pedaços (no fim, se `reverse`).
fn common<'a>(
    mut a: impl Iterator<Item = &'a str>,
    mut b: impl Iterator<Item = &'a str>,
    reverse: bool,
) -> usize {
    let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
    let mut total = 0;
    loop {
        if x.is_empty() {
            match a.next() {
                Some(c) => x = c.as_bytes(),
                None => return total,
            }
        }
        if y.is_empty() {
            match b.next() {
                Some(c) => y = c.as_bytes(),
                None => return total,
            }
        }
        let n = x.len().min(y.len());
        let same = if reverse {
            let pairs = x.iter().rev().zip(y.iter().rev());
            pairs.take_while(|(p, q)| p == q).count()
        } else {
            x.iter().zip(y).take_while(|(p, q)| p == q).count()
        };
        total += same;
        if same < n {
            return total;
        }
        if reverse {
            (x, y) = (&x[..x.len() - n], &y[..y.len() - n]);
        } else {
            (x, y) = (&x[n..], &y[n..]);
        }
    }
}

/// Menor faixa contígua (em limites de caractere) que leva `old` a `new`.
pub fn diff(old: &Rope, new: &Rope) -> Option<Change> {
    let (old_len, new_len) = (old.len_bytes(), new.len_bytes());
    let mut start = common(old.chunks(), new.chunks(), false);
    if start == old_len && start == new_len {
        return None;
    }
    // Só um dos dois pode estar no meio de um caractere: os bytes comuns acabam em um
    // prefixo de codepoint que o outro texto completa de outra forma.
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut tail = common(old.chunks_before(old_len), new.chunks_before(new_len), true)
        .min(old_len.min(new_len) - start);
    while !old.is_char_boundary(old_len - tail) || !new.is_char_boundary(new_len - tail) {
        tail -= 1;
    }
    Some(Change {
        start,
        old_end: old_len - tail,
        new_end: new_len - tail,
    })
}
