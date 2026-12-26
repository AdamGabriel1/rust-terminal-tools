//! Gramática mínima de Markdown (SPEC §3). Processa linha a linha, em uma passada.

use std::ops::Range;

/// Linhas em base 0; `start..end` são bytes dentro da linha; `col` conta caracteres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Vazio em `[[#seção]]`, que aponta para a própria nota.
    pub target: String,
    pub section: Option<String>,
    pub alias: Option<String>,
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub col: usize,
    /// Trecho da linha em volta do link.
    pub context: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: usize,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedDoc {
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub tags: Vec<Tag>,
    /// Linhas de blocos cercados, incluindo as próprias cercas.
    pub code: Vec<Range<usize>>,
}

impl ParsedDoc {
    /// Texto do primeiro título de nível 1.
    pub fn title(&self) -> Option<&str> {
        let h1 = self.headings.iter().find(|h| h.level == 1);
        h1.map(|h| h.text.as_str()).filter(|t| !t.is_empty())
    }

    pub fn is_code(&self, line: usize) -> bool {
        let i = self.code.partition_point(|r| r.end <= line);
        self.code.get(i).is_some_and(|r| r.contains(&line))
    }

    pub fn find_section(&self, section: &str) -> Option<&Heading> {
        let key = section_key(section);
        self.headings.iter().find(|h| section_key(&h.text) == key)
    }
}

/// Forma de comparar títulos de seção: sem diferença de caixa nem de espaços repetidos.
pub fn section_key(text: &str) -> String {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    words.join(" ")
}

struct Fence {
    mark: char,
    len: usize,
    quote_depth: usize,
    first_line: usize,
}

/// Tira recuo e marcadores de citação; devolve o resto e a profundidade da citação.
fn strip_prefix(line: &str) -> (&str, usize) {
    let rest = line.trim_start_matches([' ', '\t', '>']);
    let depth = line[..line.len() - rest.len()].matches('>').count();
    (rest, depth)
}

/// Caractere e tamanho da cerca no início de `rest`, com o que vem depois dela.
fn fence_marker(rest: &str) -> Option<(char, usize, &str)> {
    let mark = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let after = rest.trim_start_matches(mark);
    let len = rest.len() - after.len();
    (len >= 3).then_some((mark, len, after))
}

/// Analisa um documento. Aceita qualquer iterador de linhas sem `\n`, para que a rope não
/// precise virar uma `String` contígua.
pub fn parse<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> ParsedDoc {
    let mut doc = ParsedDoc::default();
    let mut fence: Option<Fence> = None;
    let mut count = 0;
    for (number, line) in lines.into_iter().enumerate() {
        let line = line.as_ref();
        let line = line.strip_suffix('\r').unwrap_or(line);
        count = number + 1;
        let (rest, quote_depth) = strip_prefix(line);
        let marker = fence_marker(rest);
        if let Some(open) = fence.take() {
            let closes = marker.is_some_and(|(mark, len, after)| {
                mark == open.mark && len >= open.len && after.trim().is_empty()
            });
            if quote_depth >= open.quote_depth {
                if closes {
                    doc.code.push(open.first_line..number + 1);
                } else {
                    fence = Some(open);
                }
                continue;
            }
            // A citação acabou e levou a cerca junto; esta linha já é texto comum.
            doc.code.push(open.first_line..number);
        }
        if let Some((mark, len, info)) = marker {
            if mark == '~' || !info.contains('`') {
                fence = Some(Fence {
                    mark,
                    len,
                    quote_depth,
                    first_line: number,
                });
                continue;
            }
        }
        if let Some((level, text)) = heading(line) {
            doc.headings.push(Heading {
                level,
                text: text.to_owned(),
                line: number,
            });
        }
        scan_inline(line, number, &mut doc);
    }
    if let Some(open) = fence {
        doc.code.push(open.first_line..count);
    }
    doc
}

pub(crate) fn heading(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let text = rest.trim_start_matches('#');
    let level = rest.len() - text.len();
    if !(1..=6).contains(&level) || !(text.is_empty() || text.starts_with([' ', '\t'])) {
        return None;
    }
    let text = text.trim();
    // `## Título ##`: a sequência final só é decoração se vier depois de espaço.
    let bare = text.trim_end_matches('#');
    let text = if bare.is_empty() || bare.ends_with([' ', '\t']) {
        bare.trim_end()
    } else {
        text
    };
    Some((level, text))
}

