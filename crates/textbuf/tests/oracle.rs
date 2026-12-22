//! Testes de propriedade: a rope e o histórico contra um `String` ingênuo.

use textbuf::{diff, Buffer, Point, Rope, TextError};

/// xorshift64*: gerador determinístico, sem dependência externa.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }
}

const PIECES: &[&str] = &[
    "a",
    "\n",
    "ç",
    "ã",
    "日",
    "😀",
    "👨‍👩‍👧",
    "e\u{301}",
    " ",
    "\r\n",
    "[[nota]]",
    "\t",
    "\0",
    "\n\n",
    "palavra ",
    "🇧🇷",
];

fn random_text(rng: &mut Rng) -> String {
    // De vez em quando um bloco grande, para forçar divisão e fusão de folhas.
    let pieces = match rng.below(20) {
        0 => 1500,
        1..=3 => 150,
        _ => 1 + rng.below(4),
    };
    (0..pieces)
        .map(|_| PIECES[rng.below(PIECES.len())])
        .collect()
}

fn boundary(rng: &mut Rng, s: &str) -> usize {
    let mut at = rng.below(s.len() + 1);
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn assert_same(rope: &Rope, model: &str, context: &str) {
    rope.check_invariants()
        .unwrap_or_else(|e| panic!("{context}: {e}"));
    assert!(rope.to_string() == model, "{context}: texto divergiu");
    assert_eq!(rope.len_bytes(), model.len(), "{context}");
    assert_eq!(rope.len_chars(), model.chars().count(), "{context}");
    assert_eq!(rope.len_utf16(), model.encode_utf16().count(), "{context}");
    assert_eq!(rope.len_lines(), model.split('\n').count(), "{context}");
}

/// Confere todas as conversões em uma posição, contra definições ingênuas.
fn assert_position(rope: &Rope, model: &str, at: usize) {
    let head = &model[..at];
    let chars = head.chars().count();
    let utf16 = head.encode_utf16().count();
    let line = head.matches('\n').count();
    let line_start = head.rfind('\n').map_or(0, |i| i + 1);
    let point = Point {
        line,
        col: head[line_start..].chars().count(),
    };
    assert_eq!(rope.byte_to_char(at), Ok(chars));
    assert_eq!(rope.char_to_byte(chars), Ok(at));
    assert_eq!(rope.byte_to_utf16(at), Ok(utf16));
    assert_eq!(rope.utf16_to_byte(utf16), Ok(at));
    assert_eq!(rope.byte_to_line(at), Ok(line));
    assert_eq!(rope.line_to_byte(line), Ok(line_start));
    assert_eq!(rope.byte_to_point(at), Ok(point));
    assert_eq!(rope.point_to_byte(point), Ok(at));
    assert_eq!(
        rope.line(line).as_deref(),
        Ok(model.split('\n').nth(line).unwrap())
    );
}

#[test]
fn random_insert_delete_matches_string() {
    for seed in 1..=4 {
        let mut rng = Rng(seed);
        let (mut rope, mut model) = (Rope::default(), String::new());
        for step in 0..2500 {
            if model.is_empty() || rng.below(100) < 55 {
                let at = boundary(&mut rng, &model);
                let text = random_text(&mut rng);
                rope.insert(at, &text).unwrap();
                model.insert_str(at, &text);
            } else {
                let (a, b) = (boundary(&mut rng, &model), boundary(&mut rng, &model));
                let start = a.min(b);
                // Na maioria das vezes apaga pouco, para o texto crescer.
                let mut end = a.max(b);
                if rng.below(8) != 0 {
                    end = end.min(start + rng.below(40));
                    while !model.is_char_boundary(end) {
                        end += 1;
                    }
                }
                rope.delete(start..end).unwrap();
                model.replace_range(start..end, "");
            }
            assert_same(&rope, &model, &format!("semente {seed}, passo {step}"));
            let at = boundary(&mut rng, &model);
            assert_position(&rope, &model, at);
            if step % 100 == 0 {
                assert!(rope.lines().eq(model.split('\n').map(str::to_owned)));
            }
        }
    }
}

#[test]
fn random_history_matches_naive_snapshots() {
    for seed in 100..=103 {
        let mut rng = Rng(seed);
        // Janela 0 e relógio sempre avançando: cada edição é um grupo, então o oráculo é
        // uma pilha de cópias inteiras do texto.
        let mut buffer = Buffer::new(Rope::default(), 0);
        let mut undo: Vec<String> = Vec::new();
        let mut redo: Vec<String> = Vec::new();
        let mut model = String::new();
        for step in 0..2500u64 {
            match rng.below(10) {
                0..=5 => {
                    let a = boundary(&mut rng, &model);
                    let mut b = (a + rng.below(30)).min(model.len());
                    while !model.is_char_boundary(b) {
                        b += 1;
                    }
                    let text = if rng.below(3) == 0 {
                        String::new()
                    } else {
                        random_text(&mut rng)
                    };
                    let changed = a != b || !text.is_empty();
                    let before = model.clone();
                    buffer.edit(a..b, &text, a, step + 1).unwrap();
                    model.replace_range(a..b, &text);
                    if changed {
                        undo.push(before);
                        redo.clear();
                    }
                }
                6..=7 => {
                    let expected = undo.pop();
                    assert_eq!(buffer.undo().unwrap().is_some(), expected.is_some());
                    if let Some(text) = expected {
                        redo.push(std::mem::replace(&mut model, text));
                    }
                }
                _ => {
                    let expected = redo.pop();
                    assert_eq!(buffer.redo().unwrap().is_some(), expected.is_some());
                    if let Some(text) = expected {
                        undo.push(std::mem::replace(&mut model, text));
                    }
                }
            }
            assert_same(
                buffer.rope(),
                &model,
                &format!("semente {seed}, passo {step}"),
            );
        }
        while buffer.undo().unwrap().is_some() {}
        assert!(buffer.rope().is_empty());
        assert!(!buffer.is_modified());
    }
}

#[test]
fn grouped_history_always_returns_to_both_ends() {
    // Com janela larga os grupos dependem da fusão; o que tem de valer sempre é que
    // desfazer tudo e refazer tudo leva aos textos das pontas.
    for seed in 200..=215 {
        let mut rng = Rng(seed);
        let initial: String = (0..50).map(|_| random_text(&mut rng)).collect();
        let mut buffer = Buffer::new(Rope::from(initial.as_str()), 1000);
        let mut model = initial.clone();
        let mut cursor = 0;
        for step in 0..1500u64 {
            if rng.below(12) == 0 {
                cursor = boundary(&mut rng, &model);
            }
            let (range, text) = match rng.below(3) {
                0 => (cursor..cursor, "é"),
                1 => (buffer.rope().prev_grapheme(cursor)..cursor, ""),
                _ => (cursor..buffer.rope().next_grapheme(cursor), ""),
            };
            buffer
                .edit(range.clone(), text, cursor, step * 300)
                .unwrap();
            model.replace_range(range.clone(), text);
            cursor = range.start + text.len();
            assert!(buffer.rope().to_string() == model);
        }
        while buffer.undo().unwrap().is_some() {
            buffer.rope().check_invariants().unwrap();
        }
        assert!(buffer.rope().to_string() == initial, "semente {seed}");
        while buffer.redo().unwrap().is_some() {}
        assert!(buffer.rope().to_string() == model, "semente {seed}");
    }
}

#[test]
fn random_diff_rebuilds_the_new_text() {
    let mut rng = Rng(42);
    for _ in 0..2000 {
        let old: String = (0..3).map(|_| random_text(&mut rng)).collect();
        let mut new = old.clone();
        let a = boundary(&mut rng, &new);
        let mut b = (a + rng.below(20)).min(new.len());
        while !new.is_char_boundary(b) {
            b += 1;
        }
        new.replace_range(a..b, &random_text(&mut rng));
        match diff(&old.as_str().into(), &new.as_str().into()) {
            None => assert_eq!(old, new),
            Some(c) => {
                let mut rebuilt = old.clone();
                rebuilt.replace_range(c.start..c.old_end, &new[c.start..c.new_end]);
                assert_eq!(rebuilt, new);
            }
        }
    }
}

#[test]
fn every_offset_is_accepted_or_refused_like_str() {
    let text = "a\né日😀\r\n👨‍👩‍👧 e\u{301}".repeat(120);
    let rope = Rope::from(text.as_str());
    for at in 0..=text.len() {
        if text.is_char_boundary(at) {
            assert_position(&rope, &text, at);
        } else {
            let refused = Err(TextError::NotCharBoundary { index: at });
            assert_eq!(rope.byte_to_char(at), refused);
            let mut copy = rope.clone();
            assert!(copy.insert(at, "x").is_err());
            assert!(copy.delete(at..text.len()).is_err());
            assert!(copy.to_string() == text, "erro não pode alterar o texto");
        }
    }
}
