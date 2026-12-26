//! Rope persistente: árvore AVL cujas folhas guardam até `MAX_LEAF` bytes de UTF-8.
//!
//! Clonar é O(1) (os nós são compartilhados por `Arc`); editar é O(log n).

use std::fmt;
use std::ops::{Add, Range};
use std::sync::Arc;

pub(crate) const MAX_LEAF: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextError {
    /// Posição além do fim do texto (ou da linha), ou intervalo invertido.
    OutOfBounds { index: usize, len: usize },
    /// Posição no meio de um codepoint UTF-8 ou de um par substituto UTF-16.
    NotCharBoundary { index: usize },
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfBounds { index, len } => {
                write!(f, "posição {index} fora do texto (tamanho {len})")
            }
            Self::NotCharBoundary { index } => {
                write!(f, "posição {index} está no meio de um caractere")
            }
        }
    }
}

impl std::error::Error for TextError {}

/// Linha e coluna em base 0; a coluna conta caracteres Unicode desde o início da linha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Point {
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Metrics {
    bytes: usize,
    chars: usize,
    utf16: usize,
    newlines: usize,
}

impl Metrics {
    fn of(text: &str) -> Self {
        let mut m = Self {
            bytes: text.len(),
            ..Self::default()
        };
        for b in text.bytes() {
            // Todo byte que não é de continuação inicia um caractere; os de 4 bytes
            // ocupam duas unidades UTF-16.
            let starts = usize::from(b & 0xC0 != 0x80);
            m.chars += starts;
            m.utf16 += starts + usize::from(b >= 0xF0);
            m.newlines += usize::from(b == b'\n');
        }
        m
    }
}

impl Add for Metrics {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            bytes: self.bytes + o.bytes,
            chars: self.chars + o.chars,
            utf16: self.utf16 + o.utf16,
            newlines: self.newlines + o.newlines,
        }
    }
}

type Link = Arc<Node>;

#[derive(Debug, Clone)]
enum Node {
    Leaf {
        text: String,
        metrics: Metrics,
    },
    Branch {
        left: Link,
        right: Link,
        metrics: Metrics,
        height: u8,
    },
}

impl Node {
    fn metrics(&self) -> Metrics {
        match self {
            Self::Leaf { metrics, .. } | Self::Branch { metrics, .. } => *metrics,
        }
    }

    fn len(&self) -> usize {
        self.metrics().bytes
    }

    fn height(&self) -> u8 {
        match self {
            Self::Leaf { .. } => 0,
            Self::Branch { height, .. } => *height,
        }
    }

    fn edge_leaf(&self, last: bool) -> &str {
        let mut node = self;
        loop {
            match node {
                Self::Leaf { text, .. } => return text,
                Self::Branch { left, right, .. } => node = if last { right } else { left },
            }
        }
    }
}

fn leaf(text: String) -> Link {
    let metrics = Metrics::of(&text);
    Arc::new(Node::Leaf { text, metrics })
}

fn branch(left: Link, right: Link) -> Link {
    Arc::new(Node::Branch {
        metrics: left.metrics() + right.metrics(),
        height: 1 + left.height().max(right.height()),
        left,
        right,
    })
}

/// Cria um ramo cujos filhos diferem em até 2 de altura, com rotação AVL se preciso.
fn balance(left: Link, right: Link) -> Link {
    let (hl, hr) = (left.height(), right.height());
    if hl > hr + 1 {
        if let Node::Branch {
            left: a, right: b, ..
        } = &*left
        {
            if a.height() >= b.height() {
                return branch(a.clone(), branch(b.clone(), right));
            }
            if let Node::Branch {
                left: b1,
                right: b2,
                ..
            } = &**b
            {
                return branch(branch(a.clone(), b1.clone()), branch(b2.clone(), right));
            }
        }
    } else if hr > hl + 1 {
        if let Node::Branch {
            left: a, right: b, ..
        } = &*right
        {
            if b.height() >= a.height() {
                return branch(branch(left, a.clone()), b.clone());
            }
            if let Node::Branch {
                left: a1,
                right: a2,
                ..
            } = &**a
            {
                return branch(branch(left, a1.clone()), branch(a2.clone(), b.clone()));
            }
        }
    }
    branch(left, right)
}

