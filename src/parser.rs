//! Tokens → AST, por descida recursiva.

use crate::lexer::{ParseError, Part, Tok, Token, Word, error, tokenize};

pub type List = Vec<Command>;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Simple(Simple),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Simple {
    pub words: Vec<Word>,
}

pub fn parse(src: &str) -> Result<List, ParseError> {
    let toks = tokenize(src)?;
    let mut list = List::new();
    let mut cur = Simple::default();
    for Token { tok, start, .. } in toks {
        match tok {
            Tok::Word(w) => cur.words.push(w),
            Tok::Newline if cur.words.is_empty() => {}
            Tok::Newline => list.push(Command::Simple(std::mem::take(&mut cur))),
            _ => return error(start, "operador ainda não suportado"),
        }
    }
    if !cur.words.is_empty() {
        list.push(Command::Simple(cur));
    }
    Ok(list)
}

/// Texto da palavra sem as aspas.
pub fn plain(w: &Word) -> String {
    w.iter()
        .map(|p| match p {
            Part::Lit(s) | Part::Quoted(s) => s.as_str(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn um_comando_por_linha() {
        let l = parse("a b\n\n c 'd e'\n").unwrap();
        let Command::Simple(s) = &l[1];
        assert_eq!((l.len(), s.words.iter().map(plain).collect::<Vec<_>>()), (2, vec!["c".into(), "d e".into()]));
    }
}
