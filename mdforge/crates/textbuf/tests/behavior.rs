use textbuf::{
    cell_width, diff, display_grapheme, Buffer, Change, Cursor, Motion, Point, Rope, TextError,
};

const FAMILY: &str = "👨‍👩‍👧";

#[test]
fn positions_out_of_range_are_errors() {
    let mut rope = Rope::from("aé\n😀");
    assert_eq!(
        rope.insert(99, "x"),
        Err(TextError::OutOfBounds { index: 99, len: 8 })
    );
    assert_eq!(
        rope.insert(2, "x"),
        Err(TextError::NotCharBoundary { index: 2 })
    );
    #[allow(clippy::reversed_empty_ranges)]
    let reversed = 3..1;
    assert!(rope.delete(reversed).is_err());
    assert!(rope.line_to_byte(2).is_err());
    assert!(rope.char_to_byte(5).is_err());
    // 😀 ocupa as unidades UTF-16 3 e 4; a 4 cai no meio do par substituto.
    assert_eq!(
        rope.utf16_to_byte(4),
        Err(TextError::NotCharBoundary { index: 4 })
    );
    assert!(rope.point_to_byte(Point { line: 0, col: 3 }).is_err());
    assert_eq!(rope.to_string(), "aé\n😀");
}

#[test]
fn snapshot_is_not_affected_by_later_edits() {
    let mut rope = Rope::from("original".repeat(1000).as_str());
    let snapshot = rope.clone();
    rope.insert(5, "X").unwrap();
    rope.delete(100..5000).unwrap();
    assert_eq!(snapshot.to_string(), "original".repeat(1000));
}

#[test]
fn cursor_treats_grapheme_clusters_as_one_step() {
    let text = format!("a{FAMILY}e\u{301}🇧🇷b");
    let rope = Rope::from(text.as_str());
    let mut stops = vec![0];
    while *stops.last().unwrap() < rope.len_bytes() {
        stops.push(rope.next_grapheme(*stops.last().unwrap()));
    }
    let expected = [
        0,
        1,
        1 + FAMILY.len(),
        4 + FAMILY.len(),
        12 + FAMILY.len(),
        13 + FAMILY.len(),
    ];
    assert_eq!(stops, expected);
    let mut back = vec![rope.len_bytes()];
    while *back.last().unwrap() > 0 {
        back.push(rope.prev_grapheme(*back.last().unwrap()));
    }
    back.reverse();
    assert_eq!(back, expected);
    assert_eq!(rope.grapheme_floor(1 + "👨".len()), 1);
}

#[test]
fn graphemes_are_whole_across_leaf_borders() {
    // Desloca a sequência ZWJ por toda a borda da folha de 1024 bytes.
    for pad in 990..1030 {
        let rope = Rope::from(format!("{}{FAMILY}{}", "x".repeat(pad), "y".repeat(2000)).as_str());
        assert_eq!(rope.next_grapheme(pad), pad + FAMILY.len(), "recuo {pad}");
        assert_eq!(rope.prev_grapheme(pad + FAMILY.len()), pad, "recuo {pad}");
    }
    // Bandeiras dependem da paridade dos indicadores anteriores, folhas atrás.
    let flags = Rope::from("🇧🇷".repeat(500).as_str());
    assert_eq!(flags.prev_grapheme(8 * 300), 8 * 299);
    assert_eq!(flags.next_grapheme(8 * 300), 8 * 301);
}

#[test]
fn vertical_motion_keeps_the_visual_column() {
    let rope = Rope::from("abcdef\n日本\n\nabcdef");
    let c = Cursor::at(4).moved(&rope, Motion::Down(1));
    assert_eq!(c.byte, 7 + "日本".len(), "coluna visual 4 é o fim de 日本");
    let c = c.moved(&rope, Motion::Down(1));
    assert_eq!(c.byte, 14);
    let c = c.moved(&rope, Motion::Down(1));
    assert_eq!(c.byte, 19, "a linha vazia não esquece a coluna");
    assert_eq!(c.moved(&rope, Motion::Up(99)).byte, 4);
}

