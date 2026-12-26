use mdgraph::{CaseMode, ContentQuery};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use textbuf::Rope;
use vault::*;

/// Pasta temporária própria de cada teste, apagada no fim.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("mdforge-vault-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.0).unwrap();
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open(path: &Path) -> Loaded {
    load(path, DEFAULT_MAX_BYTES).unwrap()
}

fn wait(ws: &Workspace, mut done: impl FnMut(&Event) -> bool) -> Event {
    let limit = Instant::now() + Duration::from_secs(20);
    while Instant::now() < limit {
        match ws.poll() {
            Some(event) if done(&event) => return event,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    panic!("evento não chegou");
}

#[test]
fn open_and_save_is_byte_identical_for_any_line_ending() {
    let dir = Dir::new();
    let long = "linha com ç\r\n".repeat(500); // CRLF nas bordas das folhas
    let cases = [
        "",
        "a",
        "a\nb\n",
        "a\r\nb\r\n",
        "a\r\nb\nc",
        "a\rb",
        "\u{FEFF}x\r\ny",
        "a\r\r\nb",
        &long,
    ];
    for text in cases {
        let path = dir.put("n.md", text);
        let file = open(&path);
        let saved = save(&path, &file.rope, file.format, Some(file.stamp), false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), text.as_bytes(), "{text:?}");
        assert_eq!(saved.stamp, file.stamp);
    }
    assert_eq!(dir.names(), ["n.md"], "sem temporários");
}

#[test]
fn crlf_files_are_edited_as_lf_and_written_back_as_crlf() {
    let dir = Dir::new();
    let path = dir.put("n.md", "a\r\nb");
    let mut file = open(&path);
    assert_eq!(file.rope.to_string(), "a\nb");
    file.rope.insert(1, "\nnovo").unwrap();
    save(&path, &file.rope, file.format, Some(file.stamp), false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"a\r\nnovo\r\nb");
}

#[test]
fn unsuitable_files_are_refused() {
    let dir = Dir::new();
    let code = |p: &Path| load(p, 10).unwrap_err().code();
    assert_eq!(code(&dir.put("grande.md", "12345678901")), "too_large");
    assert!(load(&dir.put("limite.md", "1234567890"), 10).is_ok());
    assert_eq!(code(&dir.put("bin.md", b"a\0b")), "binary");
    assert_eq!(code(&dir.put("latin1.md", b"a\xE7\xE3o")), "invalid_utf8");
    assert_eq!(code(&dir.0), "not_a_file");
    assert_eq!(code(&dir.0.join("nada.md")), "io");
}

#[test]
fn external_changes_block_the_save() {
    let dir = Dir::new();
    let path = dir.put("n.md", "original");
    let file = open(&path);
    let mine = Rope::from("minha versão");
    let conflict = |expected| match save(&path, &mine, file.format, expected, false) {
        Err(VaultError::Conflict { kind, .. }) => kind,
        other => panic!("esperava conflito, veio {other:?}"),
    };

    fs::write(&path, "originaL").unwrap(); // mesmo tamanho: só o hash denuncia
    assert_eq!(conflict(Some(file.stamp)), Conflict::Changed);
    assert_eq!(
        fs::read(&path).unwrap(),
        b"originaL",
        "a versão do disco fica intacta"
    );

    fs::remove_file(&path).unwrap();
    assert_eq!(conflict(Some(file.stamp)), Conflict::Deleted);
    assert!(!path.exists());

    fs::write(&path, "de outro").unwrap();
    assert_eq!(conflict(None), Conflict::Created);
    assert_eq!(dir.names(), ["n.md"], "o conflito não deixa temporários");

    save(&path, &mine, file.format, None, true).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "minha versão");
}

#[test]
fn touching_a_file_is_not_a_conflict() {
    let dir = Dir::new();
    let path = dir.put("n.md", "igual");
    let file = open(&path);
    fs::write(&path, "igual").unwrap(); // mtime novo, mesmo conteúdo
    save(
        &path,
        &Rope::from("x"),
        file.format,
        Some(file.stamp),
        false,
    )
    .unwrap();
}

#[cfg(unix)]
#[test]
fn save_keeps_permissions_and_symlinks_and_respects_read_only() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = Dir::new();
    let path = dir.put("real.md", "a");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.0.join("link.md");
    symlink(&path, &link).unwrap();

    let file = open(&link);
    save(
        &link,
        &Rope::from("b"),
        file.format,
        Some(file.stamp),
        false,
    )
    .unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(fs::read(&path).unwrap(), b"b");
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);

    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    let refused = save(&path, &Rope::from("c"), file.format, None, true);
    assert_eq!(refused.unwrap_err().code(), "read_only");
    assert_eq!(fs::read(&path).unwrap(), b"b");
}

#[test]
fn failed_save_leaves_the_original_alone() {
    let dir = Dir::new();
    let path = dir.put("n.md", "original");
    let missing = dir.0.join("sem-pasta/n.md");
    let result = save(
        &missing,
        &Rope::from("x"),
        TextFormat::default(),
        None,
        false,
    );
    assert_eq!(result.unwrap_err().code(), "io");
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(dir.names(), ["n.md"]);
}

