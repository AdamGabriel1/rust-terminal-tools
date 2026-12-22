use mdgraph::{parse, ParsedDoc};

fn doc(text: &str) -> ParsedDoc {
    parse(text.split('\n'))
}

fn targets(text: &str) -> Vec<String> {
    doc(text).links.into_iter().map(|l| l.target).collect()
}

fn tags(text: &str) -> Vec<String> {
    doc(text).tags.into_iter().map(|t| t.name).collect()
}

#[test]
fn link_forms() {
    let d =
        doc("é [[nota]] [[nota|um alias]] [[nota#Uma seção]] [[p/nota#s|a]] [[#aqui]] [[a\\|b]]");
    let got: Vec<_> = d
        .links
        .iter()
        .map(|l| (l.target.as_str(), l.section.as_deref(), l.alias.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            ("nota", None, None),
            ("nota", None, Some("um alias")),
            ("nota", Some("Uma seção"), None),
            ("p/nota", Some("s"), Some("a")),
            ("", Some("aqui"), None),
            ("a", None, Some("b")),
        ]
    );
    assert_eq!(
        (d.links[0].start, d.links[0].end, d.links[0].col),
        (3, 11, 2)
    );
}

#[test]
fn malformed_links_are_text() {
    for text in [
        "[[]]", "[[ ]]", "[[a", "[a]]", "[[a\nb]]", "[[|x]]", "[[#]]", "\\[[a]]",
    ] {
        assert!(targets(text).is_empty(), "{text:?}");
    }
    assert_eq!(targets("[[a [[b]]"), ["b"]);
    assert_eq!(targets("[[a]][[b]]"), ["a", "b"]);
    assert_eq!(targets("\\\\[[a]]"), ["a"], "a barra escapa a outra barra");
}

#[test]
fn fences_hide_links_tags_and_headings() {
    let d = doc("[[a]]\n```md\n[[x]] #x\n# x\n```\n[[b]] #t\n~~~\n```\n[[y]]\n~~~\n[[c]]");
    let got: Vec<_> = d.links.iter().map(|l| l.target.as_str()).collect();
    assert_eq!(got, ["a", "b", "c"]);
    assert_eq!(d.tags.len(), 1);
    assert!(d.headings.is_empty());
    assert_eq!(d.code, [1..5, 6..10]);
    assert!(d.is_code(3) && !d.is_code(5) && !d.is_code(10));
}

#[test]
fn fence_edge_cases() {
    assert!(
        targets("```\n[[x]]").is_empty(),
        "sem fechamento vai até o fim"
    );
    assert!(
        targets("````\n```\n[[x]]\n````").is_empty(),
        "fechamento mais curto não fecha"
    );
    assert!(targets("```\n``` nao fecha\n[[x]]\n```").is_empty());
    assert_eq!(
        targets("```a`b\n[[x]]"),
        ["x"],
        "info com crase não abre cerca"
    );
    assert!(
        targets("- item\n    ```\n    [[x]]\n    ```").is_empty(),
        "dentro de lista"
    );
    assert_eq!(
        targets("> ```\n> [[x]]\nfora [[y]]"),
        ["y"],
        "a citação encerra a cerca"
    );
    assert!(
        targets("```\r\n[[x]]\r\n```\r").is_empty(),
        "CR de arquivo misto"
    );
}

#[test]
fn inline_code_hides_links() {
    assert_eq!(targets("`[[x]]` [[a]] ``[[y]] ` [[z]]`` [[b]]"), ["a", "b"]);
    assert_eq!(targets("` [[a]]"), ["a"], "crase sem par é texto");
    assert!(tags("`#x`").is_empty());
}

#[test]
fn tag_rules() {
    assert_eq!(
        tags("#ação (#a/b) x#não #123 #a1, ## #"),
        ["ação", "a/b", "a1"]
    );
    assert_eq!(tags("# Título #tag"), ["tag"]);
    assert!(tags("https://x.com/#frag \\#esc").is_empty());
}

#[test]
fn headings_and_title() {
    let d = doc("## Dois ##\n# Um #tag\n#sem espaço\n####### sete\n    # recuo\n#\n# C#");
    let got: Vec<_> = d
        .headings
        .iter()
        .map(|h| (h.level, h.text.as_str()))
        .collect();
    assert_eq!(got, [(2, "Dois"), (1, "Um #tag"), (1, ""), (1, "C#")]);
    assert_eq!(d.title(), Some("Um #tag"));
    assert_eq!(d.find_section("  dOIS ").map(|h| h.line), Some(0));
}

#[test]
fn context_is_cut_around_the_link() {
    let line = format!("{} [[n]] {}", "á".repeat(100), "z".repeat(100));
    let context = &doc(&line).links[0].context;
    assert!(context.starts_with('…') && context.ends_with('…') && context.contains("[[n]]"));
    assert!(context.chars().count() <= 110);
}

#[test]
fn arbitrary_input_does_not_panic_or_blow_up() {
    let parts = [
        "[[",
        "]]",
        "`",
        "``",
        "```",
        "#",
        "|",
        "\\",
        "é",
        "👨‍👩‍👧",
        "\n",
        " ",
        ">",
        "a",
        "~~~",
    ];
    let mut seed = 7usize;
    for _ in 0..3000 {
        let mut text = String::new();
        for _ in 0..25 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            text.push_str(parts[(seed >> 33) % parts.len()]);
        }
        for link in doc(&text).links {
            let line = text.split('\n').nth(link.line).unwrap();
            assert!(line[link.start..link.end].starts_with("[["));
        }
    }
    // Entradas que seriam quadráticas em um parser ingênuo.
    doc(&"[[".repeat(200_000));
    doc(&"`a".repeat(200_001));
}
