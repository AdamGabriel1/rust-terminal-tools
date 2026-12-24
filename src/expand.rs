//! Expansões POSIX, na ordem: `~`, variáveis, separação em campos e globbing.

use std::fs;

use crate::lexer::{Part, Word};
use crate::shell::Shell;

/// Caractere e se ele pode agir como curinga (`false` = veio de aspas).
type Field = Vec<(char, bool)>;

impl Shell {
    pub fn expand_words(&self, words: &[Word]) -> Vec<String> {
        words.iter().flat_map(|w| self.expand_word(w)).collect()
    }

    /// Uma palavra pode virar zero, um ou vários argumentos.
    pub fn expand_word(&self, word: &Word) -> Vec<String> {
        // "$@" sem parâmetros não gera nem um argumento vazio.
        if let [Part::Quoted(q), Part::Var { name, quoted: true }] = word.as_slice()
            && (q.is_empty() && name == "@" && self.params.len() <= 1)
        {
            return vec![];
        }
        let mut fields: Vec<Field> = Vec::new();
        let mut cur: Option<Field> = None;
        for (i, part) in word.iter().enumerate() {
            match part {
                Part::Lit(s) => {
                    let mut rest = s.as_str();
                    let f = cur.get_or_insert_default();
                    if i == 0
                        && let Some((home, r)) = self.tilde(s, word.len() == 1)
                    {
                        f.extend(home.chars().map(|c| (c, false)));
                        rest = r;
                    }
                    f.extend(rest.chars().map(|c| (c, true)));
                }
                Part::Quoted(s) => cur.get_or_insert_default().extend(s.chars().map(|c| (c, false))),
                Part::Var { name, quoted: true } if name == "@" => {
                    for (n, p) in self.params.iter().skip(1).enumerate() {
                        if n > 0 {
                            fields.extend(cur.take());
                        }
                        cur.get_or_insert_default().extend(p.chars().map(|c| (c, false)));
                    }
                }
                Part::Var { name, quoted: true } => {
                    cur.get_or_insert_default().extend(self.value(name).chars().map(|c| (c, false)));
                }
                Part::Var { name, quoted: false } => {
                    // shortcut: separa só por espaço, tab e nova linha; ler $IFS quando houver `read`.
                    for c in self.value(name).chars() {
                        if matches!(c, ' ' | '\t' | '\n') {
                            fields.extend(cur.take());
                        } else {
                            cur.get_or_insert_default().push((c, true));
                        }
                    }
                }
            }
        }
        fields.extend(cur);
        fields.into_iter().flat_map(glob).collect()
    }

    /// Para atribuições e alvos de redirecionamento: sem separar em campos e sem globbing.
    pub fn expand_single(&self, word: &Word, assignment: bool) -> String {
        let mut out = String::new();
        for (i, part) in word.iter().enumerate() {
            match part {
                Part::Lit(s) => {
                    // Em atribuições, `~` também vale depois de `:` (PATH=~/bin:~/x).
                    let mut start = i == 0;
                    let last = i + 1 == word.len();
                    let mut pieces =
                        if assignment { s.split_inclusive(':') } else { s.split_inclusive('\0') }.peekable();
                    while let Some(piece) = pieces.next() {
                        let body = piece.strip_suffix(':').filter(|_| assignment).unwrap_or(piece);
                        let closed = last || pieces.peek().is_some() || body.len() < piece.len();
                        match self.tilde(body, closed).filter(|_| start) {
                            Some((home, rest)) => {
                                out += &home;
                                out += rest;
                                out += &piece[body.len()..];
                            }
                            None => out += piece,
                        }
                        start = true;
                    }
                }
                Part::Quoted(s) => out += s,
                Part::Var { name, .. } => out += &self.value(name),
            }
        }
        out
    }

    /// Valor de `$nome`; variável não definida é vazia.
    fn value(&self, name: &str) -> String {
        match name {
            "?" => self.status.to_string(),
            "$" => self.pid.to_string(),
            "!" => self.last_bg.map(|p| p.to_string()).unwrap_or_default(),
            "#" => (self.params.len() - 1).to_string(),
            "@" | "*" => self.params[1..].join(" "),
            _ => match name.parse::<usize>() {
                Ok(n) => self.params.get(n).cloned().unwrap_or_default(),
                Err(_) => self.get(name).unwrap_or_default().into(),
            },
        }
    }

    /// `~` ou `~usuario` no começo de `s`. Devolve o diretório e o resto. `closed` indica
    /// que a palavra acaba em `s`; em `~"x"` ou `~$x` não há expansão.
    fn tilde<'a>(&self, s: &'a str, closed: bool) -> Option<(String, &'a str)> {
        let after = s.strip_prefix('~')?;
        let (user, rest) = match after.find('/') {
            Some(i) => after.split_at(i),
            None if closed => (after, ""),
            None => return None,
        };
        let home = if user.is_empty() {
            self.get("HOME")?.to_string()
        } else {
            nix::unistd::User::from_name(user).ok()??.dir.to_str()?.to_string()
        };
        Some((home, rest))
    }
}

fn text(f: &[(char, bool)]) -> String {
    f.iter().map(|&(c, _)| c).collect()
}

fn has_meta(f: &[(char, bool)]) -> bool {
    f.iter().any(|&(c, active)| active && matches!(c, '*' | '?' | '['))
}

/// Sem correspondência, o padrão fica como está, como manda o POSIX.
fn glob(field: Field) -> Vec<String> {
    let mut out = Vec::new();
    if has_meta(&field) {
        let comps: Vec<_> = field.split(|&(c, _)| c == '/').collect();
        walk(String::new(), &comps, &mut out);
        out.sort();
    }
    if out.is_empty() { vec![text(&field)] } else { out }
}