fn scan_inline(line: &str, number: usize, doc: &mut ParsedDoc) {
    let mut i = 0;
    let mut previous: Option<char> = None;
    // Depois de uma busca sem sucesso por `]]`, não adianta procurar outra vez na linha.
    let mut may_close = true;
    // Sequências de crase sem par nesta linha, por tamanho; evita custo quadrático.
    let mut unpaired: Vec<usize> = Vec::new();
    while let Some(c) = line[i..].chars().next() {
        let rest = &line[i..];
        let mut next = i + c.len_utf8();
        match c {
            '\\' => next += rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => {
                let run = rest.len() - rest.trim_start_matches('`').len();
                next = i + run;
                if !unpaired.contains(&run) {
                    match closing_backticks(&line[next..], run) {
                        Some(end) => next += end,
                        None => unpaired.push(run),
                    }
                }
            }
            '[' if may_close && rest.starts_with("[[") => match rest[2..].find("]]") {
                None => may_close = false,
                Some(len) => {
                    let inner = &rest[2..2 + len];
                    // Em `[[a [[b]]`, o link é o mais interno.
                    if !inner.contains("[[") && !inner.starts_with('[') {
                        let end = i + len + 4;
                        if let Some(link) = link(line, inner, number, i..end) {
                            doc.links.push(link);
                            next = end;
                        }
                    }
                }
            },
            '#' if previous.is_none_or(|p| p.is_whitespace() || "([{,;:\"'".contains(p)) => {
                let name: &str = {
                    let body = &rest[1..];
                    let end = body
                        .find(|c: char| !(c.is_alphanumeric() || is_mark(c) || "_-/".contains(c)))
                        .unwrap_or(body.len());
                    body[..end].trim_end_matches('/')
                };
                if name.chars().any(|c| !c.is_numeric()) {
                    next = i + 1 + name.len();
                    doc.tags.push(Tag {
                        name: name.to_owned(),
                        line: number,
                        start: i,
                        end: next,
                    });
                }
            }
            _ => {}
        }
        previous = line[i..next].chars().next_back();
        i = next;
    }
}

/// Acentos combinantes (texto em NFD) fazem parte da tag.
fn is_mark(c: char) -> bool {
    unicode_normalization::char::is_combining_mark(c)
}

/// Fim (exclusivo) da próxima sequência de exatamente `run` crases.
fn closing_backticks(text: &str, run: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find('`') {
        let start = from + at;
        let len = text[start..].len() - text[start..].trim_start_matches('`').len();
        from = start + len;
        if len == run {
            return Some(from);
        }
    }
    None
}

fn link(line: &str, inner: &str, number: usize, span: Range<usize>) -> Option<Link> {
    let (address, alias) = match inner.split_once('|') {
        Some((a, b)) => (a.strip_suffix('\\').unwrap_or(a), Some(b.trim())),
        None => (inner, None),
    };
    let (target, section) = match address.split_once('#') {
        Some((t, s)) => (t.trim(), Some(s.trim())),
        None => (address.trim(), None),
    };
    let keep = |s: Option<&str>| s.filter(|s| !s.is_empty()).map(str::to_owned);
    let (section, alias) = (keep(section), keep(alias));
    if target.is_empty() && section.is_none() {
        return None;
    }
    Some(Link {
        target: target.to_owned(),
        section,
        alias,
        line: number,
        col: line[..span.start].chars().count(),
        context: context(line, &span),
        start: span.start,
        end: span.end,
    })
}

/// Até 40 caracteres antes e 60 depois do link, com reticências onde houve corte.
fn context(line: &str, span: &Range<usize>) -> String {
    let start = line[..span.start]
        .char_indices()
        .rev()
        .nth(39)
        .map_or(0, |(i, _)| i);
    let end = line[span.end..]
        .char_indices()
        .nth(60)
        .map_or(line.len(), |(i, _)| span.end + i);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(line[start..end].trim());
    if end < line.len() {
        out.push('…');
    }
    out
}