/// Une duas árvores balanceadas de alturas quaisquer, sem mexer nas folhas.
fn join(left: Link, right: Link) -> Link {
    if left.len() == 0 {
        return right;
    }
    if right.len() == 0 {
        return left;
    }
    if left.height() > right.height() + 1 {
        if let Node::Branch {
            left: a, right: b, ..
        } = &*left
        {
            return balance(a.clone(), join(b.clone(), right));
        }
    } else if right.height() > left.height() + 1 {
        if let Node::Branch {
            left: a, right: b, ..
        } = &*right
        {
            return balance(join(left, a.clone()), b.clone());
        }
    }
    branch(left, right)
}

fn pop_last_leaf(node: &Link) -> (Link, Link) {
    match &**node {
        Node::Leaf { .. } => (leaf(String::new()), node.clone()),
        Node::Branch { left, right, .. } => {
            let (rest, last) = pop_last_leaf(right);
            (join(left.clone(), rest), last)
        }
    }
}

fn prepend_to_first_leaf(node: &Link, prefix: &str) -> Link {
    match &**node {
        Node::Leaf { text, .. } => leaf([prefix, text].concat()),
        Node::Branch { left, right, .. } => {
            branch(prepend_to_first_leaf(left, prefix), right.clone())
        }
    }
}

/// Une duas árvores e funde as folhas da emenda se couberem em uma, o que mantém a
/// invariante "folhas vizinhas somam mais de `MAX_LEAF`".
fn concat(left: Link, right: Link) -> Link {
    if left.len() == 0 {
        return right;
    }
    if right.len() == 0 {
        return left;
    }
    if left.edge_leaf(true).len() + right.edge_leaf(false).len() <= MAX_LEAF {
        let (rest, last) = pop_last_leaf(&left);
        return join(rest, prepend_to_first_leaf(&right, last.edge_leaf(true)));
    }
    join(left, right)
}

fn split(node: &Link, at: usize) -> (Link, Link) {
    if at == 0 {
        return (leaf(String::new()), node.clone());
    }
    if at == node.len() {
        return (node.clone(), leaf(String::new()));
    }
    match &**node {
        Node::Leaf { text, .. } => {
            let (a, b) = text.split_at(at);
            (leaf(a.to_owned()), leaf(b.to_owned()))
        }
        Node::Branch { left, right, .. } => {
            let mid = left.len();
            if at < mid {
                let (a, b) = split(left, at);
                (a, concat(b, right.clone()))
            } else {
                let (a, b) = split(right, at - mid);
                (concat(left.clone(), a), b)
            }
        }
    }
}

fn build(text: &str) -> Link {
    if text.len() <= MAX_LEAF {
        return leaf(text.to_owned());
    }
    // Corta em múltiplos de MAX_LEAF para que as folhas fiquem cheias.
    let mut mid = (text.len() / 2).next_multiple_of(MAX_LEAF);
    if mid >= text.len() {
        mid = MAX_LEAF;
    }
    while !text.is_char_boundary(mid) {
        mid -= 1;
    }
    concat(build(&text[..mid]), build(&text[mid..]))
}

/// Insere no lugar se a folha de destino comportar; devolve `false` sem alterar nada senão.
fn insert_in_leaf(node: &mut Link, at: usize, new: &str, added: Metrics) -> bool {
    if !leaf_has_room(node, at, new.len()) {
        return false;
    }
    let mut node = node;
    let mut at = at;
    loop {
        match Arc::make_mut(node) {
            Node::Leaf { text, metrics } => {
                text.insert_str(at, new);
                *metrics = *metrics + added;
                return true;
            }
            Node::Branch {
                left,
                right,
                metrics,
                ..
            } => {
                *metrics = *metrics + added;
                if at <= left.len() {
                    node = left;
                } else {
                    at -= left.len();
                    node = right;
                }
            }
        }
    }
}