fn walk(prefix: String, comps: &[&[(char, bool)]], out: &mut Vec<String>) {
    let Some((&pat, rest)) = comps.split_first() else {
        if fs::symlink_metadata(&prefix).is_ok() {
            out.push(prefix);
        }
        return;
    };
    let sep = if rest.is_empty() { "" } else { "/" };
    if !has_meta(pat) {
        return walk(prefix + &text(pat) + sep, rest, out);
    }
    let Ok(dir) = fs::read_dir(if prefix.is_empty() { "." } else { &prefix }) else {
        return;
    };
    for entry in dir.flatten() {
        // shortcut: nomes que não são UTF-8 ficam de fora; trocar String por OsString se fizer falta.
        let Ok(name) = entry.file_name().into_string() else { continue };
        // Arquivo oculto só casa com ponto explícito no padrão.
        if name.starts_with('.') && pat[0].0 != '.' {
            continue;
        }
        if matches(pat, &name.chars().collect::<Vec<_>>()) {
            let next = format!("{prefix}{name}{sep}");
            if rest.is_empty() || fs::metadata(&next).is_ok_and(|m| m.is_dir()) {
                walk(next, rest, out);
            }
        }
    }
}

/// Casa um componente de caminho. Guarda só o último `*` para retroceder, então o pior caso
/// é proporcional a padrão × nome, sem explosão exponencial.
fn matches(pat: &[(char, bool)], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        let step = match pat.get(p) {
            Some(('*', true)) => {
                star = Some((p, n));
                p += 1;
                continue;
            }
            Some(('?', true)) => Some(1),
            Some(('[', true)) => match bracket(&pat[p..], name[n]) {
                Some((true, len)) => Some(len),
                Some((false, _)) => None,
                None => (name[n] == '[').then_some(1),
            },
            Some(&(c, _)) => (c == name[n]).then_some(1),
            None => None,
        };
        match (step, star) {
            (Some(len), _) => {
                p += len;
                n += 1;
            }
            (None, Some((sp, sn))) => {
                star = Some((sp, sn + 1));
                p = sp + 1;
                n = sn + 1;
            }
            (None, None) => return false,
        }
    }
    pat[p..].iter().all(|&(c, active)| c == '*' && active)
}

/// Avalia `[...]` no início de `pat`: (casou, tamanho). `None` se não há `]`.
fn bracket(pat: &[(char, bool)], c: char) -> Option<(bool, usize)> {
    let negated = matches!(pat.get(1), Some(('!' | '^', true)));
    let first = 1 + negated as usize;
    let mut i = first;
    let mut found = false;
    loop {
        let &(lo, active) = pat.get(i)?;
        if lo == ']' && active && i > first {
            return Some((found != negated, i + 1));
        }
        match (pat.get(i + 1), pat.get(i + 2)) {
            (Some(('-', true)), Some(&(hi, a))) if !(hi == ']' && a) => {
                found |= (lo..=hi).contains(&c);
                i += 3;
            }
            _ => {
                found |= lo == c;
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pat: &str, name: &str) -> bool {
        let p: Field = pat.chars().map(|c| (c, true)).collect();
        matches(&p, &name.chars().collect::<Vec<_>>())
    }

    #[test]
    fn curingas() {
        assert!(m("*.rs", "main.rs") && !m("*.rs", "main.rsx"));
        assert!(m("a*b*c", "aXbYbZc") && m("*", "") && m("???", "ção"));
        assert!(m("[a-c]x", "bx") && !m("[!a-c]x", "bx") && m("[]a]", "]"));
        assert!(m("[a", "[a") && m("[a-]", "-") && !m("", "a"));
        // Com retrocesso ingênuo isto não terminaria.
        assert!(!m(&"a*".repeat(30), &"a".repeat(29)) && !m(&("a*".repeat(20) + "b"), &"a".repeat(200)));
    }

    #[test]
    fn curinga_entre_aspas_e_literal() {
        assert!(!matches(&[('*', false)], &['a']) && matches(&[('*', false)], &['*']));
    }

    #[test]
    fn expansao_de_palavras() {
        let mut sh = Shell::new();
        sh.set("V", " a  b ".into());
        sh.set("HOME", "/h".into());
        sh.params = ["rsh", "um", "do is"].map(String::from).into();
        let ex = |src: &str| {
            let toks = crate::lexer::tokenize(src).unwrap();
            toks.iter()
                .flat_map(
                    |t| if let crate::lexer::Tok::Word(w) = &t.tok { sh.expand_word(w) } else { vec![] },
                )
                .collect::<Vec<_>>()
        };
        assert_eq!(ex("$V"), ["a", "b"]);
        assert_eq!(ex("x$V'y'"), ["x", "a", "b", "y"]);
        assert_eq!(ex("\"$V\""), [" a  b "]);
        assert_eq!(ex("$NADA"), [""; 0]);
        assert_eq!(ex("\"$NADA\""), [""]);
        assert_eq!(ex("\"-$@-\""), ["-um", "do is-"]);
        assert_eq!(ex("$@"), ["um", "do", "is"]);
        assert_eq!(ex("\"$*\" $# $2 ${1}x"), ["um do is", "2", "do", "is", "umx"]);
        assert_eq!(ex("~ ~/x '~' \\~ a~ ~\"x\""), ["/h", "/h/x", "~", "~", "a~", "~x"]);
        sh.params.truncate(1);
        let w = vec![Part::Quoted("".into()), Part::Var { name: "@".into(), quoted: true }];
        assert_eq!(sh.expand_word(&w), [""; 0]);
    }
}
