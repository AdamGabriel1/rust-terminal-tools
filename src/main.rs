//! Linha de comando do mdforge.

mod json;

use json::Json;
use mdgraph::{is_note_path, CaseMode, Graph, Link};
use std::collections::hash_map::DefaultHasher;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use tui::TuiError;
use vault::{CancelToken, Index, Options, SharedIndex, VaultError};

const USAGE: &str = "\
mdforge: editor e organizador de notas Markdown

Uso:
  mdforge <vault-ou-arquivo>               abre o editor
  mdforge index <dir> [--json]             notas, links, órfãs e links quebrados
  mdforge backlinks <dir> <nota> [--json]  links que apontam para a nota
  mdforge search <dir> <texto> [--json]    busca por relevância (usa o gosearch)

Opções:
  --max-bytes <n>    recusa arquivos maiores que n bytes (padrão: 16777216)
  --case-sensitive   diferencia maiúsculas ao resolver links
  --log <arquivo>    log do editor (padrão: ~/.local/state/mdforge/mdforge.log)
  -h, --help         esta ajuda
  -V, --version      versão

Para abrir uma pasta chamada \"index\", use ./index.
";

enum Error {
    Usage(String),
    Vault(VaultError),
    Tui(TuiError),
    NoteNotFound(String),
    Output(io::Error),
    Search(String),
}

impl From<VaultError> for Error {
    fn from(e: VaultError) -> Self {
        Self::Vault(e)
    }
}

#[derive(Default)]
struct Args {
    positional: Vec<OsString>,
    json: bool,
    options: Options,
    log: Option<PathBuf>,
}

enum Parsed {
    Run(Args),
    Print(String),
}

fn parse_args(mut raw: impl Iterator<Item = OsString>) -> Result<Parsed, Error> {
    let mut args = Args::default();
    let mut only_positional = false;
    while let Some(arg) = raw.next() {
        let text = arg.to_string_lossy();
        if only_positional || !text.starts_with('-') {
            args.positional.push(arg);
            continue;
        }
        let mut value = || {
            let missing = || Error::Usage(format!("{text} precisa de um valor"));
            raw.next().ok_or_else(missing)
        };
        match &*text {
            "--" => only_positional = true,
            "--json" => args.json = true,
            "--case-sensitive" => args.options.case = CaseMode::Sensitive,
            "--log" => args.log = Some(value()?.into()),
            "--max-bytes" => {
                let given = value()?;
                let parsed = given.to_str().and_then(|v| v.parse().ok());
                args.options.max_bytes = parsed.filter(|&n| n > 0).ok_or_else(|| {
                    Error::Usage("--max-bytes precisa de um inteiro positivo".into())
                })?;
            }
            "-h" | "--help" => return Ok(Parsed::Print(USAGE.into())),
            "-V" | "--version" => {
                return Ok(Parsed::Print(format!(
                    "mdforge {}\n",
                    env!("CARGO_PKG_VERSION")
                )))
            }
            _ => return Err(Error::Usage(format!("opção desconhecida: {text}"))),
        }
    }
    Ok(Parsed::Run(args))
}

fn run(args: Args) -> Result<(), Error> {
    let words: Vec<&OsString> = args.positional.iter().collect();
    match words[..] {
        [cmd, dir] if cmd == "index" => {
            let index = build_index(Path::new(dir), args.options)?;
            let index = index.read();
            print(&if args.json {
                format!("{}\n", index_json(&index))
            } else {
                index_text(&index)
            })
        }
        [cmd, dir, note] if cmd == "backlinks" => {
            let index = build_index(Path::new(dir), args.options)?;
            let note = note.to_string_lossy();
            let index = index.read();
            let found = index
                .graph
                .resolve("", &note)
                .filter(|_| !note.trim().is_empty())
                .ok_or_else(|| Error::NoteNotFound(note.clone().into_owned()))?;
            print(&if args.json {
                let json = backlinks_json(&index.graph, found.path, found.ambiguous);
                format!("{json}\n")
            } else {
                backlinks_text(&index.graph, found.path)
            })
        }
        [cmd, dir, query] if cmd == "search" => search(Path::new(dir), query, args.json),
        [cmd, ..] if cmd == "index" || cmd == "backlinks" || cmd == "search" => {
            Err(Error::Usage("argumentos incorretos".into()))
        }
        [_] if args.json => Err(Error::Usage(
            "--json só vale para index, backlinks e search".into(),
        )),
        [path] => edit(Path::new(path), args.options, args.log),
        _ => Err(Error::Usage("informe um vault ou arquivo".into())),
    }
}