fn leaf_has_room(mut node: &Link, mut at: usize, extra: usize) -> bool {
    loop {
        match &**node {
            Node::Leaf { text, .. } => return text.len() + extra <= MAX_LEAF,
            Node::Branch { left, right, .. } => {
                if at <= left.len() {
                    node = left;
                } else {
                    at -= left.len();
                    node = right;
                }
            }
        }
    }
}

/// Texto editável. `clone` é barato e gera um instantâneo independente.
#[derive(Debug, Clone)]
pub struct Rope {
    root: Link,
}

impl Default for Rope {
    fn default() -> Self {
        Self::from("")
    }
}

impl From<&str> for Rope {
    fn from(text: &str) -> Self {
        Self { root: build(text) }
    }
}

impl fmt::Display for Rope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.chunks().try_for_each(|c| f.write_str(c))
    }
}

impl Rope {
    pub fn len_bytes(&self) -> usize {
        self.root.metrics().bytes
    }

    pub fn len_chars(&self) -> usize {
        self.root.metrics().chars
    }

    pub fn len_utf16(&self) -> usize {
        self.root.metrics().utf16
    }

    /// Quantidade de linhas; é sempre ao menos 1.
    pub fn len_lines(&self) -> usize {
        self.root.metrics().newlines + 1
    }

    pub fn is_empty(&self) -> bool {
        self.len_bytes() == 0
    }

    /// Folha que contém `byte` e o offset em que ela começa. No limite entre duas folhas,
    /// devolve a da direita.
    pub(crate) fn chunk_at(&self, byte: usize) -> (&str, usize) {
        let mut node = &self.root;
        let mut start = 0;
        loop {
            match &**node {
                Node::Leaf { text, .. } => return (text, start),
                Node::Branch { left, right, .. } => {
                    if byte < start + left.len() {
                        node = left;
                    } else {
                        start += left.len();
                        node = right;
                    }
                }
            }
        }
    }

    pub fn is_char_boundary(&self, byte: usize) -> bool {
        let (text, start) = self.chunk_at(byte);
        byte >= start && text.is_char_boundary(byte - start)
    }

    fn check(&self, byte: usize) -> Result<(), TextError> {
        let len = self.len_bytes();
        if byte > len {
            Err(TextError::OutOfBounds { index: byte, len })
        } else if !self.is_char_boundary(byte) {
            Err(TextError::NotCharBoundary { index: byte })
        } else {
            Ok(())
        }
    }

    fn check_range(&self, range: &Range<usize>) -> Result<(), TextError> {
        self.check(range.end)?;
        if range.start > range.end {
            return Err(TextError::OutOfBounds {
                index: range.start,
                len: range.end,
            });
        }
        self.check(range.start)
    }

    pub fn insert(&mut self, at: usize, text: &str) -> Result<(), TextError> {
        self.check(at)?;
        if text.is_empty() || insert_in_leaf(&mut self.root, at, text, Metrics::of(text)) {
            return Ok(());
        }
        let (a, b) = split(&self.root, at);
        self.root = concat(concat(a, build(text)), b);
        Ok(())
    }

    pub fn delete(&mut self, range: Range<usize>) -> Result<(), TextError> {
        self.check_range(&range)?;
        if range.is_empty() {
            return Ok(());
        }
        let (rest, tail) = split(&self.root, range.end);
        let (head, _) = split(&rest, range.start);
        self.root = concat(head, tail);
        Ok(())
    }

    pub fn slice(&self, range: Range<usize>) -> Result<String, TextError> {
        self.check_range(&range)?;
        let mut out = String::with_capacity(range.len());
        for chunk in self.chunks_from(range.start) {
            let left = range.len() - out.len();
            if chunk.len() >= left {
                out.push_str(&chunk[..left]);
                break;
            }
            out.push_str(chunk);
        }
        Ok(out)
    }

