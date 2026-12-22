//! Varredura do vault e índice incremental.

use crate::{load, Stamp, VaultError, DEFAULT_MAX_BYTES};
use mdgraph::{is_note_path, parse, CaseMode, Graph, ParsedDoc};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use textbuf::Rope;

/// Cancelamento cooperativo: quem trabalha consulta o sinal entre passos.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn check(&self) -> Result<(), VaultError> {
        if self.is_cancelled() {
            Err(VaultError::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub max_bytes: u64,
    pub case: CaseMode,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            case: CaseMode::default(),
        }
    }
}

type Issues = BTreeMap<String, VaultError>;

/// Caminhos das notas, relativos a `root` e com `/`, em ordem. Pastas ilegíveis e nomes
/// inválidos vão para a segunda lista sem interromper a varredura.
pub fn scan(root: &Path, cancel: &CancelToken) -> Result<(BTreeSet<String>, Issues), VaultError> {
    let mut notes = BTreeSet::new();
    let mut issues = Issues::new();
    let mut pending: Vec<(PathBuf, String)> = vec![(root.to_owned(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        cancel.check()?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            // Sem a raiz não há índice; uma subpasta ilegível é só um problema a relatar.
            Err(e) if prefix.is_empty() => return Err(VaultError::io("abrir", &dir)(e)),
            Err(e) => {
                issues.insert(prefix, VaultError::io("abrir", &dir)(e));
                continue;
            }
        };
        for entry in entries {
            let (entry, kind) = match entry.and_then(|e| e.file_type().map(|t| (e, t))) {
                Ok(found) => found,
                Err(e) => {
                    issues.insert(prefix.clone(), VaultError::io("listar", &dir)(e));
                    continue;
                }
            };
            let name = entry.file_name();
            let lossy = name.to_string_lossy();
            // `file_type` não segue links simbólicos, então eles ficam de fora dos dois casos.
            let wanted = kind.is_dir() || (kind.is_file() && is_note_path(&lossy));
            if lossy.starts_with('.') || !wanted {
                continue;
            }
            let path = if prefix.is_empty() {
                lossy.to_string()
            } else {
                format!("{prefix}/{lossy}")
            };
            if name.to_str().is_none() {
                issues.insert(path, VaultError::BadName { path: entry.path() });
            } else if kind.is_dir() {
                pending.push((entry.path(), path));
            } else {
                notes.insert(path);
            }
        }
    }
    Ok((notes, issues))
}

#[derive(Debug, Default)]
pub struct Index {
    pub graph: Graph,
    /// Notas que existem mas não puderam ser lidas, e pastas ilegíveis.
    pub issues: Issues,
    /// Cache: conteúdo que originou cada nota do grafo.
    stamps: BTreeMap<String, Stamp>,
    /// Nota aberta no editor. O grafo reflete o texto em edição, não o do disco.
    live: Option<String>,
    /// Cresce a cada mudança feita fora da varredura.
    sequence: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RefreshStats {
    pub parsed: usize,
    /// Conteúdo igual ao do cache, não reanalisado.
    pub reused: usize,
    pub removed: usize,
}

/// Índice compartilhado entre a interface e as threads de trabalho.
#[derive(Debug, Clone)]
pub struct SharedIndex(Arc<RwLock<Index>>);

fn parse_rope(rope: &Rope, cancel: &CancelToken) -> Result<ParsedDoc, VaultError> {
    let lines = rope
        .lines()
        .enumerate()
        .take_while(|(n, _)| n % 1024 != 0 || !cancel.is_cancelled());
    let doc = parse(lines.map(|(_, line)| line));
    cancel.check()?; // cancelado no meio: o documento está incompleto
    Ok(doc)
}

impl SharedIndex {
    pub fn new(case: CaseMode) -> Self {
        Self(Arc::new(RwLock::new(Index {
            graph: Graph::new(case),
            ..Index::default()
        })))
    }

    // Um pânico em outra thread não invalida o índice: cada escrita troca uma nota inteira.
    pub fn read(&self) -> RwLockReadGuard<'_, Index> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Index> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sincroniza o índice com o disco. Só reanalisa notas cujo conteúdo mudou. Se for
    /// cancelada, o índice fica consistente com o que já foi processado.
    pub fn refresh(
        &self,
        root: &Path,
        max_bytes: u64,
        cancel: &CancelToken,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<RefreshStats, VaultError> {
        let mut stats = RefreshStats::default();
        // Só some do índice o que já estava nele antes da varredura: uma nota criada pelo
        // editor enquanto as pastas eram lidas ainda não aparece em `paths`.
        let known: Vec<String> = self.read().graph.notes().map(|(p, _)| p.into()).collect();
        let (paths, issues) = scan(root, cancel)?;
        {
            let mut index = self.write();
            index.issues = issues;
            for path in known.iter().filter(|p| !paths.contains(*p)) {
                if index.live.as_ref() != Some(path) && index.graph.remove(path) {
                    index.stamps.remove(path);
                    stats.removed += 1;
                }
            }
        }
        for (done, path) in paths.iter().enumerate() {
            cancel.check()?;
            self.refresh_one(root, path, max_bytes, cancel, &mut stats)?;
            progress(done + 1, paths.len());
        }
        Ok(stats)
    }

    fn refresh_one(
        &self,
        root: &Path,
        path: &str,
        max_bytes: u64,
        cancel: &CancelToken,
        stats: &mut RefreshStats,
    ) -> Result<(), VaultError> {
        loop {
            // Leitura e análise sem lock; se o editor mexeu no índice nesse meio-tempo, o
            // que foi lido pode estar velho e é lido outra vez.
            let (sequence, known) = {
                let index = self.read();
                if index.live.as_deref() == Some(path) {
                    return Ok(());
                }
                (index.sequence, index.stamps.get(path).copied())
            };
            let result = match load(&root.join(path), max_bytes) {
                Ok(file) if Some(file.stamp) == known => {
                    stats.reused += 1;
                    return Ok(());
                }
                Ok(file) => Ok((parse_rope(&file.rope, cancel)?, file.stamp)),
                Err(e) => Err(e),
            };
            let mut index = self.write();
            if index.sequence != sequence {
                continue;
            }
            match result {
                Ok((doc, stamp)) => {
                    index.graph.upsert(path, doc);
                    index.stamps.insert(path.to_owned(), stamp);
                    stats.parsed += 1;
                }
                Err(e) => {
                    index.graph.remove(path);
                    index.stamps.remove(path);
                    let vanished = matches!(&e, VaultError::Io { source, .. }
                        if source.kind() == std::io::ErrorKind::NotFound);
                    if !vanished {
                        index.issues.insert(path.to_owned(), e);
                    }
                }
            }
            return Ok(());
        }
    }

    /// Passa a refletir o texto em edição da nota `path`.
    pub(crate) fn set_live(
        &self,
        path: &str,
        rope: &Rope,
        cancel: &CancelToken,
    ) -> Result<(), VaultError> {
        let doc = parse_rope(rope, cancel)?;
        let mut index = self.write();
        index.sequence += 1;
        index.live = Some(path.to_owned());
        index.stamps.remove(path);
        index.issues.remove(path);
        index.graph.upsert(path, doc);
        Ok(())
    }

    /// A nota aberta foi fechada: volta a valer o que está no disco.
    pub(crate) fn release(
        &self,
        root: &Path,
        max_bytes: u64,
        cancel: &CancelToken,
    ) -> Result<(), VaultError> {
        let Some(path) = ({
            let mut index = self.write();
            index.sequence += 1;
            index.live.take()
        }) else {
            return Ok(());
        };
        self.refresh_one(root, &path, max_bytes, cancel, &mut RefreshStats::default())
    }
}
