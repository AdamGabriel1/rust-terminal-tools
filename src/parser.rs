//! Tokens → AST, por descida recursiva.

use crate::lexer::{ParseError, Part, RedirOp, Tok, Token, Word, error, incomplete, tokenize};
use crate::shell::is_name;

/// Comandos separados por `;` ou nova linha.
pub type List = Vec<AndOr>;

/// `a && b || c`: precedência igual, associativa à esquerda.
#[derive(Debug, Clone, PartialEq)]
pub struct AndOr {
    pub first: Pipeline,
    pub rest: Vec<(Connector, Pipeline)>,
    /// Terminado por `&`.
    pub background: bool,
    /// Texto original, mostrado por `jobs`.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Connector {
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub commands: Vec<Command>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Simple(Simple),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Simple {
    pub assigns: Vec<(String, Word)>,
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
    let mut p = Parser { src, toks: tokenize(src)?, i: 0 };
    let mut list = List::new();
    loop {
        p.skip_newlines();
        if p.peek().is_none() {
            return Ok(list);
        }
        let mut item = p.and_or()?;
        item.background = p.eat(&Tok::Amp);
        let ended = item.background || p.eat(&Tok::Semi);
        list.push(item);
        if !ended && !matches!(p.peek(), None | Some(Tok::Newline)) {
            return p.unexpected();
        }
    }
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|t| &t.tok)
    }

    fn pos(&self) -> usize {
        self.toks.get(self.i).map_or(self.src.len(), |t| t.start)
    }

    /// Texto de `start` até o último token consumido, em uma linha.
    fn text_since(&self, start: usize) -> String {
        let end = self.i.checked_sub(1).map_or(start, |i| self.toks[i].end);
        self.src[start..end.max(start)].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn unexpected<T>(&self) -> Result<T, ParseError> {
        match self.peek() {
            None => incomplete(self.src.len(), "fim inesperado da entrada"),
            Some(t) => error(self.pos(), format!("{} inesperado", describe(t))),
        }
    }

    fn skip_newlines(&mut self) {
        while self.eat(&Tok::Newline) {}
    }

    fn eat(&mut self, t: &Tok) -> bool {
        let ok = self.peek() == Some(t);
        self.i += ok as usize;
        ok
    }

    fn and_or(&mut self) -> Result<AndOr, ParseError> {
        let start = self.pos();
        let first = self.pipeline()?;
        let mut rest = Vec::new();
        loop {
            let op = if self.eat(&Tok::AndIf) {
                Connector::And
            } else if self.eat(&Tok::OrIf) {
                Connector::Or
            } else {
                return Ok(AndOr { first, rest, background: false, text: self.text_since(start) });
            };
            self.skip_newlines();
            rest.push((op, self.pipeline()?));
        }
    }

    fn pipeline(&mut self) -> Result<Pipeline, ParseError> {
        let start = self.pos();
        let mut commands = vec![self.command()?];
        while self.eat(&Tok::Pipe) {
            self.skip_newlines(); // `a |` pode continuar na linha seguinte
            commands.push(self.command()?);
        }
        Ok(Pipeline { commands, text: self.text_since(start) })
    }

    fn command(&mut self) -> Result<Command, ParseError> {
        let mut cmd = Simple::default();
        loop {
            match self.peek() {
                Some(Tok::Word(w)) => {
                    match as_assignment(w).filter(|_| cmd.words.is_empty()) {
                        Some(a) => cmd.assigns.push(a),
                        None => cmd.words.push(w.clone()),
                    }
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

/// `NOME=valor`, com o `NOME=` fora de aspas.
pub fn as_assignment(w: &Word) -> Option<(String, Word)> {
    let Some(Part::Lit(first)) = w.first() else { return None };
    let (name, rest) = first.split_once('=').filter(|(n, _)| is_name(n))?;
    let mut value = w.clone();
    value[0] = Part::Lit(rest.into());
    if rest.is_empty() {
        value.remove(0);
    }
    Some((name.into(), value))
}

/// Texto aproximado da palavra, para mensagens.
pub fn plain(w: &Word) -> String {
    w.iter()
        .map(|p| match p {
            Part::Lit(s) | Part::Quoted(s) => s.clone(),
            Part::Var { name, .. } => format!("${name}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple(src: &str) -> Vec<Simple> {
        parse(src).unwrap().into_iter().flat_map(|a| a.first.commands).map(|Command::Simple(s)| s).collect()
    }

    #[test]
    fn um_comando_por_linha() {
        let l = simple("a b\n\n c 'd e'\n");
        let words: Vec<_> = l[1].words.iter().map(plain).collect();
        assert_eq!((l.len(), words), (2, vec!["c".to_string(), "d e".into()]));
    }

    #[test]
    fn atribuicoes_so_antes_do_comando() {
        let c = &simple("A=1 B='x y'$C cmd D=2 1x=3")[0];
        let names: Vec<_> = c.assigns.iter().map(|(n, v)| (n.as_str(), plain(v))).collect();
        assert_eq!(names, [("A", "1".into()), ("B", "x y$C".into())]);
        assert_eq!(c.words.len(), 3);
        assert_eq!(simple("'A'=1 A\\=1")[0].assigns.len(), 0);
    }

    #[test]
    fn operadores_logicos() {
        let l = parse("a && b || c; d;\ne &&\n\n f").unwrap();
        let ops: Vec<Vec<_>> = l.iter().map(|a| a.rest.iter().map(|r| r.0).collect()).collect();
        assert_eq!(ops, [vec![Connector::And, Connector::Or], vec![], vec![Connector::And]]);
        assert!(parse("a &&\n").unwrap_err().incomplete);
        for s in ["; a", "a ; ; b", "&& a", "a && ; b", "a || && b"] {
            assert!(!parse(s).unwrap_err().incomplete, "{s}");
        }
    }

    #[test]
    fn segundo_plano_e_texto() {
        let l = parse("a  | b & c && d &\ne").unwrap();
        let got: Vec<_> = l.iter().map(|a| (a.background, a.text.as_str())).collect();
        assert_eq!(got, [(true, "a | b"), (true, "c && d"), (false, "e")]);
        assert!(!parse("& a").unwrap_err().incomplete && parse("a & ; b").is_err());
    }

    #[test]
    fn pipes() {
        assert_eq!(parse("a | b |\n\n c\nd").unwrap()[0].first.commands.len(), 3);
        assert!(parse("a |").unwrap_err().incomplete);
        assert!(!parse("| a").unwrap_err().incomplete);
        assert!(!parse("a | | b").unwrap_err().incomplete);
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