#[test]
fn refresh_only_parses_what_changed() {
    let dir = Dir::new();
    dir.put("a.md", "[[b]]");
    dir.put("sub/b.md", "x");
    dir.put(".obsidian/oculto.md", "x");
    dir.put("foto.png", b"\0");
    dir.put("bin.md", b"\0");
    let index = SharedIndex::new(CaseMode::Insensitive);
    let refresh = || {
        let stats = index.refresh(&dir.0, 100, &CancelToken::default(), |_, _| {});
        let s = stats.unwrap();
        (s.parsed, s.reused, s.removed)
    };
    assert_eq!(refresh(), (2, 0, 0));
    assert_eq!(index.read().issues["bin.md"].code(), "binary");
    assert_eq!(refresh(), (0, 2, 0));

    dir.put("a.md", "[[c]]"); // mesmo tamanho
    fs::rename(dir.0.join("sub/b.md"), dir.0.join("sub/c.md")).unwrap();
    dir.put("bin.md", "agora é texto");
    assert_eq!(refresh(), (3, 0, 1));
    let index = index.read();
    assert!(index.issues.is_empty());
    assert_eq!(index.graph.backlinks("sub/c.md").len(), 1);
    assert!(index.graph.get("sub/b.md").is_none());
}

#[test]
fn cancelled_refresh_stops_and_can_resume() {
    let dir = Dir::new();
    for i in 0..50 {
        dir.put(&format!("{i:02}.md"), "[[00]]");
    }
    let index = SharedIndex::new(CaseMode::Insensitive);
    let cancel = CancelToken::default();
    let result = index.refresh(&dir.0, 100, &cancel, |done, _| {
        if done == 10 {
            cancel.cancel();
        }
    });
    assert!(matches!(result, Err(VaultError::Cancelled)));
    assert_eq!(index.read().graph.len(), 10);
    let stats = index.refresh(&dir.0, 100, &CancelToken::default(), |_, _| {});
    assert_eq!(stats.unwrap().parsed, 40);
}

#[test]
fn missing_root_is_an_error() {
    let dir = Dir::new();
    assert!(Workspace::open(&dir.0.join("nada"), Options::default()).is_err());
}

#[test]
fn live_text_drives_backlinks_until_released() {
    let dir = Dir::new();
    dir.put("a.md", "nada");
    dir.put("b.md", "");
    let ws = Workspace::open(&dir.0, Options::default()).unwrap();
    wait(&ws, |e| matches!(e, Event::Refreshed(Ok(_))));
    let count = || ws.index.read().graph.backlinks("b.md").len();
    assert_eq!(count(), 0);

    ws.set_live("a.md", "[[b]]".into());
    wait(&ws, |e| matches!(e, Event::GraphChanged));
    assert_eq!(count(), 1);
    ws.refresh();
    wait(&ws, |e| matches!(e, Event::Refreshed(Ok(_))));
    assert_eq!(
        count(),
        1,
        "a varredura não troca o texto em edição pelo do disco"
    );

    ws.release_live();
    wait(&ws, |e| matches!(e, Event::GraphChanged));
    assert_eq!(count(), 0, "descartado: vale o disco");
}

#[test]
fn content_search_ranks_and_sees_unsaved_text() {
    let dir = Dir::new();
    dir.put("a.md", "água\n\nágua");
    dir.put("b.md", "# Água");
    dir.put("c.md", "nada");
    let mut ws = Workspace::open(&dir.0, Options::default()).unwrap();
    wait(&ws, |e| matches!(e, Event::Refreshed(Ok(_))));
    let live = Some(("c.md".to_owned(), Rope::from("x\nagua")));
    let first = ws.search(ContentQuery::new("nada").unwrap(), None).unwrap();
    let second = ws.search(ContentQuery::new("AGUA").unwrap(), live).unwrap();
    assert_ne!(first, second);
    let event = wait(
        &ws,
        |e| matches!(e, Event::Found { id, .. } if *id == second),
    );
    let Event::Found { hits, .. } = event else {
        unreachable!()
    };
    let got: Vec<_> = hits
        .iter()
        .map(|h| (h.path.as_str(), h.found.line))
        .collect();
    assert_eq!(got, [("b.md", 0), ("a.md", 0), ("c.md", 1)]);
}

#[test]
fn typed_paths_stay_inside_the_vault() {
    let dir = Dir::new();
    dir.put("lista.txt", "x");
    let ws = Workspace::open(&dir.0, Options::default()).unwrap();
    assert_eq!(ws.note_path("sub/./nova").unwrap(), "sub/nova.md");
    assert_eq!(ws.note_path("v1.0").unwrap(), "v1.0.md");
    assert_eq!(ws.note_path("lista.txt").unwrap(), "lista.txt");
    for bad in ["../x", "/etc/passwd", "", "."] {
        assert!(ws.note_path(bad).is_err(), "{bad:?}");
    }
}
