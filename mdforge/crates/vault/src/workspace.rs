//! Vault aberto pela interface: três threads de trabalho e uma fila de eventos.

use crate::{
    file, load, CancelToken, Loaded, Options, RefreshStats, Saved, SharedIndex, Stamp, TextFormat,
    VaultError,
};
use mdgraph::{is_note_path, ContentMatch, ContentQuery};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use textbuf::Rope;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentHit {
    pub path: String,
    pub found: ContentMatch,
}

#[derive(Debug)]
pub enum Event {
    Progress {
        done: usize,
        total: usize,
    },
    Refreshed(Result<RefreshStats, VaultError>),
    /// O texto da nota aberta foi incorporado ao grafo.
    GraphChanged,
    /// Resultado da busca `id`, do melhor para o pior.
    Found {
        id: u64,
        hits: Vec<ContentHit>,
    },
}

enum Live {
    Set(String, Rope),
    Release,
}

struct Search {
    id: u64,
    query: ContentQuery,
    /// Nota aberta, buscada no texto em edição.
    live: Option<(String, Rope)>,
    cancel: CancelToken,
}

pub struct Workspace {
    root: PathBuf,
    options: Options,
    pub index: SharedIndex,
    quit: CancelToken,
    search_cancel: CancelToken,
    search_id: u64,
    refresh: Option<Sender<()>>,
    live: Option<Sender<Live>>,
    search: Option<Sender<Search>>,
    events: Receiver<Event>,
    threads: Vec<JoinHandle<()>>,
}

