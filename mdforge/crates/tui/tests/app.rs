//! Comportamento da interface sem terminal: eventos entram, texto da tela sai.

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tui::{paint, App, Frame, Mode, Style};
use vault::{Options, Workspace};

struct Bench {
    dir: PathBuf,
    app: App,
    now: u64,
}

impl Bench {
    fn new(files: &[(&str, &str)], note: Option<&str>) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mdforge-tui-{}-{n}", std::process::id()));
        for (name, text) in files {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let ws = Workspace::open(&dir, Options::default()).unwrap();
        let app = App::new(ws, note).unwrap();
        let mut bench = Self { dir, app, now: 0 };
        bench.until(|b| !b.app.is_indexing());
        bench
    }

    /// Deixa as threads trabalharem até a condição valer.
    fn until(&mut self, mut ready: impl FnMut(&mut Self) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            self.now += 200;
            self.app.tick(self.now);
            if ready(self) {
                return;
            }
            assert!(Instant::now() < limit, "tempo esgotado:\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn until_screen(&mut self, text: &str) {
        self.until(|b| b.screen().contains(text));
    }

    fn screen(&mut self) -> String {
        self.app.render(100, 30).to_text()
    }

    fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.now += 10;
        let key = KeyEvent::new(code, modifiers);
        self.app.handle(Event::Key(key), self.now);
    }

    /// Digita texto; `<esc>`, `<cr>`, `<c-o>` etc. são teclas especiais.
    fn keys(&mut self, keys: &str) {
        let mut rest = keys;
        while let Some(c) = rest.chars().next() {
            if let Some((name, tail)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
                let (code, modifiers) = match name {
                    "esc" => (KeyCode::Esc, KeyModifiers::NONE),
                    "cr" => (KeyCode::Enter, KeyModifiers::NONE),
                    "bs" => (KeyCode::Backspace, KeyModifiers::NONE),
                    "del" => (KeyCode::Delete, KeyModifiers::NONE),
                    "down" => (KeyCode::Down, KeyModifiers::NONE),
                    "left" => (KeyCode::Left, KeyModifiers::NONE),
                    ctrl => {
                        let c = ctrl.strip_prefix("c-").unwrap().chars().next().unwrap();
                        (KeyCode::Char(c), KeyModifiers::CONTROL)
                    }
                };
                self.press(code, modifiers);
                rest = tail;
            } else {
                self.press(KeyCode::Char(c), KeyModifiers::NONE);
                rest = &rest[c.len_utf8()..];
            }
        }
    }

    fn disk(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap()
    }

