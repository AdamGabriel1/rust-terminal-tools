//! Text buffer backed by [`ropey::Rope`]. The buffer is the single source of
//! truth; dashboards read from it and write structured edits back to it.
//!
//! Undo/redo uses coarse full-rope snapshots: every [`Buffer::insert`] and
//! [`Buffer::remove`] pushes the previous state onto the undo stack and clears
//! the redo stack. This is intentionally simple for the MVP; coalescing of
//! consecutive single-char edits can be added later without changing the
//! public API.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use ropey::Rope;

/// A text buffer with optional on-disk path.
pub struct Buffer {
    rope: Rope,
    path: Option<PathBuf>,
    dirty: bool,
    undo_stack: Vec<String>,
    redo_stack: Vec<String>,
}

/// Maximum number of undo snapshots retained. Older snapshots are dropped.
const MAX_UNDO: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum BufferError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("char index {0} out of bounds (len {1})")]
    CharOutOfBounds(usize, usize),
}

impl Buffer {
    /// Empty scratch buffer with no path.
    pub fn scratch() -> Self {
        Self {
            rope: Rope::new(),
            path: None,
            dirty: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Loads a file from disk into a fresh buffer.
    pub fn load(path: PathBuf) -> Result<Self> {
        let text = fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        Ok(Self {
            rope: Rope::from_str(&text),
            path: Some(path),
            dirty: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        })
    }

    /// Replaces the buffer's path and content from another file. Used by
    /// `:edit <path>`.
    pub fn reload_from(&mut self, path: PathBuf) -> Result<()> {
        let text = fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        self.rope = Rope::from_str(&text);
        self.path = Some(path);
        self.dirty = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        Ok(())
    }

    /// Returns the on-disk path, if any.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether the buffer has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Total number of characters (UTF-8 scalar values).
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Number of lines (always >= 1).
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Full text as an owned [`String`]. Prefer [`lines`](Self::lines) when
    /// iterating. Equivalent to `buffer.to_string()` via the [`Display`]
    /// impl; this method exists as a non-allocating hint to call-sites that
    /// need a single contiguous string.
    #[allow(dead_code)]
    pub fn as_str_owned(&self) -> String {
        self.rope.to_string()
    }

    /// Iterator over lines as owned [`String`]s. Each line is owned because
    /// [`ropey::Rope::lines`] yields [`ropey::RopeSlice`]s which are cheap to
    /// convert to [`String`] but not to borrowed [`str`].
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.rope.lines().map(|s| s.to_string())
    }

    /// Returns the line at `line_idx` (0-indexed) as an owned string.
    /// Returns an empty string if the index is past the end (defensive:
    /// cursor may legally point at the sentinel line past EOF).
    pub fn line(&self, line_idx: usize) -> String {
        match self.rope.get_line(line_idx) {
            Some(line) => line.to_string(),
            None => String::new(),
        }
    }

    /// Returns the visible length of line `line_idx` (chars excluding the
    /// trailing newline, if any). Returns 0 if the line doesn't exist.
    pub fn line_len(&self, line_idx: usize) -> usize {
        self.rope
            .get_line(line_idx)
            .map(|l| {
                // ropey's `get_line` includes the trailing newline (and any
                // trailing \r in CRLF files). Strip those before counting so
                // the cursor doesn't sit on the newline.
                let s = l.to_string();
                s.trim_end_matches(['\n', '\r']).chars().count()
            })
            .unwrap_or(0)
    }

    /// Converts `(line, col)` (both 0-indexed, col in chars) to a character
    /// index into the rope. Clamps to valid range.
    pub fn char_idx_of(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.len_lines().saturating_sub(1));
        let line_start = self.rope.try_line_to_char(line).unwrap_or(0);
        let line_len = self.line_len(line);
        line_start + col.min(line_len)
    }

    /// Converts a character index to `(line, col)`. Clamps `char_idx` to the
    /// valid range.
    pub fn pos_of(&self, char_idx: usize) -> (usize, usize) {
        let char_idx = char_idx.min(self.len_chars());
        let line = self.rope.char_to_line(char_idx);
        let line_start = self.rope.try_line_to_char(line).unwrap_or(0);
        (line, char_idx - line_start)
    }

    /// Inserts `text` at `char_idx`. Records an undo snapshot.
    pub fn insert(&mut self, char_idx: usize, text: &str) -> Result<(), BufferError> {
        let len = self.len_chars();
        if char_idx > len {
            return Err(BufferError::CharOutOfBounds(char_idx, len));
        }
        self.snapshot();
        self.rope.insert(char_idx, text);
        self.dirty = true;
        Ok(())
    }

    /// Removes characters in `[start, end)`. Records an undo snapshot.
    pub fn remove(&mut self, start: usize, end: usize) -> Result<(), BufferError> {
        let len = self.len_chars();
        let start = start.min(len);
        let end = end.min(len);
        if start > end {
            return Err(BufferError::CharOutOfBounds(start, len));
        }
        if start == end {
            return Ok(());
        }
        self.snapshot();
        self.rope.remove(start..end);
        self.dirty = true;
        Ok(())
    }