impl Workspace {
    /// Abre o vault e já inicia a indexação em background.
    pub fn open(root: &Path, options: Options) -> Result<Self, VaultError> {
        let root = fs::canonicalize(root).map_err(VaultError::io("abrir", root))?;
        let index = SharedIndex::new(options.case);
        let quit = CancelToken::default();
        let (event_tx, events) = channel();
        let (refresh_tx, refresh_rx) = channel::<()>();
        let (live_tx, live_rx) = channel::<Live>();
        let (search_tx, search_rx) = channel::<Search>();
        let max = options.max_bytes;
        let mut threads = Vec::new();
        let mut spawn = |name: &str, body: Box<dyn FnOnce() + Send>| {
            thread::Builder::new()
                .name(name.into())
                .spawn(body)
                .map(|handle| threads.push(handle))
                .map_err(VaultError::io("criar thread para", &root))
        };

        // Falha de `send` nas threads significa que a interface já saiu; não há a quem avisar.
        spawn("mdforge-scan", {
            let (index, quit, tx, root) =
                (index.clone(), quit.clone(), event_tx.clone(), root.clone());
            Box::new(move || {
                while refresh_rx.recv().is_ok() {
                    while refresh_rx.try_recv().is_ok() {} // pedidos repetidos viram um só
                    let mut last = Instant::now();
                    let result = index.refresh(&root, max, &quit, |done, total| {
                        if last.elapsed() >= Duration::from_millis(100) {
                            last = Instant::now();
                            let _ = tx.send(Event::Progress { done, total });
                        }
                    });
                    let _ = tx.send(Event::Refreshed(result));
                }
            })
        })?;
        spawn("mdforge-live", {
            let (index, quit, tx, root) =
                (index.clone(), quit.clone(), event_tx.clone(), root.clone());
            Box::new(move || {
                while let Ok(job) = live_rx.recv() {
                    let done = match job {
                        Live::Set(path, rope) => index.set_live(&path, &rope, &quit),
                        Live::Release => index.release(&root, max, &quit),
                    };
                    if done.is_ok() {
                        let _ = tx.send(Event::GraphChanged);
                    }
                }
            })
        })?;
        spawn("mdforge-search", {
            let (index, tx, root) = (index.clone(), event_tx, root.clone());
            Box::new(move || {
                while let Ok(job) = search_rx.recv() {
                    // Cancelada: outra busca já está na fila ou a interface fechou.
                    if let Ok(hits) = search_content(&index, &root, max, &job) {
                        let _ = tx.send(Event::Found { id: job.id, hits });
                    }
                }
            })
        })?;

        let workspace = Self {
            root,
            options,
            index,
            quit,
            search_cancel: CancelToken::default(),
            search_id: 0,
            refresh: Some(refresh_tx),
            live: Some(live_tx),
            search: Some(search_tx),
            events,
            threads,
        };
        workspace.refresh();
        Ok(workspace)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Próximo evento já disponível, sem esperar.
    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Pede nova varredura. `false` se a thread de indexação morreu.
    pub fn refresh(&self) -> bool {
        self.refresh.as_ref().is_some_and(|tx| tx.send(()).is_ok())
    }

    /// Informa o texto em edição, para que os backlinks o acompanhem.
    pub fn set_live(&self, path: &str, rope: Rope) -> bool {
        let job = Live::Set(path.to_owned(), rope);
        self.live.as_ref().is_some_and(|tx| tx.send(job).is_ok())
    }

    pub fn release_live(&self) -> bool {
        let tx = self.live.as_ref();
        tx.is_some_and(|tx| tx.send(Live::Release).is_ok())
    }

    /// Inicia uma busca de conteúdo e cancela a anterior. O resultado traz o `id` devolvido
    /// aqui: uma busca cancelada pode já ter deixado o dela na fila. `None` se a thread morreu.
    pub fn search(&mut self, query: ContentQuery, live: Option<(String, Rope)>) -> Option<u64> {
        self.cancel_search();
        self.search_id += 1;
        let job = Search {
            id: self.search_id,
            query,
            live,
            cancel: self.search_cancel.clone(),
        };
        self.search.as_ref()?.send(job).ok()?;
        Some(self.search_id)
    }

    pub fn cancel_search(&mut self) {
        self.search_cancel.cancel();
        self.search_cancel = CancelToken::default();
    }

    /// Converte um caminho digitado em caminho de nota: relativo ao vault, com `.md` se
    /// não tiver extensão conhecida.
    pub fn note_path(&self, typed: &str) -> Result<String, VaultError> {
        let outside = || VaultError::OutsideVault { path: typed.into() };
        let mut parts = Vec::new();
        for part in Path::new(&typed.replace('\\', "/")).components() {
            match part {
                Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
                Component::CurDir => {}
                _ => return Err(outside()),
            }
        }
        if parts.is_empty() {
            return Err(outside());
        }
        let mut path = parts.join("/");
        if !is_note_path(&path) && !self.root.join(&path).is_file() {
            path.push_str(".md");
        }
        Ok(path)
    }

    pub fn exists(&self, note: &str) -> bool {
        self.root.join(note).exists()
    }

    pub fn load(&self, note: &str) -> Result<Loaded, VaultError> {
        load(&self.root.join(note), self.options.max_bytes)
    }

    pub fn save(
        &self,
        note: &str,
        rope: &Rope,
        format: TextFormat,
        expected: Option<Stamp>,
        force: bool,
    ) -> Result<Saved, VaultError> {
        let path = self.root.join(note);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(VaultError::io("criar a pasta", dir))?;
        }
        file::save(&path, rope, format, expected, force)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.quit.cancel();
        self.search_cancel.cancel();
        // Fechar os canais encerra os laços; só então dá para esperar as threads.
        (self.refresh, self.live, self.search) = (None, None, None);
        for thread in self.threads.drain(..) {
            // `Err` é pânico na thread, já registrado pelo hook de pânico.
            let _ = thread.join();
        }
    }
}

fn search_content(
    index: &SharedIndex,
    root: &Path,
    max_bytes: u64,
    job: &Search,
) -> Result<Vec<ContentHit>, VaultError> {
    let notes: Vec<(String, String)> = {
        let index = index.read();
        let notes = index.graph.notes();
        notes
            .map(|(p, _)| (p.to_owned(), index.graph.title(p).to_owned()))
            .collect()
    };
    let mut hits = Vec::new();
    for (path, title) in notes {
        job.cancel.check()?;
        let rope = match &job.live {
            Some((live, rope)) if *live == path => rope.clone(),
            // Nota que sumiu ou ficou ilegível desde a indexação não tem o que mostrar.
            _ => match load(&root.join(&path), max_bytes) {
                Ok(file) => file.rope,
                Err(_) => continue,
            },
        };
        let lines = rope
            .lines()
            .enumerate()
            .take_while(|(n, _)| n % 1024 != 0 || !job.cancel.is_cancelled());
        if let Some(found) = job.query.search(&title, lines.map(|(_, line)| line)) {
            hits.push(ContentHit { path, found });
        }
    }
    job.cancel.check()?;
    hits.sort_by(|a, b| {
        let by_score = b.found.score.cmp(&a.found.score);
        by_score.then_with(|| a.path.cmp(&b.path))
    });
    Ok(hits)
}