    /// Desce até a folha em que `pick(métrica acumulada)` alcança `target`.
    /// Devolve as métricas antes da folha e o texto dela.
    fn seek(&self, target: usize, pick: fn(&Metrics) -> usize) -> (Metrics, &str) {
        let mut before = Metrics::default();
        let mut node = &self.root;
        loop {
            match &**node {
                Node::Leaf { text, .. } => return (before, text),
                Node::Branch { left, right, .. } => {
                    let through_left = before + left.metrics();
                    if target <= pick(&through_left) {
                        node = left;
                    } else {
                        before = through_left;
                        node = right;
                    }
                }
            }
        }
    }

    fn metrics_before(&self, byte: usize) -> Result<Metrics, TextError> {
        self.check(byte)?;
        let (before, text) = self.seek(byte, |m| m.bytes);
        Ok(before + Metrics::of(&text[..byte - before.bytes]))
    }

    pub fn byte_to_char(&self, byte: usize) -> Result<usize, TextError> {
        Ok(self.metrics_before(byte)?.chars)
    }

    pub fn byte_to_utf16(&self, byte: usize) -> Result<usize, TextError> {
        Ok(self.metrics_before(byte)?.utf16)
    }

    pub fn byte_to_line(&self, byte: usize) -> Result<usize, TextError> {
        Ok(self.metrics_before(byte)?.newlines)
    }

    pub fn char_to_byte(&self, index: usize) -> Result<usize, TextError> {
        let len = self.len_chars();
        if index > len {
            return Err(TextError::OutOfBounds { index, len });
        }
        let (before, text) = self.seek(index, |m| m.chars);
        let offset = text
            .char_indices()
            .nth(index - before.chars)
            .map_or(text.len(), |(i, _)| i);
        Ok(before.bytes + offset)
    }

    pub fn utf16_to_byte(&self, index: usize) -> Result<usize, TextError> {
        let len = self.len_utf16();
        if index > len {
            return Err(TextError::OutOfBounds { index, len });
        }
        let (before, text) = self.seek(index, |m| m.utf16);
        let mut units = before.utf16;
        for (offset, c) in text.char_indices() {
            if units == index {
                return Ok(before.bytes + offset);
            }
            units += c.len_utf16();
            if units > index {
                return Err(TextError::NotCharBoundary { index });
            }
        }
        Ok(before.bytes + text.len())
    }

    /// Offset do primeiro byte da linha.
    pub fn line_to_byte(&self, line: usize) -> Result<usize, TextError> {
        let len = self.len_lines();
        if line >= len {
            return Err(TextError::OutOfBounds { index: line, len });
        }
        if line == 0 {
            return Ok(0);
        }
        let (before, text) = self.seek(line, |m| m.newlines);
        let offset = text
            .match_indices('\n')
            .nth(line - before.newlines - 1)
            .map_or(text.len(), |(i, _)| i + 1);
        Ok(before.bytes + offset)
    }

    /// Bytes da linha, sem o `\n` final.
    pub fn line_range(&self, line: usize) -> Result<Range<usize>, TextError> {
        let start = self.line_to_byte(line)?;
        let end = if line + 1 < self.len_lines() {
            self.line_to_byte(line + 1)? - 1
        } else {
            self.len_bytes()
        };
        Ok(start..end)
    }

    /// Texto da linha, sem o `\n` final.
    pub fn line(&self, line: usize) -> Result<String, TextError> {
        self.slice(self.line_range(line)?)
    }

    pub fn byte_to_point(&self, byte: usize) -> Result<Point, TextError> {
        let m = self.metrics_before(byte)?;
        let line_start = self.line_to_byte(m.newlines)?;
        Ok(Point {
            line: m.newlines,
            col: m.chars - self.byte_to_char(line_start)?,
        })
    }

