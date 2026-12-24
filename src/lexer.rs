//! Texto → tokens. Guarda, em cada pedaço de palavra, se ele estava entre aspas:
//! é essa informação que decide depois o que sofre expansão.

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Texto sem aspas: sujeito a `~` e globbing.
    Lit(String),
    /// Texto entre aspas ou escapado: sempre literal.
    Quoted(String),
    /// `$nome`. Entre aspas duplas, o valor não é separado em campos.
    Var { name: String, quoted: bool },
}

pub type Word = Vec<Part>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RedirOp {
    Read,
    Write,
    Append,
    Dup,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Word(Word),
    Redir(i32, RedirOp),
    Newline,
    Semi,
    Amp,
    AndIf,
    OrIf,
    Pipe,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub msg: String,
    pub pos: usize,
    /// Falta texto (aspas abertas, `|` no fim...): vale a pena ler mais uma linha.
    pub incomplete: bool,
}

impl ParseError {
    /// Mensagem com linha e coluna; `first_line` é a linha do arquivo em que `src` começa.
    pub fn render(&self, src: &str, first_line: usize) -> String {
        let before = &src[..self.pos.min(src.len())];
        let line = first_line + before.matches('\n').count();
        let col = before.chars().rev().take_while(|&c| c != '\n').count() + 1;
        format!("erro de sintaxe na linha {line}, coluna {col}: {}", self.msg)
    }
}

pub fn error<T>(pos: usize, msg: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError { msg: msg.into(), pos, incomplete: false })
}

pub fn incomplete<T>(pos: usize, msg: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError { msg: msg.into(), pos, incomplete: true })
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, ParseError> {
    let mut lx = Lexer { src, pos: 0 };
    let mut toks = Vec::new();
    while let Some(t) = lx.next_token()? {
        toks.push(t);
    }
    Ok(toks)
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
}