    fn at(&self) -> (usize, usize) {
        let p = self.app.cursor();
        (p.line, p.col)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn edit_undo_and_save() {
    let mut b = Bench::new(&[("a.md", "um\ndois\n")], Some("a.md"));
    b.keys("Aç<cr>é👨<bs>x<esc>");
    assert_eq!(b.app.text(), "umç\néx\ndois\n");
    assert!(b.screen().contains("a.md [+]"));
    assert_eq!(b.disk("a.md"), "um\ndois\n", "nada é salvo sem pedir");
    b.keys("<c-s>");
    assert_eq!(b.disk("a.md"), "umç\néx\ndois\n");
    assert!(!b.screen().contains("[+]"));
    b.keys("uuuu");
    assert_eq!(b.app.text(), "um\ndois\n");
    b.keys("<c-r><c-r><c-r>");
    assert_eq!(b.app.text(), "umç\néx\ndois\n");
}

#[test]
fn line_commands() {
    let mut b = Bench::new(&[("a.md", "1\n2\n3")], Some("a.md"));
    b.keys("jdd");
    assert_eq!((b.app.text().as_str(), b.at()), ("1\n3", (1, 0)));
    b.keys("dd");
    assert_eq!((b.app.text().as_str(), b.at()), ("1", (0, 0)));
    b.keys("dd");
    assert_eq!(b.app.text(), "");
    b.keys("uuu");
    assert_eq!(b.app.text(), "1\n2\n3");
    b.keys("ggOzero<esc>ofim<esc>");
    assert_eq!(b.app.text(), "zero\nfim\n1\n2\n3");
    b.keys(":3<cr>x");
    assert_eq!(b.app.text(), "zero\nfim\n\n2\n3");
    b.keys("x");
    assert_eq!(b.app.text(), "zero\nfim\n\n2\n3", "x não junta linhas");
    b.keys("i<del>");
    assert_eq!(b.app.text(), "zero\nfim\n2\n3", "Delete junta");
}

#[test]
fn unsaved_changes_are_never_dropped_silently() {
    let mut b = Bench::new(&[("a.md", "a [[b]]"), ("b.md", "b")], Some("a.md"));
    b.keys("ix<esc>");
    for keys in [":q<cr>", ":e b<cr>", "0wll<cr>", "<c-p>b.md<cr>"] {
        b.keys(keys);
        assert!(!b.app.should_quit(), "{keys}");
        assert_eq!(b.app.note(), Some("a.md"), "{keys}");
        assert!(
            b.app.status().contains("não salvas"),
            "{keys}: {}",
            b.app.status()
        );
    }
    b.keys(":e! b<cr>");
    assert_eq!(b.app.note(), Some("b.md"));
    b.keys(":q<cr>");
    assert!(b.app.should_quit());
    assert_eq!(b.disk("a.md"), "a [[b]]");
}

#[test]
fn external_change_is_reported_and_every_way_out_works() {
    let mut b = Bench::new(&[("a.md", "meu\nfim")], Some("a.md"));
    b.keys("A!<esc>");
    fs::write(b.dir.join("a.md"), "deles\nfim").unwrap();
    b.keys(":w<cr>");
    assert!(
        b.app.status().contains("mudou no disco"),
        "{}",
        b.app.status()
    );
    assert_eq!(b.disk("a.md"), "deles\nfim");

    b.keys(":w copia<cr>");
    assert_eq!(b.disk("copia.md"), "meu!\nfim");
    b.keys(":w copia<cr>");
    assert!(b.app.status().contains("já existe"));

    b.keys(":e!<cr>");
    assert_eq!(b.app.text(), "deles\nfim");
    assert!(b.app.unsaved_text().is_none());
    b.keys("u");
    assert_eq!(b.app.text(), "meu!\nfim", "a recarga pode ser desfeita");

    fs::write(b.dir.join("a.md"), "outra vez").unwrap();
    b.keys(":w<cr>");
    assert_eq!(b.disk("a.md"), "outra vez");
    b.keys(":w!<cr>");
    assert_eq!(b.disk("a.md"), "meu!\nfim");
}

#[test]
fn backlinks_panel_jumps_and_returns() {
    let mut b = Bench::new(
        &[
            ("alvo.md", "texto\nlongo"),
            ("x/fonte.md", "# Fonte\n\nver [[alvo|isto]] aqui"),
        ],
        Some("alvo.md"),
    );
    b.keys("jllB");
    let screen = b.screen();
    assert!(screen.contains("BACKLINKS (1)"), "{screen}");
    assert!(screen.contains("x/fonte.md:3") && screen.contains("ver [[alvo|isto]] aqui"));
    b.keys("<cr>");
    assert_eq!((b.app.note(), b.at()), (Some("x/fonte.md"), (2, 4)));
    b.keys("<c-o>");
    assert_eq!((b.app.note(), b.at()), (Some("alvo.md"), (1, 2)));
    b.keys("<c-o>");
    assert!(b.app.status().contains("nenhuma posição"));
}

#[test]
fn backlinks_follow_unsaved_typing() {
    let mut b = Bench::new(&[("a.md", ""), ("b.md", "")], Some("a.md"));
    b.keys("i[[a]] [[b]]<esc>");
    b.until(|b| b.app.backlink_count("b.md") == 1);
    b.keys("u");
    b.until(|b| b.app.backlink_count("b.md") == 0);
    assert_eq!(b.disk("a.md"), "");
}

#[test]
fn follow_link_to_section_and_missing_note() {
    let mut b = Bench::new(
        &[
            ("a.md", "[[b#Dois]] [[nada]]\n```\n[[b]]\n```"),
            ("b.md", "# Um\n\n## Dois\n"),
        ],
        Some("a.md"),
    );
    b.keys("lll<cr>");
    assert_eq!((b.app.note(), b.at()), (Some("b.md"), (2, 0)));
    b.keys("<c-o>");
    assert_eq!(b.at(), (0, 3));
    b.keys("$<left><cr>");
    assert!(
        b.app.status().contains("nada não existe"),
        "{}",
        b.app.status()
    );
    b.keys(":3<cr>l<cr>");
    assert!(
        b.app.status().contains("nenhum link"),
        "dentro de cerca não é link"
    );
}

#[test]
fn note_picker_and_content_search() {
    let mut b = Bench::new(
        &[
            ("reuniao.md", "# Reunião\n\nágua e esgoto"),
            ("outra.md", "nada"),
        ],
        None,
    );
    assert_eq!(b.app.mode(), Mode::Search, "vault abre no seletor");
    b.keys("reunião");
    let screen = b.screen();
    assert!(
        screen.contains("reuniao.md  Reunião") && !screen.contains("outra.md"),
        "{screen}"
    );
    b.keys("<esc>/AGUA");
    b.until_screen("reuniao.md  3: água e esgoto");
    b.keys("<cr>");
    assert_eq!((b.app.note(), b.at()), (Some("reuniao.md"), (2, 0)));
}

#[test]
fn late_results_of_an_older_query_are_ignored() {
    let mut b = Bench::new(&[("a.md", "x"), ("b.md", "xy")], None);
    b.keys("<esc>/x");
    // Dá tempo para o resultado de "x" chegar à fila antes de a consulta mudar.
    std::thread::sleep(Duration::from_millis(100));
    b.keys("y");
    b.until_screen("b.md  1: xy");
    assert!(!b.screen().contains("a.md"));
}

#[test]
fn new_note_is_created_on_save() {
    let mut b = Bench::new(&[("a.md", "")], None);
    b.keys("<esc>ioi<esc>:w<cr>");
    assert!(b.app.status().contains("sem nome"));
    b.keys(":w a<cr>");
    assert!(b.app.status().contains("já existe"));
    b.keys(":w pasta/nova<cr>");
    assert_eq!(b.disk("pasta/nova.md"), "oi");
    assert_eq!(b.app.note(), Some("pasta/nova.md"));
    b.keys(":e ../fora<cr>");
    assert!(b.app.status().contains("fora do vault"));
}

#[test]
fn refused_files_keep_the_current_note_open() {
    let mut b = Bench::new(&[("a.md", "a")], Some("a.md"));
    fs::write(b.dir.join("bin.md"), b"\0").unwrap();
    b.keys(":e bin<cr>");
    assert!(b.app.status().contains("binário"));
    assert_eq!(b.app.note(), Some("a.md"));
}

#[test]
fn paste_is_literal_and_one_undo() {
    let mut b = Bench::new(&[("a.md", "")], Some("a.md"));
    b.keys("ia");
    b.app.handle(Event::Paste("x\r\ny\0:q\rz".into()), b.now);
    assert_eq!(b.app.text(), "ax\ny:q\nz");
    b.keys("<esc>u");
    assert_eq!(b.app.text(), "a");
}

#[test]
fn every_terminal_size_renders_in_every_mode() {
    let wide = format!("# T\n{}\t日本 👨‍👩‍👧 \x1b[31m\n", "palavra ".repeat(40));
    let mut b = Bench::new(&[("a.md", &wide), ("b.md", "[[a]]")], Some("a.md"));
    for keys in [
        "j$",
        "i",
        "<esc>B",
        "<c-p>",
        "<esc>/pal",
        "<esc>:w um comando comprido",
        "<esc>:help<cr>",
    ] {
        b.keys(keys);
        for w in (0..12).chain([39, 40, 79, 80, 200]) {
            for h in [0, 1, 2, 3, 4, 13, 60] {
                let frame = b.app.render(w, h);
                assert!(!frame.to_text().contains('\x1b'));
                if let Some((x, y)) = frame.cursor {
                    assert!(
                        x < w.into() && y < h.into(),
                        "{keys} {w}x{h}: cursor {x},{y}"
                    );
                }
            }
        }
    }
}

#[test]
fn viewport_follows_the_cursor_both_ways() {
    let text: String = (1..=100)
        .map(|i| format!("linha {i} {}\n", "x".repeat(150)))
        .collect();
    let mut b = Bench::new(&[("a.md", &text)], Some("a.md"));
    b.keys(":50<cr>$");
    let frame = b.app.render(60, 12);
    let screen = frame.to_text();
    assert!(!screen.contains("linha"), "rolou na horizontal:\n{screen}");
    let (x, y) = frame.cursor.unwrap();
    assert!(x == 59 && y < 10);
    b.keys("0");
    let screen = b.app.render(60, 12).to_text();
    assert!(screen.contains(" 50 linha 50 "), "{screen}");
    b.keys("gg");
    assert!(b.app.render(60, 12).to_text().starts_with("  1 linha 1 "));
}

#[test]
fn links_and_code_are_styled() {
    let mut b = Bench::new(&[("a.md", "[[b]] x\n```\n[[b]]")], Some("a.md"));
    let frame = b.app.render(30, 10);
    assert_eq!(frame.style_at(0, 0), Some(Style::Link));
    assert_eq!(frame.style_at(6, 0), Some(Style::Text));
    assert_eq!(frame.style_at(0, 2), Some(Style::Code));
}

#[test]
fn paint_sends_only_the_difference() {
    let mut b = Bench::new(&[("a.md", "abc")], Some("a.md"));
    let draw = |old: Option<&Frame>, new: &Frame| {
        let mut out = Vec::new();
        paint(&mut out, old, new).unwrap();
        String::from_utf8(out).unwrap()
    };
    let first = b.app.render(80, 24);
    assert!(draw(None, &first).contains("abc"));
    b.keys("x");
    let second = b.app.render(80, 24);
    let update = draw(Some(&first), &second);
    assert!(
        update.contains("bc") && !update.contains("NORMAL"),
        "{update:?}"
    );
    let resized = b.app.render(81, 24);
    assert!(
        draw(Some(&second), &resized).contains("NORMAL"),
        "tamanho novo redesenha tudo"
    );
}