/// Busca no vault com o gosearch-fts, que mantém um índice por vault e só relê o que mudou.
fn search(dir: &Path, query: &OsStr, json: bool) -> Result<(), Error> {
    let fail = |text: String| Error::Search(text);
    // Um termo iniciado por "-" seria lido como opção; o hífen não muda a busca.
    let query = query.to_string_lossy();
    let query = query.trim_start_matches(|c: char| c == '-' || c.is_whitespace());
    if query.is_empty() {
        return Err(Error::Usage("informe o que buscar".into()));
    }
    let dir = dir
        .canonicalize()
        .map_err(|e| fail(format!("{}: {e}", dir.display())))?;
    if !dir.is_dir() {
        return Err(fail(format!("{} não é uma pasta", dir.display())));
    }
    let state = tui::default_log_path().ok_or_else(|| fail("defina HOME".into()))?;
    let cache = state.with_file_name("search");
    // O índice guarda o texto das notas: a pasta é só do usuário.
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&cache)
        .map_err(|e| fail(format!("{}: {e}", cache.display())))?;
    // Se o hash mudar em outra versão do Rust, o índice só é refeito.
    let mut hash = DefaultHasher::new();
    dir.hash(&mut hash);
    let db = cache.join(format!("{:016x}.db", hash.finish()));

    let program = std::env::var_os("MDFORGE_GOSEARCH").unwrap_or_else(|| "gosearch".into());
    let call = |args: &[&OsStr]| -> Result<Vec<u8>, Error> {
        let out = Command::new(&program)
            .args(args)
            .arg("--db")
            .arg(&db)
            .output();
        let out = out.map_err(|e| {
            fail(format!(
                "não foi possível executar o gosearch ({e}); instale o gosearch-fts no PATH ou aponte MDFORGE_GOSEARCH para ele"
            ))
        })?;
        if !out.status.success() {
            return Err(fail(String::from_utf8_lossy(&out.stderr).trim().to_owned()));
        }
        Ok(out.stdout)
    };
    let os = OsStr::new;
    call(&[
        os("index"),
        dir.as_os_str(),
        os("--ext"),
        os(".md,.markdown"),
    ])?;
    let mut args = vec![os("search"), os(query)];
    if json {
        args.push(os("--json"));
    }
    print(&String::from_utf8_lossy(&call(&args)?))
}

fn edit(path: &Path, options: Options, log: Option<PathBuf>) -> Result<(), Error> {
    let (root, note) = if path.is_dir() {
        (path.to_owned(), None)
    } else {
        let name = path.file_name().and_then(|n| n.to_str());
        let name = name.ok_or_else(|| VaultError::BadName { path: path.into() })?;
        if !path.exists() && !is_note_path(name) {
            return Err(Error::Usage(format!(
                "{} não existe (para criar uma nota, use a extensão .md)",
                path.display()
            )));
        }
        // O vault de um arquivo avulso é a pasta dele.
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        let root = parent.unwrap_or(Path::new("."));
        (root.to_owned(), Some(name.to_owned()))
    };
    tui::run(tui::Config {
        root,
        note,
        options,
        log: log.or_else(tui::default_log_path),
    })
    .map_err(Error::Tui)
}

fn build_index(dir: &Path, options: Options) -> Result<SharedIndex, Error> {
    let index = SharedIndex::new(options.case);
    index.refresh(dir, options.max_bytes, &CancelToken::default(), |_, _| {})?;
    Ok(index)
}

fn print(text: &str) -> Result<(), Error> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        // `mdforge index . | head` fecha a saída antes do fim, e isso é normal.
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(Error::Output(e)),
        _ => Ok(()),
    }
}

