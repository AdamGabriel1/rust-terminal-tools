//! Texto + histórico de desfazer/refazer agrupado por janela de tempo.

use crate::{diff, Change, Rope, TextError};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Insert,
    Backspace,
    Delete,
    /// Troca de trecho; nunca se funde.
    Replace,
}

#[derive(Debug, Clone)]
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
    kind: Kind,
    cursor_before: usize,
    /// Identidade do texto antes e depois, para saber se ele é o que foi salvo.
    state_before: u64,
    state_after: u64,
    time_ms: u64,
}

#[derive(Debug, Clone)]
pub struct Buffer {
    rope: Rope,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    window_ms: u64,
    sealed: bool,
    state: u64,
    next_state: u64,
    saved_state: Option<u64>,
}

impl Buffer {
    /// Edições contíguas do mesmo tipo separadas por até `window_ms` formam um só undo.
    pub fn new(rope: Rope, window_ms: u64) -> Self {
        Self {
            rope,
            undo: Vec::new(),
            redo: Vec::new(),
            window_ms,
            sealed: true,
            state: 0,
            next_state: 1,
            saved_state: Some(0),
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// Muda a cada alteração do texto; volta ao valor antigo ao desfazer.
    pub fn state(&self) -> u64 {
        self.state
    }

    pub fn is_modified(&self) -> bool {
        self.saved_state != Some(self.state)
    }

    pub fn mark_saved(&mut self) {
        self.saved_state = Some(self.state);
        self.seal();
    }

    /// O texto atual não corresponde a nada em disco.
    pub fn mark_unsaved(&mut self) {
        self.saved_state = None;
    }

    /// Fecha o grupo de undo atual.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// Troca `range` por `text`. `cursor` é a posição a restaurar ao desfazer; `now_ms`
    /// vem do chamador para manter o agrupamento determinístico.
    pub fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        cursor: usize,
        now_ms: u64,
    ) -> Result<Change, TextError> {
        let removed = self.rope.slice(range.clone())?;
        let change = Change {
            start: range.start,
            old_end: range.end,
            new_end: range.start + text.len(),
        };
        if removed.is_empty() && text.is_empty() {
            return Ok(change);
        }
        let kind = match (removed.is_empty(), text.is_empty()) {
            (true, _) => Kind::Insert,
            (_, true) if cursor == range.start => Kind::Delete,
            (_, true) => Kind::Backspace,
            _ => Kind::Replace,
        };
        self.rope.delete(range)?;
        self.rope.insert(change.start, text)?;

        let state_before = self.state;
        self.state = self.next_state;
        self.next_state += 1;
        self.redo.clear();

        let window = self.window_ms;
        let last = self.undo.last_mut().filter(|e| {
            !self.sealed && e.kind == kind && now_ms.saturating_sub(e.time_ms) <= window
        });
        self.sealed = false;
        if let Some(e) = last {
            let merged = match kind {
                Kind::Insert if change.start == e.at + e.inserted.len() => {
                    e.inserted.push_str(text);
                    true
                }
                Kind::Backspace if change.old_end == e.at => {
                    e.removed.insert_str(0, &removed);
                    e.at = change.start;
                    true
                }
                Kind::Delete if change.start == e.at => {
                    e.removed.push_str(&removed);
                    true
                }
                _ => false,
            };
            if merged {
                e.state_after = self.state;
                e.time_ms = now_ms;
                return Ok(change);
            }
        }
        self.undo.push(Edit {
            at: change.start,
            removed,
            inserted: text.to_owned(),
            kind,
            cursor_before: cursor,
            state_before,
            state_after: self.state,
            time_ms: now_ms,
        });
        Ok(change)
    }

    /// Leva o texto a `new` com uma única edição mínima, que pode ser desfeita.
    pub fn replace_with(
        &mut self,
        new: &Rope,
        cursor: usize,
        now_ms: u64,
    ) -> Result<Option<Change>, TextError> {
        let Some(change) = diff(&self.rope, new) else {
            return Ok(None);
        };
        let text = new.slice(change.start..change.new_end)?;
        self.seal();
        self.edit(change.start..change.old_end, &text, cursor, now_ms)?;
        self.seal();
        Ok(Some(change))
    }

    /// Desfaz um grupo e devolve onde o cursor deve ficar.
    pub fn undo(&mut self) -> Result<Option<usize>, TextError> {
        let Some(e) = self.undo.pop() else {
            return Ok(None);
        };
        self.rope.delete(e.at..e.at + e.inserted.len())?;
        self.rope.insert(e.at, &e.removed)?;
        self.state = e.state_before;
        self.sealed = true;
        let cursor = e.cursor_before;
        self.redo.push(e);
        Ok(Some(cursor))
    }

    /// Refaz um grupo e devolve onde o cursor deve ficar.
    pub fn redo(&mut self) -> Result<Option<usize>, TextError> {
        let Some(e) = self.redo.pop() else {
            return Ok(None);
        };
        self.rope.delete(e.at..e.at + e.removed.len())?;
        self.rope.insert(e.at, &e.inserted)?;
        self.state = e.state_after;
        self.sealed = true;
        let cursor = e.at + e.inserted.len();
        self.undo.push(e);
        Ok(Some(cursor))
    }
}