    pub fn point_to_byte(&self, point: Point) -> Result<usize, TextError> {
        let range = self.line_range(point.line)?;
        let first = self.byte_to_char(range.start)?;
        let len = self.byte_to_char(range.end)? - first;
        if point.col > len {
            return Err(TextError::OutOfBounds {
                index: point.col,
                len,
            });
        }
        self.char_to_byte(first + point.col)
    }

    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.chunks_from(0)
    }

    /// Pedaços do texto de `byte` até o fim. `byte` deve ser limite de caractere.
    pub(crate) fn chunks_from(&self, byte: usize) -> impl Iterator<Item = &str> {
        let mut stack = vec![&*self.root];
        let mut skip = byte;
        std::iter::from_fn(move || loop {
            match stack.pop()? {
                node if skip >= node.len() => skip -= node.len(),
                Node::Leaf { text, .. } => return Some(&text[std::mem::take(&mut skip)..]),
                Node::Branch { left, right, .. } => stack.extend([&**right, &**left]),
            }
        })
    }

    /// Pedaços do texto antes de `byte`, do mais próximo ao mais distante.
    pub(crate) fn chunks_before(&self, byte: usize) -> impl Iterator<Item = &str> {
        let mut stack = vec![&*self.root];
        let mut skip = self.len_bytes().saturating_sub(byte);
        std::iter::from_fn(move || loop {
            match stack.pop()? {
                node if skip >= node.len() => skip -= node.len(),
                Node::Leaf { text, .. } => {
                    return Some(&text[..text.len() - std::mem::take(&mut skip)])
                }
                Node::Branch { left, right, .. } => stack.extend([&**left, &**right]),
            }
        })
    }

    pub(crate) fn chars_from(&self, byte: usize) -> impl Iterator<Item = char> + '_ {
        self.chunks_from(byte).flat_map(str::chars)
    }

    pub(crate) fn chars_before(&self, byte: usize) -> impl Iterator<Item = char> + '_ {
        self.chunks_before(byte).flat_map(|c| c.chars().rev())
    }

    /// Itera as linhas (sem `\n`) em O(n) no total.
    pub fn lines(&self) -> Lines<'_> {
        Lines {
            chunks: Box::new(self.chunks()),
            rest: "",
            done: false,
        }
    }

    /// Confere as invariantes da SPEC §1. Usado pelos testes de propriedade.
    pub fn check_invariants(&self) -> Result<(), String> {
        fn walk(node: &Node, leaves: &mut Vec<usize>) -> Result<(), String> {
            match node {
                Node::Leaf { text, metrics } => {
                    if *metrics != Metrics::of(text) {
                        return Err(format!("métricas erradas na folha {text:?}"));
                    }
                    leaves.push(text.len());
                }
                Node::Branch {
                    left,
                    right,
                    metrics,
                    height,
                } => {
                    if left.height().abs_diff(right.height()) > 1 {
                        return Err("árvore desbalanceada".into());
                    }
                    if *height != 1 + left.height().max(right.height()) {
                        return Err("altura errada".into());
                    }
                    if *metrics != left.metrics() + right.metrics() {
                        return Err("métricas erradas no ramo".into());
                    }
                    walk(left, leaves)?;
                    walk(right, leaves)?;
                }
            }
            Ok(())
        }
        let mut leaves = Vec::new();
        walk(&self.root, &mut leaves)?;
        if leaves.iter().any(|&n| n > MAX_LEAF) || (leaves.len() > 1 && leaves.contains(&0)) {
            return Err(format!("tamanho de folha inválido: {leaves:?}"));
        }
        if leaves.windows(2).any(|w| w[0] + w[1] <= MAX_LEAF) {
            return Err(format!(
                "folhas vizinhas deveriam estar fundidas: {leaves:?}"
            ));
        }
        Ok(())
    }
}

/// Iterador criado por [`Rope::lines`].
pub struct Lines<'a> {
    chunks: Box<dyn Iterator<Item = &'a str> + 'a>,
    rest: &'a str,
    done: bool,
}

impl Iterator for Lines<'_> {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        if self.done {
            return None;
        }
        let mut line = String::new();
        loop {
            if let Some((head, tail)) = self.rest.split_once('\n') {
                line.push_str(head);
                self.rest = tail;
                return Some(line);
            }
            line.push_str(self.rest);
            match self.chunks.next() {
                Some(chunk) => self.rest = chunk,
                None => {
                    self.done = true;
                    return Some(line);
                }
            }
        }
    }
}
