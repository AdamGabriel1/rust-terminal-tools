use mdgraph::{fold, fuzzy_score, parse, search_notes, CaseMode, ContentQuery, Graph};

fn graph(case: CaseMode, notes: &[(&str, &str)]) -> Graph {
    let mut g = Graph::new(case);
    for (path, text) in notes {
        g.upsert(path, parse(text.split('\n')));
    }
    g
}

fn sources(g: &Graph, path: &str) -> Vec<(String, usize)> {
    let links = g.backlinks(path).into_iter();
    links.map(|b| (b.source, b.link.line)).collect()
}

fn resolve(g: &Graph, from: &str, target: &str) -> Option<(String, bool)> {
    g.resolve(from, target)
        .map(|r| (r.path.to_owned(), r.ambiguous))
}

#[test]
fn backlinks_cover_aliases_sections_and_skip_code() {
    let g = graph(
        CaseMode::Insensitive,
        &[
            ("b.md", "# B\n[[b]] e [[#B]]"),
            ("a.md", "[[b|alias]]\n\nver [[b#B]]"),
            ("c.md", "```\n[[b]]\n```\n`[[b]]`"),
            ("d.md", "[[B.md]]"),
        ],
    );
    let expected = [("a.md".into(), 0), ("a.md".into(), 2), ("d.md".into(), 0)];
    assert_eq!(
        sources(&g, "b.md"),
        expected,
        "sem links de si mesma nem de código"
    );
    let first = &g.backlinks("b.md")[0];
    assert_eq!(first.link.alias.as_deref(), Some("alias"));
    assert_eq!(first.link.context, "[[b|alias]]");
    assert_eq!(g.orphans(), ["a.md", "c.md", "d.md"]);
}

#[test]
fn removing_and_renaming_update_the_index() {
    let mut g = graph(
        CaseMode::Insensitive,
        &[("a.md", "[[b]] [[novo]]"), ("b.md", "")],
    );
    assert_eq!(sources(&g, "b.md").len(), 1);
    assert_eq!(g.unresolved().len(), 1);

    // Renomear b -> novo: o link antigo quebra e o que esperava "novo" passa a valer.
    assert!(g.remove("b.md"));
    g.upsert("novo.md", parse([""]));
    assert!(sources(&g, "b.md").is_empty());
    assert_eq!(sources(&g, "novo.md").len(), 1);
    assert_eq!(g.unresolved()[0].link.target, "b");

    // Remover a origem apaga os backlinks.
    g.remove("a.md");
    assert!(sources(&g, "novo.md").is_empty());
    assert!(!g.remove("a.md"));
}

#[test]
fn editing_a_source_replaces_its_links() {
    let mut g = graph(
        CaseMode::Insensitive,
        &[("a.md", "[[b]]"), ("b.md", ""), ("c.md", "")],
    );
    g.upsert("a.md", parse(["[[c]]"]));
    assert!(sources(&g, "b.md").is_empty());
    assert_eq!(sources(&g, "c.md").len(), 1);
}

#[test]
fn name_collisions_follow_the_documented_order() {
    let g = graph(
        CaseMode::Insensitive,
        &[
            ("z/deep/nota.md", ""),
            ("proj/nota.md", ""),
            ("outro/nota.md", ""),
            ("proj/origem.md", ""),
            ("raiz.md", ""),
        ],
    );
    let hit = |p: &str, amb| Some((p.to_owned(), amb));
    assert_eq!(
        resolve(&g, "proj/origem.md", "nota"),
        hit("proj/nota.md", true),
        "mesma pasta"
    );
    assert_eq!(
        resolve(&g, "raiz.md", "nota"),
        hit("outro/nota.md", true),
        "mais rasa, alfabética"
    );
    assert_eq!(
        resolve(&g, "raiz.md", "deep/nota"),
        hit("z/deep/nota.md", false),
        "sufixo"
    );
    assert_eq!(
        resolve(&g, "raiz.md", "eep/nota"),
        None,
        "sufixo só em limite de pasta"
    );
    assert_eq!(
        resolve(&g, "raiz.md", "/deep/nota"),
        None,
        "a partir da raiz é exato"
    );
    assert_eq!(
        resolve(&g, "proj/origem.md", "../outro/nota"),
        hit("outro/nota.md", false)
    );
    assert_eq!(
        resolve(&g, "proj/origem.md", "./nota.md"),
        hit("proj/nota.md", false)
    );
    assert_eq!(resolve(&g, "raiz.md", "../nota"), None, "fora do vault");
    assert_eq!(
        resolve(&g, "raiz.md", "outro\\nota"),
        hit("outro/nota.md", false)
    );
}

#[test]
fn a_new_file_can_take_over_an_ambiguous_link() {
    let mut g = graph(
        CaseMode::Insensitive,
        &[("p/a.md", "[[n]]"), ("x/n.md", "")],
    );
    assert_eq!(sources(&g, "x/n.md").len(), 1);
    g.upsert("p/n.md", parse([""]));
    assert!(sources(&g, "x/n.md").is_empty());
    assert_eq!(sources(&g, "p/n.md").len(), 1);
}

#[test]
fn case_and_unicode_normalization() {
    let notes = [("São.md", ""), ("a.md", "[[são]] [[Sa\u{303}o]]")];
    assert_eq!(
        sources(&graph(CaseMode::Insensitive, &notes), "São.md").len(),
        2
    );
    assert_eq!(
        sources(&graph(CaseMode::Sensitive, &notes), "São.md").len(),
        1,
        "só o NFD igual"
    );

    let g = graph(CaseMode::Insensitive, &[("Nota.md", ""), ("nota.md", "")]);
    assert_eq!(
        resolve(&g, "x.md", "nota"),
        Some(("nota.md".into(), true)),
        "grafia exata vence"
    );
    assert_eq!(resolve(&g, "x.md", "Nota"), Some(("Nota.md".into(), true)));
}

#[test]
fn fuzzy_ranking() {
    let g = graph(
        CaseMode::Insensitive,
        &[
            ("reuniao.md", ""),
            ("receita/uniao.md", ""),
            ("x.md", "# Reunião geral"),
            ("nada.md", ""),
        ],
    );
    let order: Vec<_> = search_notes(&g, "REUNIÃO")
        .into_iter()
        .map(|h| h.0)
        .collect();
    assert_eq!(order, ["reuniao.md", "x.md", "receita/uniao.md"]);
    let all: Vec<_> = search_notes(&g, " ").into_iter().map(|h| h.0).collect();
    assert_eq!(all, ["nada.md", "receita/uniao.md", "reuniao.md", "x.md"]);
    assert_eq!(fuzzy_score("ba", "ab"), None);
    assert!(fuzzy_score("mn", "minhas notas") > fuzzy_score("mn", "comando"));
    assert_eq!(fold("AÇÃO İ"), "acao i");
}

#[test]
fn content_search_requires_every_term_and_ranks_titles_first() {
    let q = ContentQuery::new("  Água esgoto ").unwrap();
    let text = ["intro", "água", "a agua e o ESGOTO", "agua esgoto"];
    let m = q.search("Notas", text).unwrap();
    assert_eq!((m.line, m.score), (2, 5));
    assert!(q.search("Notas", ["só água"]).is_none());
    let titled = q.search("Água", ["# Água", "esgoto"]).unwrap();
    assert_eq!(titled.score, 100 + 20 + 2);
    assert!(ContentQuery::new("  ").is_none());
}