#[test]
fn word_motion() {
    let text = "ação, [[nota]]\n  fim";
    let rope = Rope::from(text);
    let mut c = Cursor::at(0);
    let mut seen = Vec::new();
    while c.byte < rope.len_bytes() {
        c = c.moved(&rope, Motion::WordRight);
        seen.push(&text[c.byte..]);
    }
    assert_eq!(
        seen,
        [
            ", [[nota]]\n  fim",
            "[[nota]]\n  fim",
            "nota]]\n  fim",
            "]]\n  fim",
            "fim",
            ""
        ]
    );
    let c = c
        .moved(&rope, Motion::WordLeft)
        .moved(&rope, Motion::WordLeft);
    assert_eq!(&text[c.byte..], "]]\n  fim");
    assert_eq!(Cursor::at(0).moved(&rope, Motion::WordLeft).byte, 0);
}

#[test]
fn undo_groups_by_time_kind_and_adjacency() {
    let mut b = Buffer::new(Rope::default(), 1000);
    b.edit(0..0, "a", 0, 0).unwrap();
    b.edit(1..1, "b", 1, 900).unwrap();
    b.edit(2..2, "c", 2, 1800).unwrap(); // janela conta da última tecla
    b.edit(3..3, "d", 3, 2801).unwrap(); // passou da janela
    b.edit(3..4, "", 4, 2900).unwrap(); // outro tipo
    assert_eq!(b.undo(), Ok(Some(4)));
    assert_eq!(b.rope().to_string(), "abcd");
    assert_eq!(b.undo(), Ok(Some(3)));
    assert_eq!(b.rope().to_string(), "abc");
    assert_eq!(b.undo(), Ok(Some(0)));
    assert_eq!(b.rope().to_string(), "");
    assert_eq!(b.undo(), Ok(None));
    assert_eq!(b.redo(), Ok(Some(3)));
    assert_eq!(b.rope().to_string(), "abc");
    b.edit(0..0, "z", 0, 3000).unwrap();
    assert_eq!(b.redo(), Ok(None), "editar descarta o refazer");
}

#[test]
fn seal_splits_groups() {
    let mut b = Buffer::new(Rope::default(), 1000);
    b.edit(0..0, "a", 0, 0).unwrap();
    b.seal();
    b.edit(1..1, "b", 1, 1).unwrap();
    b.undo().unwrap();
    assert_eq!(b.rope().to_string(), "a");
}

#[test]
fn modified_flag_follows_the_saved_text() {
    let mut b = Buffer::new(Rope::from("x"), 1000);
    assert!(!b.is_modified());
    b.edit(1..1, "y", 1, 0).unwrap();
    b.mark_saved();
    b.edit(2..2, "z", 2, 1).unwrap();
    assert!(b.is_modified());
    b.undo().unwrap();
    assert!(!b.is_modified(), "voltou ao texto salvo");
    b.undo().unwrap();
    assert!(b.is_modified(), "antes do salvamento é outro texto");
    b.redo().unwrap();
    assert!(!b.is_modified());
}

#[test]
fn replace_with_is_minimal_and_undoable() {
    let mut b = Buffer::new(Rope::from("um\ndois\ntrês\n"), 1000);
    let change = b.replace_with(&"um\nDOIS\ntrês\n".into(), 0, 0).unwrap();
    assert_eq!(
        change,
        Some(Change {
            start: 3,
            old_end: 7,
            new_end: 7
        })
    );
    b.undo().unwrap();
    assert_eq!(b.rope().to_string(), "um\ndois\ntrês\n");
    assert_eq!(b.replace_with(&"um\ndois\ntrês\n".into(), 0, 0), Ok(None));
}

#[test]
fn diff_never_cuts_a_codepoint() {
    // é = C3 A9, è = C3 A8, ũ = C5 A9: prefixo e sufixo comuns no meio do caractere.
    let c = diff(&"é".into(), &"è".into()).unwrap();
    assert_eq!((c.start, c.old_end, c.new_end), (0, 2, 2));
    let c = diff(&"é".into(), &"ũ".into()).unwrap();
    assert_eq!((c.start, c.old_end, c.new_end), (0, 2, 2));
}

#[test]
fn widths_and_safe_display() {
    assert_eq!(cell_width("a", 0), 1);
    assert_eq!(cell_width("日", 0), 2);
    assert_eq!(cell_width(FAMILY, 0), 2);
    assert_eq!(cell_width("\t", 0), 4);
    assert_eq!(cell_width("\t", 3), 1);
    assert_eq!(display_grapheme("\x1b"), "␛");
    assert_eq!(display_grapheme("\u{9b}"), "\u{FFFD}", "CSI de 8 bits");
    assert_eq!(display_grapheme("\u{202E}"), "\u{FFFD}");
}