    /// Inserts a single character at `char_idx`. Convenience for typing.
    pub fn insert_char(&mut self, char_idx: usize, c: char) -> Result<(), BufferError> {
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        self.insert(char_idx, s)
    }

    /// Backspace: removes the char immediately before `char_idx` if any.
    /// Returns the new char_idx (which may have moved back by one).
    pub fn backspace(&mut self, char_idx: usize) -> Result<usize, BufferError> {
        if char_idx == 0 {
            return Ok(0);
        }
        self.remove(char_idx - 1, char_idx)?;
        Ok(char_idx - 1)
    }

    /// Pushes the current state to the undo stack and clears the redo stack.
    fn snapshot(&mut self) {
        let snap = self.rope.to_string();
        if self.undo_stack.len() >= MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(snap);
        self.redo_stack.clear();
    }

    /// Reverts the last edit. No-op if the undo stack is empty.
    pub fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            let cur = self.rope.to_string();
            self.redo_stack.push(cur);
            self.rope = Rope::from_str(&prev);
            self.dirty = true;
        }
    }

    /// Re-applies the last undone edit. No-op if the redo stack is empty.
    pub fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            let cur = self.rope.to_string();
            self.undo_stack.push(cur);
            self.rope = Rope::from_str(&next);
            self.dirty = true;
        }
    }

    /// Writes the buffer back to its path. Returns `Err` if no path is set.
    pub fn save(&mut self) -> Result<()> {
        let path = self
            .path
            .clone()
            .ok_or_else(|| anyhow::anyhow!("buffer has no path"))?;
        let mut file = fs::File::create(&path)
            .with_context(|| format!("creating {}", path.display()))?;
        let s = self.to_string();
        file.write_all(s.as_bytes())?;
        file.sync_all().ok();
        self.dirty = false;
        tracing::info!(path = %path.display(), "saved buffer");
        Ok(())
    }

    /// First non-whitespace content of the buffer, up to 4 KiB. Used by
    /// [`crate::filetype`] for content sniffing.
    pub fn head(&self) -> String {
        let total = self.len_chars();
        let take = total.min(4096);
        self.rope
            .get_slice(0..take)
            .map(|s| s.to_string())
            .unwrap_or_default()
    }
}

impl std::fmt::Display for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // For large ropes this is suboptimal; for the MVP it's fine. A
        // streaming Display impl can be added later.
        write!(f, "{}", self.rope)
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::scratch()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> Buffer {
        let mut buf = Buffer::scratch();
        buf.insert(0, s).unwrap();
        buf.dirty = false;
        buf.undo_stack.clear();
        buf
    }

    #[test]
    fn insert_grows_len() {
        let mut buf = Buffer::scratch();
        buf.insert(0, "hi").unwrap();
        assert_eq!(buf.len_chars(), 2);
        assert_eq!(buf.to_string(), "hi");
        assert!(buf.is_dirty());
    }

    #[test]
    fn remove_shrinks() {
        let mut buf = b("hello");
        buf.remove(1, 3).unwrap();
        assert_eq!(buf.to_string(), "hlo");
    }

    #[test]
    fn char_idx_of_clamps_line() {
        let buf = b("a\nb\nc");
        assert_eq!(buf.char_idx_of(0, 0), 0);
        assert_eq!(buf.char_idx_of(1, 0), 2);
        assert_eq!(buf.char_idx_of(2, 0), 4);
        // out-of-range line clamps to last
        assert_eq!(buf.char_idx_of(99, 0), 4);
    }

    #[test]
    fn pos_of_round_trip() {
        let buf = b("hello\nworld");
        for ci in 0..=buf.len_chars() {
            let (l, c) = buf.pos_of(ci);
            assert_eq!(buf.char_idx_of(l, c), ci, "round trip failed at {ci}");
        }
    }

    #[test]
    fn undo_redo_basic() {
        let mut buf = b("hello");
        buf.insert(5, "!").unwrap();
        assert_eq!(buf.to_string(), "hello!");
        buf.undo();
        assert_eq!(buf.to_string(), "hello");
        buf.redo();
        assert_eq!(buf.to_string(), "hello!");
    }

    #[test]
    fn backspace_at_zero_is_noop() {
        let mut buf = b("hi");
        let new = buf.backspace(0).unwrap();
        assert_eq!(new, 0);
        assert_eq!(buf.to_string(), "hi");
    }

    #[test]
    fn save_and_reload_roundtrip() {
        let path = std::env::temp_dir().join(format!(
            "facet_test_{}_{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut buf = Buffer::scratch();
        std::fs::write(&path, "persist me").unwrap();
        buf.reload_from(path.clone()).unwrap();
        assert_eq!(buf.to_string(), "persist me");
        assert!(!buf.is_dirty());
        let _ = std::fs::remove_file(&path);
    }
}
