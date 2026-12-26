//! Índice de notas e backlinks. O destino de um link é resolvido na consulta, então criar
//! ou remover uma nota nunca deixa resoluções antigas para trás.

use crate::{Link, ParsedDoc};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaseMode {
    #[default]
    Insensitive,
    Sensitive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved<'a> {
    pub path: &'a str,
    /// Havia mais de uma nota possível.
    pub ambiguous: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlink {
    pub source: String,
    pub title: String,
    pub link: Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved<'a> {
    pub source: &'a str,
    pub link: &'a Link,
}

#[derive(Debug, Default)]
pub struct Graph {
    case: CaseMode,
    notes: BTreeMap<String, Arc<ParsedDoc>>,
    /// Nome normalizado -> notas com esse nome, em qualquer pasta.
    by_name: BTreeMap<String, BTreeSet<String>>,
    /// Nome normalizado citado -> notas que o citam.
    cited_by: BTreeMap<String, BTreeSet<String>>,
}

fn without_extension(path: &str) -> &str {
    for ext in [".md", ".markdown"] {
        let cut = path.len().saturating_sub(ext.len());
        // `get` evita cortar um caractere multibyte ao meio.
        if cut > 0 && path.get(cut..).is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            return &path[..cut];
        }
    }
    path
}

pub fn is_note_path(path: &str) -> bool {
    without_extension(path).len() < path.len()
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Nome do arquivo sem pasta nem extensão.
pub fn stem(path: &str) -> &str {
    without_extension(file_name(path))
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Resolve `.` e `..`; `None` se sair da raiz.
fn clean(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

impl Graph {
    pub fn new(case: CaseMode) -> Self {
        Self {
            case,
            ..Self::default()
        }
    }

    fn normalize(&self, text: &str) -> String {
        if text.is_ascii() {
            return match self.case {
                CaseMode::Insensitive => text.to_ascii_lowercase(),
                CaseMode::Sensitive => text.to_owned(),
            };
        }
        let nfc: String = text.nfc().collect();
        match self.case {
            CaseMode::Insensitive => nfc.to_lowercase(),
            CaseMode::Sensitive => nfc,
        }
    }

    /// Nome normalizado citado por um link; `None` para `[[#seção]]`.
    fn cited_name(&self, target: &str) -> Option<String> {
        let target = target.replace('\\', "/");
        let name = stem(target.trim());
        (!name.is_empty()).then(|| self.normalize(name))
    }

    /// Insere ou substitui uma nota.
    pub fn upsert(&mut self, path: &str, doc: ParsedDoc) {
        self.remove(path);
        for link in &doc.links {
            if let Some(name) = self.cited_name(&link.target) {
                self.cited_by.entry(name).or_default().insert(path.into());
            }
        }
        let name = self.normalize(stem(path));
        self.by_name.entry(name).or_default().insert(path.into());
        self.notes.insert(path.into(), Arc::new(doc));
    }

    /// Remove uma nota; devolve se ela existia.
    pub fn remove(&mut self, path: &str) -> bool {
        fn drop_entry(map: &mut BTreeMap<String, BTreeSet<String>>, key: &str, path: &str) {
            if let Some(set) = map.get_mut(key) {
                set.remove(path);
                if set.is_empty() {
                    map.remove(key);
                }
            }
        }
        let Some(doc) = self.notes.remove(path) else {
            return false;
        };
        for link in &doc.links {
            if let Some(name) = self.cited_name(&link.target) {
                drop_entry(&mut self.cited_by, &name, path);
            }
        }
        let name = self.normalize(stem(path));
        drop_entry(&mut self.by_name, &name, path);
        true
    }

    pub fn get(&self, path: &str) -> Option<&Arc<ParsedDoc>> {
        self.notes.get(path)
    }

    /// Notas em ordem de caminho.
    pub fn notes(&self) -> impl Iterator<Item = (&str, &ParsedDoc)> {
        self.notes.iter().map(|(p, d)| (p.as_str(), &**d))
    }

    pub fn len(&self) -> usize {
        self.notes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Primeiro título de nível 1 ou, sem ele, o nome do arquivo.
    pub fn title<'a>(&'a self, path: &'a str) -> &'a str {
        let title = self.notes.get(path).and_then(|d| d.title());
        title.unwrap_or_else(|| stem(path))
    }

    /// Nota para a qual `target`, escrito em `source`, aponta (SPEC §4).
    pub fn resolve(&self, source: &str, target: &str) -> Option<Resolved<'_>> {
        let target = target.trim().replace('\\', "/");
        if target.is_empty() {
            let (path, _) = self.notes.get_key_value(source)?;
            return Some(Resolved {
                path,
                ambiguous: false,
            });
        }
        let relative = target.starts_with("./") || target.starts_with("../");
        let exact = relative || target.starts_with('/');
        let full = if relative {
            clean(&format!("{}/{target}", parent(source)))?
        } else {
            clean(&target)?
        };
        let written: String = without_extension(&full).nfc().collect();
        let wanted = self.normalize(&written);
        let has_folder = wanted.contains('/');

        let mut candidates: Vec<&str> = self
            .by_name
            .get(&self.normalize(stem(&full)))?
            .iter()
            .map(String::as_str)
            .filter(|path| {
                let have = self.normalize(without_extension(path));
                have == wanted
                    || (!exact
                        && (!has_folder
                            || have
                                .strip_suffix(&wanted)
                                .is_some_and(|before| before.ends_with('/'))))
            })
            .collect();
        candidates.sort_by_cached_key(|path| {
            let have: String = without_extension(path).nfc().collect();
            (
                Reverse(have.ends_with(&written)),
                Reverse(self.normalize(&have) == wanted && has_folder),
                Reverse(parent(path) == parent(source)),
                path.matches('/').count(),
                *path,
            )
        });
        Some(Resolved {
            path: candidates.first()?,
            ambiguous: candidates.len() > 1,
        })
    }

    /// Links de outras notas para `path`, por origem e posição.
    pub fn backlinks(&self, path: &str) -> Vec<Backlink> {
        let name = self.normalize(stem(path));
        let Some(sources) = self.cited_by.get(&name) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for source in sources.iter().filter(|s| *s != path) {
            for link in &self.notes[source].links {
                // Comparar o nome é bem mais barato do que resolver o link.
                let points_here = self.cited_name(&link.target).as_ref() == Some(&name)
                    && self
                        .resolve(source, &link.target)
                        .is_some_and(|r| r.path == path);
                if points_here {
                    found.push(Backlink {
                        source: source.clone(),
                        title: self.title(source).to_owned(),
                        link: link.clone(),
                    });
                }
            }
        }
        found
    }

    /// Notas que nenhuma outra cita.
    pub fn orphans(&self) -> Vec<&str> {
        let mut cited = BTreeSet::new();
        for (source, doc) in self.notes() {
            for link in &doc.links {
                if let Some(r) = self.resolve(source, &link.target) {
                    if r.path != source {
                        cited.insert(r.path);
                    }
                }
            }
        }
        let paths = self.notes.keys().map(String::as_str);
        paths.filter(|p| !cited.contains(p)).collect()
    }

    /// Links sem destino, por origem e posição.
    pub fn unresolved(&self) -> Vec<Unresolved<'_>> {
        self.notes()
            .flat_map(|(source, doc)| doc.links.iter().map(move |link| (source, link)))
            .filter(|(source, link)| self.resolve(source, &link.target).is_none())
            .map(|(source, link)| Unresolved { source, link })
            .collect()
    }
}
