//! Subcomandos headless, executando o binário de verdade.

use std::path::Path;
use std::process::{Command, Output};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture");

fn mdforge(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mdforge"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(args: &[&str]) -> String {
    let out = mdforge(args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    String::from_utf8(out.stdout).unwrap()
}

/// Compara com o arquivo versionado. `MDFORGE_UPDATE=1 cargo test` regrava os esperados.
fn assert_golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("MDFORGE_UPDATE").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).unwrap();
    assert_eq!(actual, expected, "{name}");
}

#[test]
fn index_json_is_stable() {
    let first = stdout(&["index", FIXTURE, "--json"]);
    assert_golden("index.json", &first);
    assert_eq!(first, stdout(&["--json", "index", FIXTURE]));
}

#[test]
fn backlinks_json_is_stable() {
    let json = stdout(&["backlinks", FIXTURE, "agua", "--json"]);
    assert_golden("backlinks.json", &json);
    for name in ["agua.md", "AGUA", "./agua.md"] {
        assert_eq!(
            json,
            stdout(&["backlinks", FIXTURE, name, "--json"]),
            "{name}"
        );
    }
}

#[test]
fn text_output() {
    assert!(stdout(&["index", FIXTURE]).starts_with("3 notas\n"));
    let text = stdout(&["backlinks", FIXTURE, "plano"]);
    assert!(
        text.starts_with("projetos/plano.md: 1 backlinks\n  inicio.md:3  "),
        "{text}"
    );
}

#[test]
fn options_change_the_result() {
    let json = stdout(&["index", FIXTURE, "--json", "--case-sensitive"]);
    assert!(
        json.contains("\"target\": \"Agua\",\n      \"line\": 4"),
        "[[Agua]] sem destino"
    );
    let json = stdout(&["index", FIXTURE, "--json", "--max-bytes", "60"]);
    assert!(json.contains("\"reason\": \"too_large\""));
}

#[test]
fn failures_have_exit_codes_and_keep_stdout_clean() {
    let cases: &[(&[&str], i32)] = &[
        (&[], 2),
        (&["index"], 2),
        (&["index", FIXTURE, "sobra"], 2),
        (&["backlinks", FIXTURE], 2),
        (&["search", FIXTURE], 2),
        (&["search", FIXTURE, "--", "--"], 2),
        (&["index", FIXTURE, "--nada"], 2),
        (&["index", FIXTURE, "--max-bytes", "x"], 2),
        (&["nao-existe.txt"], 2),
        (&["index", "/nao/existe"], 1),
        (&["backlinks", FIXTURE, "ninguem"], 1),
        (&["backlinks", FIXTURE, ""], 1),
        (&[FIXTURE], 1), // editor sem terminal
    ];
    for (args, code) in cases {
        let out = mdforge(args);
        assert_eq!(out.status.code(), Some(*code), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
}

/// Um gosearch falso registra os argumentos: o contrato é a linha de comando dele.
#[cfg(unix)]
#[test]
fn search_indexes_then_queries_gosearch() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("mdforge-search-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("gosearch");
    std::fs::write(&fake, "#!/bin/sh\necho \"$1|$2|$3\"\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let run = |program: &Path| {
        Command::new(env!("CARGO_BIN_EXE_mdforge"))
            .args(["search", FIXTURE, "água doce", "--json"])
            .env("MDFORGE_GOSEARCH", program)
            .env("XDG_STATE_HOME", &dir)
            .output()
            .unwrap()
    };
    let (good, missing) = (run(&fake), run(&dir.join("nada")));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&good.stdout),
        "search|água doce|--json\n"
    );
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("MDFORGE_GOSEARCH"));
}
