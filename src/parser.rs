//! Tokens → AST, por descida recursiva.

use crate::lexer::{ParseError, Part, RedirOp, Tok, Token, Word, error, incomplete, tokenize};

pub type List = Vec<Command>;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Simple(Simple),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Simple {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub fd: i32,
    pub op: RedirOp,
    pub target: Word,
}

pub fn parse(src: &str) -> Result<List, ParseError> {
    let mut p = Parser { toks: tokenize(src)?, i: 0, len: src.len() };
    let mut list = List::new();
    loop {
        while p.peek() == Some(&Tok::Newline) {
            p.i += 1;
        }
        if p.peek().is_none() {
            return Ok(list);
        }
        list.push(p.command()?);
        if !matches!(p.peek(), None | Some(Tok::Newline)) {
            return p.unexpected();
        }
    }
}

struct Parser {
    toks: Vec<Token>,
    i: usize,
    len: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|t| &t.tok)
    }

    fn pos(&self) -> usize {
        self.toks.get(self.i).map_or(self.len, |t| t.start)
    }

    fn unexpected<T>(&self) -> Result<T, ParseError> {
        match self.peek() {
            None => incomplete(self.len, "fim inesperado da entrada"),
            Some(t) => error(self.pos(), format!("{} inesperado", describe(t))),
        }
    }

    fn command(&mut self) -> Result<Command, ParseError> {
        let mut cmd = Simple::default();
        loop {
            match self.peek() {
                Some(Tok::Word(w)) => {
                    cmd.words.push(w.clone());
                    self.i += 1;
                }
                Some(Tok::Redir(..)) => cmd.redirects.push(self.redirect()?),
                _ if cmd == Simple::default() => return self.unexpected(),
                _ => return Ok(Command::Simple(cmd)),
            }
        }
    }

    fn redirect(&mut self) -> Result<Redirect, ParseError> {
        let Some(&Tok::Redir(fd, op)) = self.peek() else {
            return self.unexpected();
        };
        self.i += 1;
        match self.peek() {
            Some(Tok::Word(w)) => {
                let target = w.clone();
                self.i += 1;
                Ok(Redirect { fd, op, target })
            }
            _ => error(self.pos(), "falta o alvo do redirecionamento"),
        }
    }
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Word(w) => return format!("`{}`", plain(w)),
        Tok::Redir(..) => "redirecionamento",
        Tok::Newline => "fim de linha",
        Tok::Semi => "`;`",
        Tok::Amp => "`&`",
        Tok::AndIf => "`&&`",
        Tok::OrIf => "`||`",
        Tok::Pipe => "`|`",
    }
    .into()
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

    fn simple(src: &str) -> Vec<Simple> {
        parse(src).unwrap().into_iter().map(|Command::Simple(s)| s).collect()
    }

    #[test]
    fn um_comando_por_linha() {
        let l = simple("a b\n\n c 'd e'\n");
        let words: Vec<_> = l[1].words.iter().map(plain).collect();
        assert_eq!((l.len(), words), (2, vec!["c".to_string(), "d e".into()]));
    }

    #[test]
    fn redirecionamentos_em_qualquer_posicao() {
        let c = &simple("<in cmd 2>&1 arg >>'o ut'")[0];
        assert_eq!(c.words.len(), 2);
        let r: Vec<_> = c.redirects.iter().map(|r| (r.fd, r.op, plain(&r.target))).collect();
        assert_eq!(
            r,
            [
                (0, RedirOp::Read, "in".into()),
                (2, RedirOp::Dup, "1".into()),
                (1, RedirOp::Append, "o ut".into())
            ]
        );
        assert!(parse("a >\n").unwrap_err().msg.contains("falta o alvo"));
    }
}
