//! Busca local determinística: fuzzy em caminhos/títulos e termos no conteúdo.

use crate::{parser::heading, Graph};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

/// Minúsculas e sem acentos: "Ação" e "acao" ficam iguais.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let bare = text.nfd().filter(|c| !is_combining_mark(*c));
    bare.flat_map(char::to_lowercase).collect()
}

/// Melhor pontuação de `query` como subsequência de `candidate`; `None` se não for.
/// Os dois textos já devem ter passado por [`fold`].
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i64> {
    const MATCH: i64 = 16;
    const WORD_START: i64 = 12;
    const CONSECUTIVE: i64 = 14;
    const NONE: i64 = i64::MIN / 2;

    let text: Vec<char> = candidate.chars().collect();
    // best[j]: maior pontuação com o caractere atual da consulta casado em text[j].
    let mut best: Vec<i64> = Vec::new();
    for (i, q) in query.chars().filter(|c| !c.is_whitespace()).enumerate() {
        let mut row = vec![NONE; text.len()];
        let mut reachable = NONE; // melhor anterior, já descontada a lacuna até j
        for (j, &c) in text.iter().enumerate() {
            if c == q {
                let starts_word = j == 0 || !text[j - 1].is_alphanumeric();
                let bonus = MATCH + if starts_word { WORD_START } else { 0 };
                let before = if i == 0 {
                    -(j.min(10) as i64)
                } else {
                    let run = if j > 0 {
                        best[j - 1] + CONSECUTIVE
                    } else {
                        NONE
                    };
                    reachable.max(run)
                };
                if before > NONE / 2 {
                    row[j] = before + bonus;
                }
            }
            if i > 0 {
                reachable = (reachable - 1).max(best[j]);
            }
        }
        best = row;
        if best.iter().all(|&s| s == NONE) {
            return None;
        }
    }
    // Entre pontuações iguais, prefere o texto mais curto.
    let length = text.len().min(200) as i64;
    Some(best.into_iter().max().unwrap_or(0) * 8 - length)
}

/// Notas que casam com a consulta, da melhor para a pior; empate pelo caminho.
/// Consulta vazia devolve todas em ordem de caminho.
pub fn search_notes(graph: &Graph, query: &str) -> Vec<(String, i64)> {
    let query = fold(query);
    let mut hits: Vec<(String, i64)> = graph
        .notes()
        .filter_map(|(path, _)| {
            if query.trim().is_empty() {
                return Some((path.to_owned(), 0));
            }
            let by_path = fuzzy_score(&query, &fold(path));
            let by_title = fuzzy_score(&query, &fold(graph.title(path)));
            Some((path.to_owned(), by_path.max(by_title)?))
        })
        .collect();
    hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    hits
}

/// Consulta de conteúdo já normalizada. Todos os termos precisam ocorrer na nota.
#[derive(Debug, Clone)]
pub struct ContentQuery {
    terms: Vec<String>,
}

/// Resultado de uma nota.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentMatch {
    pub score: i64,
    /// Linha (base 0) com mais termos distintos; a primeira, se houver empate.
    pub line: usize,
    pub context: String,
}

impl ContentQuery {
    /// `None` se não houver nenhum termo.
    pub fn new(query: &str) -> Option<Self> {
        let mut terms: Vec<String> = fold(query).split_whitespace().map(Into::into).collect();
        terms.sort();
        terms.dedup();
        (!terms.is_empty()).then_some(Self { terms })
    }

    pub fn search<S: AsRef<str>>(
        &self,
        title: &str,
        lines: impl IntoIterator<Item = S>,
    ) -> Option<ContentMatch> {
        let mut seen = vec![false; self.terms.len()];
        let mut in_heading = vec![false; self.terms.len()];
        let mut count = 0;
        let mut best: Option<(usize, usize, String)> = None;
        for (number, line) in lines.into_iter().enumerate() {
            let line = line.as_ref();
            let folded = fold(line);
            let is_heading = heading(line).is_some();
            let mut distinct = 0;
            for (i, term) in self.terms.iter().enumerate() {
                let n = folded.matches(term.as_str()).count();
                if n > 0 {
                    distinct += 1;
                    count += n;
                    seen[i] = true;
                    in_heading[i] |= is_heading;
                }
            }
            if distinct > best.as_ref().map_or(0, |b| b.0) {
                best = Some((distinct, number, excerpt(line, &folded, &self.terms)));
            }
        }
        let title = fold(title);
        let in_title = self.terms.iter().filter(|t| title.contains(*t)).count();
        if !seen.iter().all(|&s| s) {
            return None;
        }
        let (_, line, context) = best?;
        let headings = in_heading.iter().filter(|&&h| h).count();
        Some(ContentMatch {
            score: (100 * in_title + 20 * headings + count.min(50)) as i64,
            line,
            context,
        })
    }
}

/// Até 100 caracteres da linha, começando um pouco antes do primeiro termo.
fn excerpt(line: &str, folded: &str, terms: &[String]) -> String {
    let first = terms.iter().filter_map(|t| folded.find(t.as_str())).min();
    // A posição vem do texto sem acentos; como aproximação para o recorte, basta.
    let skip = first
        .map_or(0, |b| folded[..b].chars().count())
        .saturating_sub(30);
    let cut: String = line.chars().skip(skip).take(100).collect();
    let prefix = if skip > 0 { "…" } else { "" };
    format!("{prefix}{}", cut.trim())
}