fn position(link: &Link) -> [(&'static str, Json); 2] {
    [
        ("line", Json::Number(link.line + 1)),
        ("column", Json::Number(link.col + 1)),
    ]
}

fn link_json(graph: &Graph, source: &str, link: &Link) -> Json {
    let resolved = graph.resolve(source, &link.target);
    let [line, column] = position(link);
    Json::Object(vec![
        ("target", link.target.as_str().into()),
        ("section", link.section.as_deref().into()),
        ("alias", link.alias.as_deref().into()),
        line,
        column,
        ("resolved", resolved.as_ref().map(|r| r.path).into()),
        (
            "ambiguous",
            Json::Bool(resolved.is_some_and(|r| r.ambiguous)),
        ),
    ])
}

fn index_json(index: &Index) -> Json {
    let graph = &index.graph;
    let notes = graph.notes().map(|(path, doc)| {
        let mut tags: Vec<&str> = doc.tags.iter().map(|t| t.name.as_str()).collect();
        tags.sort_unstable();
        tags.dedup();
        let headings = doc.headings.iter().map(|h| {
            Json::Object(vec![
                ("level", Json::Number(h.level)),
                ("text", h.text.as_str().into()),
                ("line", Json::Number(h.line + 1)),
            ])
        });
        Json::Object(vec![
            ("path", path.into()),
            ("title", graph.title(path).into()),
            ("tags", tags.into_iter().collect()),
            ("headings", headings.collect()),
            (
                "links",
                doc.links
                    .iter()
                    .map(|l| link_json(graph, path, l))
                    .collect(),
            ),
            ("backlinks", Json::Number(graph.backlinks(path).len())),
        ])
    });
    let unresolved = graph.unresolved().into_iter().map(|u| {
        let [line, column] = position(u.link);
        Json::Object(vec![
            ("source", u.source.into()),
            ("target", u.link.target.as_str().into()),
            line,
            column,
        ])
    });
    let skipped = index.issues.iter().map(|(path, error)| {
        Json::Object(vec![
            ("path", path.as_str().into()),
            ("reason", error.code().into()),
        ])
    });
    Json::Object(vec![
        ("version", Json::Number(1)),
        ("notes", notes.collect()),
        ("orphans", graph.orphans().into_iter().collect()),
        ("unresolved", unresolved.collect()),
        ("skipped", skipped.collect()),
    ])
}

fn backlinks_json(graph: &Graph, note: &str, ambiguous: bool) -> Json {
    let backlinks = graph.backlinks(note).into_iter().map(|b| {
        let [line, column] = position(&b.link);
        Json::Object(vec![
            ("source", b.source.as_str().into()),
            ("title", b.title.as_str().into()),
            line,
            column,
            ("section", b.link.section.as_deref().into()),
            ("alias", b.link.alias.as_deref().into()),
            ("context", b.link.context.as_str().into()),
        ])
    });
    Json::Object(vec![
        ("version", Json::Number(1)),
        ("note", note.into()),
        ("ambiguous", Json::Bool(ambiguous)),
        ("backlinks", backlinks.collect()),
    ])
}

// `write!` em `String` nunca falha; por isso os resultados abaixo são ignorados.

fn index_text(index: &Index) -> String {
    let graph = &index.graph;
    let mut out = format!("{} notas\n", graph.len());
    for (path, doc) in graph.notes() {
        let (links, back) = (doc.links.len(), graph.backlinks(path).len());
        let _ = writeln!(out, "  {path}  ({links} links, {back} backlinks)");
    }
    let orphans = graph.orphans();
    let _ = writeln!(out, "\n{} órfãs", orphans.len());
    for path in orphans {
        let _ = writeln!(out, "  {path}");
    }
    let unresolved = graph.unresolved();
    let _ = writeln!(out, "\n{} links sem destino", unresolved.len());
    for u in unresolved {
        let _ = writeln!(out, "  {}:{}  {}", u.source, u.link.line + 1, u.link.target);
    }
    if !index.issues.is_empty() {
        let _ = writeln!(out, "\n{} ignorados", index.issues.len());
        for error in index.issues.values() {
            let _ = writeln!(out, "  {error}");
        }
    }
    out
}

fn backlinks_text(graph: &Graph, note: &str) -> String {
    let backlinks = graph.backlinks(note);
    let mut out = format!("{note}: {} backlinks\n", backlinks.len());
    for b in backlinks {
        let _ = writeln!(
            out,
            "  {}:{}  {}",
            b.source,
            b.link.line + 1,
            b.link.context
        );
    }
    out
}

fn main() -> ExitCode {
    let result = match parse_args(std::env::args_os().skip(1)) {
        Ok(Parsed::Print(text)) => print(&text),
        Ok(Parsed::Run(args)) => run(args),
        Err(e) => Err(e),
    };
    let (code, message) = match result {
        Ok(()) => return ExitCode::SUCCESS,
        Err(Error::Usage(text)) => (2, format!("{text}\n\n{USAGE}")),
        Err(Error::Vault(e)) => (1, format!("{e}\n")),
        Err(Error::Tui(e)) => (1, format!("{e}\n")),
        Err(Error::Search(text)) => (1, format!("{text}\n")),
        Err(Error::NoteNotFound(note)) => (1, format!("nota não encontrada: {note}\n")),
        Err(Error::Output(e)) => (1, format!("não foi possível escrever a saída: {e}\n")),
    };
    // Se nem stderr aceita a mensagem, resta o código de saída.
    let _ = write!(io::stderr(), "mdforge: {message}");
    ExitCode::from(code)
}
