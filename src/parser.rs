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
    /// Precedido por `!`: inverte o status.
    pub negated: bool,
    pub commands: Vec<Command>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Simple(Simple),
    Compound(Compound, Vec<Redirect>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Compound {
    /// Pares condição/corpo de `if` e `elif`, e o `else`.
    If {
        branches: Vec<(List, List)>,
        otherwise: Option<List>,
    },
    While {
        cond: List,
        body: List,
    },
    /// Sem `in`, percorre os parâmetros posicionais.
    For {
        var: String,
        words: Option<Vec<Word>>,
        body: List,
    },
}

const RESERVED: [&str; 10] = ["if", "then", "elif", "else", "fi", "for", "while", "do", "done", "!"];
const UNSUPPORTED: [&str; 6] = ["case", "esac", "until", "function", "{", "}"];
/// Limite de aninhamento: a descida é recursiva e a pilha é finita.
const MAX_DEPTH: usize = 100;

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
    let mut p = Parser { src, toks: tokenize(src)?, i: 0, depth: 0 };
    p.list(&[])
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    i: usize,
    depth: usize,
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

    /// Palavra reservada na posição atual. Entre aspas ela perde o significado.
    fn keyword(&self) -> Option<&'static str> {
        match self.peek() {
            Some(Tok::Word(w)) => match w.as_slice() {
                [Part::Lit(s)] => RESERVED.into_iter().chain(UNSUPPORTED).find(|k| k == s),
                _ => None,
            },
            _ => None,
        }
    }

    fn expect(&mut self, kw: &str) -> Result<(), ParseError> {
        if self.keyword() == Some(kw) {
            self.i += 1;
            return Ok(());
        }
        match self.peek() {
            None => incomplete(self.pos(), format!("falta `{kw}`")),
            Some(t) => error(self.pos(), format!("esperava `{kw}`, veio {}", describe(t))),
        }
    }

    /// Lê comandos até uma das palavras de `until` ou, se vazio, até o fim da entrada.
    fn list(&mut self, until: &[&str]) -> Result<List, ParseError> {
        let mut list = List::new();
        loop {
            self.skip_newlines();
            if self.peek().is_none() {
                return match until.last() {
                    None => Ok(list),
                    Some(kw) => incomplete(self.pos(), format!("falta `{kw}`")),
                };
            }
            if let Some(kw) = self.keyword().filter(|k| until.contains(k)) {
                if list.is_empty() {
                    return error(self.pos(), format!("falta um comando antes de `{kw}`"));
                }
                return Ok(list);
            }
            let mut item = self.and_or()?;
            item.background = self.eat(&Tok::Amp);
            let ended = item.background || self.eat(&Tok::Semi) || self.eat(&Tok::Newline);
            list.push(item);
            if !ended && self.peek().is_some() {
                return self.unexpected();
            }
        }
    }

    fn compound(&mut self, kw: &str) -> Result<Compound, ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return error(self.pos(), format!("mais de {MAX_DEPTH} níveis de aninhamento"));
        }
        self.i += 1;
        let c = match kw {
            "if" => {
                let mut branches = Vec::new();
                let mut otherwise = None;
                loop {
                    let cond = self.list(&["then"])?;
                    self.expect("then")?;
                    let body = self.list(&["elif", "else", "fi"])?;
                    branches.push((cond, body));
                    if self.keyword() == Some("elif") {
                        self.i += 1;
                        continue;
                    }
                    if self.keyword() == Some("else") {
                        self.i += 1;
                        otherwise = Some(self.list(&["fi"])?);
                    }
                    break;
                }
                self.expect("fi")?;
                Compound::If { branches, otherwise }
            }
            "while" => {
                let cond = self.list(&["do"])?;
                Compound::While { cond, body: self.do_group()? }
            }
            _ => self.for_loop()?,
        };
        self.depth -= 1;
        Ok(c)
    }

    fn for_loop(&mut self) -> Result<Compound, ParseError> {
        let var = match self.peek() {
            Some(Tok::Word(w)) if matches!(w.as_slice(), [Part::Lit(s)] if is_name(s)) => plain(w),
            None => return self.unexpected(),
            _ => return error(self.pos(), "`for` precisa de um nome de variável"),
        };
        self.i += 1;
        let before = self.i;
        self.skip_newlines();
        let mut words = None;
        if matches!(self.peek(), Some(Tok::Word(w)) if *w == [Part::Lit("in".into())]) {
            self.i += 1;
            let list = words.insert(Vec::new());
            while let Some(Tok::Word(w)) = self.toks.get(self.i).map(|t| &t.tok) {
                list.push(w.clone());
                self.i += 1;
            }
            if !self.eat(&Tok::Semi) && !self.eat(&Tok::Newline) {
                return self.unexpected();
            }
        } else if before == self.i {
            self.eat(&Tok::Semi);
        }
        self.skip_newlines();
        Ok(Compound::For { var, words, body: self.do_group()? })
    }

    fn do_group(&mut self) -> Result<List, ParseError> {
        self.expect("do")?;
        let body = self.list(&["done"])?;
        self.expect("done")?;
        Ok(body)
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
        let mut negated = false;
        while self.keyword() == Some("!") {
            self.i += 1;
            negated = !negated;
        }
        let mut commands = vec![self.command()?];
        while self.eat(&Tok::Pipe) {
            self.skip_newlines(); // `a |` pode continuar na linha seguinte
            commands.push(self.command()?);
        }
        Ok(Pipeline { negated, commands, text: self.text_since(start) })
    }

    fn command(&mut self) -> Result<Command, ParseError> {
        match self.keyword() {
            Some(kw @ ("if" | "for" | "while")) => {
                let c = self.compound(kw)?;
                let mut redirects = Vec::new();
                while matches!(self.peek(), Some(Tok::Redir(..))) {
                    redirects.push(self.redirect()?);
                }
                return Ok(Command::Compound(c, redirects));
            }
            Some(kw) if UNSUPPORTED.contains(&kw) => {
                return error(self.pos(), format!("`{kw}` não é suportado"));
            }
            Some(_) => return self.unexpected(),
            None => {}
        }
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
        parse(src)
            .unwrap()
            .into_iter()
            .flat_map(|a| a.first.commands)
            .filter_map(|c| if let Command::Simple(s) = c { Some(s) } else { None })
            .collect()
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

    #[test]
    fn estruturas() {
        let one = |src: &str| match parse(src).unwrap().remove(0).first.commands.remove(0) {
            Command::Compound(c, r) => (c, r.len()),
            c => panic!("{c:?}"),
        };
        let (c, r) = one("if a; then b; elif c\nthen d\nelse e; fi >f 2>&1");
        assert!(
            matches!(c, Compound::If { ref branches, otherwise: Some(_) } if branches.len() == 2) && r == 2
        );
        assert!(matches!(one("while a; b; do c; done").0, Compound::While { cond, .. } if cond.len() == 2));
        for (src, n) in [
            ("for x in 1 2; do a; done", Some(2)),
            ("for x in; do a; done", Some(0)),
            ("for x\ndo a; done", None),
            ("for x; do a; done", None),
        ] {
            assert!(
                matches!(one(src).0, Compound::For { words, .. } if words.as_ref().map(Vec::len) == n),
                "{src}"
            );
        }
    }

    #[test]
    fn reservadas_so_em_posicao_de_comando() {
        assert_eq!(simple("echo if fi done").len(), 1);
        assert_eq!(simple("'if' x").len(), 1);
        assert!(parse("! a | b").unwrap()[0].first.negated);
    }

    #[test]
    fn estrutura_incompleta_ou_errada() {
        for s in [
            "if a",
            "if a; then",
            "if a; then b",
            "while a; do b\n",
            "for x in a b",
            "for",
            "if a; then b; else",
        ] {
            assert!(parse(s).unwrap_err().incomplete, "{s}");
        }
        for s in [
            "fi",
            "if ; then a; fi",
            "if a; then fi",
            "for 1 in a; do b; done",
            "while a; done",
            "if a; then b; fi c",
            "case x in",
            "{ a; }",
        ] {
            assert!(!parse(s).unwrap_err().incomplete, "{s}");
        }
        assert!(parse(&"if ".repeat(100_000)).unwrap_err().msg.contains("aninhamento"));
    }

    /// Entrada aleatória pode dar erro, mas nunca pânico.
    #[test]
    fn entrada_aleatoria_nao_causa_panico() {
        const BITS: [&str; 30] = [
            "if", "then", "fi", "for", "in", "do", "done", "while", "!", " ", " ", ";", "\n", "&", "&&",
            "||", "|", ">", "2>&1", "<", "'", "\"", "\\", "$", "${", "}", "ç", "x=", "#", "\r\n",
        ];
        let mut seed = 42u64;
        for _ in 0..50_000 {
            let mut s = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                s += BITS[(seed >> 33) as usize % BITS.len()];
            }
            if let Err(e) = parse(&s) {
                e.render(&s, 1);
            }
        }
    }
}