impl Lexer<'_> {
    fn rest(&self) -> &str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, s: &str) -> bool {
        let ok = self.rest().starts_with(s);
        if ok {
            self.pos += s.len();
        }
        ok
    }

    fn next_token(&mut self) -> Result<Option<Token>, ParseError> {
        loop {
            if self.rest() == "\\\n" {
                return incomplete(self.pos, "linha termina em `\\`");
            } else if self.rest().starts_with("\r\n") {
                self.pos += 1; // arquivo com fim de linha do Windows
            } else if self.eat("\\\n") || self.eat(" ") || self.eat("\t") {
            } else if self.peek() == Some('#') {
                while self.peek().is_some_and(|c| c != '\n') {
                    self.bump();
                }
            } else {
                break;
            }
        }
        let start = self.pos;
        if self.peek().is_none() {
            return Ok(None);
        }
        let tok = match self.operator()? {
            Some(t) => t,
            None => Tok::Word(self.word()?),
        };
        Ok(Some(Token { tok, start, end: self.pos }))
    }

    fn operator(&mut self) -> Result<Option<Tok>, ParseError> {
        const UNSUPPORTED: [(&str, &str); 7] = [
            ("<<", "heredoc (<<) não é suportado"),
            ("<>", "redirecionamento <> não é suportado"),
            (">|", "redirecionamento >| não é suportado"),
            (";;", "`;;` inesperado: case não é suportado"),
            ("|&", "`|&` não é suportado: use 2>&1 |"),
            ("(", "subshell e funções `( )` não são suportados"),
            (")", "`)` inesperado"),
        ];
        // A ordem importa: operadores mais longos primeiro.
        let ops = [
            ("&&", Tok::AndIf),
            ("||", Tok::OrIf),
            ("\n", Tok::Newline),
            (";", Tok::Semi),
            ("&", Tok::Amp),
            ("|", Tok::Pipe),
        ];
        let digits = self.rest().chars().take_while(char::is_ascii_digit).count();
        let after = &self.rest()[digits..];
        let is_redir = after.starts_with(['<', '>']);
        for (s, msg) in UNSUPPORTED {
            if self.rest().starts_with(s) || is_redir && after.starts_with(s) {
                return error(self.pos, msg);
            }
        }
        if is_redir {
            let start = self.pos;
            let number = self.rest()[..digits].to_string();
            self.pos += digits;
            let (default_fd, op) = if self.eat("<&") {
                (0, RedirOp::Dup)
            } else if self.eat("<") {
                (0, RedirOp::Read)
            } else if self.eat(">>") {
                (1, RedirOp::Append)
            } else if self.eat(">&") {
                (1, RedirOp::Dup)
            } else {
                self.eat(">");
                (1, RedirOp::Write)
            };
            // Um só dígito, como no dash: os descritores a partir de 10 são do shell.
            let fd = match number.parse::<i32>() {
                _ if number.is_empty() => default_fd,
                Ok(n) if n <= 9 => n,
                _ => return error(start, format!("descritor inválido: {number} (use 0 a 9)")),
            };
            return Ok(Some(Tok::Redir(fd, op)));
        }
        for (s, t) in ops {
            if self.eat(s) {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }

    fn word(&mut self) -> Result<Word, ParseError> {
        let mut w = Word::new();
        while let Some(c) = self.peek() {
            let start = self.pos;
            match c {
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' | '(' | ')' => break,
                '\r' if self.rest().starts_with("\r\n") => break,
                '\'' => {
                    self.bump();
                    let Some(len) = self.rest().find('\'') else {
                        return incomplete(start, "aspas simples sem fechamento");
                    };
                    push_quoted(&mut w, &self.src[self.pos..self.pos + len]);
                    self.pos += len + 1;
                }
                '"' => {
                    self.bump();
                    self.double_quoted(&mut w, start)?;
                }
                '$' | '`' => self.dollar(&mut w, false)?,
                '\\' => {
                    self.bump();
                    match self.bump() {
                        Some('\n') if self.peek().is_none() => {
                            return incomplete(start, "linha termina em `\\`");
                        }
                        Some('\n') => {}
                        Some(c) => push_quoted(&mut w, c.encode_utf8(&mut [0; 4])),
                        None => return incomplete(start, "`\\` no fim da entrada"),
                    }
                }
                _ => {
                    self.bump();
                    push_lit(&mut w, c);
                }
            }
        }
        Ok(w)
    }

    fn double_quoted(&mut self, w: &mut Word, start: usize) -> Result<(), ParseError> {
        // Garante que "" gere um argumento vazio.
        push_quoted(w, "");
        loop {
            if matches!(self.peek(), Some('$' | '`')) {
                self.dollar(w, true)?;
                continue;
            }
            match self.bump() {
                None => return incomplete(start, "aspas duplas sem fechamento"),
                Some('"') => return Ok(()),
                // Dentro de aspas duplas, `\` só é especial antes destes caracteres.
                Some('\\') => match self.peek() {
                    Some('\n') => {
                        self.bump();
                    }
                    Some(c @ ('$' | '`' | '"' | '\\')) => {
                        self.bump();
                        push_quoted(w, c.encode_utf8(&mut [0; 4]));
                    }
                    _ => push_quoted(w, "\\"),
                },
                Some(c) => push_quoted(w, c.encode_utf8(&mut [0; 4])),
            }
        }
    }

    /// `$nome`, `${nome}`, `$?` etc. Um `$` solto é literal.
    fn dollar(&mut self, w: &mut Word, quoted: bool) -> Result<(), ParseError> {
        let start = self.pos;
        if self.bump() == Some('`') || self.peek() == Some('(') {
            return error(start, "substituição de comando e aritmética `$( )` não são suportadas");
        }
        let braced = self.eat("{");
        let len = match self.peek() {
            Some(c) if c == '_' || c.is_ascii_alphabetic() => {
                self.rest().chars().take_while(|&c| c == '_' || c.is_ascii_alphanumeric()).count()
            }
            // `$12` é `$1` seguido de 2; `${12}` é o parâmetro 12.
            Some('0'..='9') if braced => self.rest().chars().take_while(char::is_ascii_digit).count(),
            Some('0'..='9' | '?' | '$' | '!' | '#' | '@' | '*') => 1,
            None if braced => return incomplete(start, "`${` sem fechamento"),
            _ if braced => return error(start, "nome inválido em `${ }`"),
            _ if quoted => {
                push_quoted(w, "$");
                return Ok(());
            }
            _ => {
                push_lit(w, '$');
                return Ok(());
            }
        };
        let name = self.src[self.pos..self.pos + len].to_string();
        self.pos += len;
        if braced && !self.eat("}") {
            return match self.peek() {
                None => incomplete(start, "`${` sem fechamento"),
                Some(_) => error(start, "só `${nome}` é suportado, sem operadores como `:-`"),
            };
        }
        w.push(Part::Var { name, quoted });
        Ok(())
    }
}

fn push_lit(w: &mut Word, c: char) {
    match w.last_mut() {
        Some(Part::Lit(s)) => s.push(c),
        _ => w.push(Part::Lit(c.into())),
    }
}

fn push_quoted(w: &mut Word, text: &str) {
    match w.last_mut() {
        Some(Part::Quoted(s)) => s.push_str(text),
        _ => w.push(Part::Quoted(text.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(s: &str) -> Part {
        Part::Lit(s.into())
    }
    fn quo(s: &str) -> Part {
        Part::Quoted(s.into())
    }
    fn words(src: &str) -> Vec<Word> {
        tokenize(src)
            .unwrap()
            .into_iter()
            .filter_map(|t| if let Tok::Word(w) = t.tok { Some(w) } else { None })
            .collect()
    }

    #[test]
    fn aspas_e_escapes() {
        assert_eq!(words(r#"a'b c'"d e"f"#), [vec![lit("a"), quo("b cd e"), lit("f")]]);
        assert_eq!(words(r"a\ b"), [vec![lit("a"), quo(" "), lit("b")]]);
        assert_eq!(words(r#""\n \" \\ \$""#), [vec![quo(r#"\n " \ $"#)]]);
        assert_eq!(words(r"'\n'"), [vec![quo(r"\n")]]);
        assert_eq!(words("'' \"\""), [vec![quo("")], vec![quo("")]]);
    }

    #[test]
    fn comentario_so_no_inicio_da_palavra() {
        assert_eq!(words("a#b # c d"), [vec![lit("a#b")]]);
    }

    #[test]
    fn continuacao_de_linha() {
        assert_eq!(words("ab\\\ncd"), [vec![lit("abcd")]]);
        assert!(tokenize("ab \\\n").unwrap_err().incomplete);
        assert!(tokenize("ab\\\n").unwrap_err().incomplete);
    }

    #[test]
    fn operadores_e_descritores() {
        let toks: Vec<Tok> = tokenize("a 2>&1 b2>f&&").unwrap().into_iter().map(|t| t.tok).collect();
        assert_eq!(
            toks,
            [
                Tok::Word(vec![lit("a")]),
                Tok::Redir(2, RedirOp::Dup),
                Tok::Word(vec![lit("1")]),
                Tok::Word(vec![lit("b2")]),
                Tok::Redir(1, RedirOp::Write),
                Tok::Word(vec![lit("f")]),
                Tok::AndIf,
            ]
        );
    }

    #[test]
    fn variaveis() {
        let v = |n: &str, quoted| Part::Var { name: n.into(), quoted };
        assert_eq!(words("a$B-c"), [vec![lit("a"), v("B", false), lit("-c")]]);
        assert_eq!(words("\"x${B}y$?\""), [vec![quo("x"), v("B", true), quo("y"), v("?", true)]]);
        assert_eq!(words("$12 ${12}"), [vec![v("1", false), lit("2")], vec![v("12", false)]]);
        assert_eq!(
            words("$ '$B' \\$B \"$\""),
            [vec![lit("$")], vec![quo("$B")], vec![quo("$"), lit("B")], vec![quo("$")]]
        );
        for s in ["$(ls)", "`ls`", "${A:-b}", "${}", "\"$(ls)\""] {
            assert!(!tokenize(s).unwrap_err().incomplete, "{s}");
        }
    }

    #[test]
    fn erros_claros() {
        for s in ["'abc", "\"abc", "a\\"] {
            assert!(tokenize(s).unwrap_err().incomplete, "{s}");
        }
        let e = tokenize("echo a\necho (b)").unwrap_err();
        assert!(!e.incomplete);
        assert!(e.render("echo a\necho (b)", 1).contains("linha 2, coluna 6"));
        assert!(tokenize("a 99>b").unwrap_err().msg.contains("descritor inválido"));
    }
}
