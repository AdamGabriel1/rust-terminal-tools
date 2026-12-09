//! File-type detection. Order:
//! 1. Filename exact (`.env`, `.env.local`, `package.json`, `pyproject.toml`, ...).
//! 2. File extension (`.json`).
//! 3. Content sniff: first non-empty line looks like `KEY=VAL`.
//! 4. Fallback: plain text.
//!
//! The result drives which [`crate::dashboard::Dashboard`] gets attached to
//! the buffer. For the MVP only the [`FileType::Text`] dashboard is wired in
//! via [`crate::dashboard::text_view::TextViewDashboard`]; `Env` and `Json`
//! are reported for status-bar display and tests, but currently fall through
//! to the text dashboard.

use std::path::Path;

/// Detected file kind. Drives dashboard selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileType {
    /// `.env` and `.env.<variant>` files.
    Env,
    /// `.json` files (and well-known JSON manifests like `package.json`).
    Json,
    /// Anything else. Falls back to the text dashboard.
    #[default]
    Text,
}

impl FileType {
    /// Short label for the status bar (e.g. `ENV`, `JSON`, `TEXT`).
    pub fn label(self) -> &'static str {
        match self {
            FileType::Env => "ENV",
            FileType::Json => "JSON",
            FileType::Text => "TEXT",
        }
    }
}

/// Returns true if `name` is a recognized `.env*` filename.
fn is_env_filename(name: &str) -> bool {
    if name == ".env" {
        return true;
    }
    let rest = name.strip_prefix(".env.");
    matches!(rest, Some(suffix) if !suffix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
}

/// Returns true if `s` looks like an env-style `KEY=VAL` line. Comments and
/// blank lines are skipped before applying this heuristic.
fn looks_like_env_content(head: &str) -> bool {
    for raw in head.lines().take(20) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // KEY=VAL  where KEY is UPPER_SNAKE_CASE-ish identifier.
        let Some((k, _v)) = line.split_once('=') else {
            return false;
        };
        if k.is_empty() {
            return false;
        }
        let ok = k
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        if !ok {
            return false;
        }
        return true;
    }
    false
}

/// Detects the [`FileType`] of `path` using its filename, extension, and the
/// first chunk of content (`head`). `head` should be the first ~4 KiB of the
/// buffer — see [`crate::buffer::Buffer::head`].
pub fn detect(path: &Path, head: &str) -> FileType {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    // 1. Filename exact.
    if is_env_filename(name) {
        return FileType::Env;
    }
    match name {
        "package.json" | "pyproject.toml" => return FileType::Json,
        _ => {}
    }

    // 2. Extension (case-insensitive on Windows-style suffixes; we accept
    //    both `.json` and `.JSON`).
    let is_json_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if is_json_ext {
        return FileType::Json;
    }

    // 3. Content sniff.
    if looks_like_env_content(head) {
        return FileType::Env;
    }

    // 4. Fallback.
    FileType::Text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn env_filenames() {
        for n in [".env", ".env.local", ".env.production"] {
            assert!(is_env_filename(n), "{n} should be env");
        }
        for n in [".envrc", "env.txt", ".environment", ".env.", ".env_thing"] {
            assert!(!is_env_filename(n), "{n} should NOT be env");
        }
    }

    #[test]
    fn detects_dotenv_by_name() {
        assert_eq!(detect(&PathBuf::from(".env"), ""), FileType::Env);
        assert_eq!(
            detect(&PathBuf::from("/x/y/.env.local"), ""),
            FileType::Env
        );
    }

    #[test]
    fn detects_json_by_extension() {
        assert_eq!(detect(&PathBuf::from("a/b.json"), "{}"), FileType::Json);
        assert_eq!(
            detect(&PathBuf::from("data.JSON"), "{}"),
            FileType::Json
        );
    }

    #[test]
    fn detects_manifests() {
        assert_eq!(
            detect(&PathBuf::from("package.json"), "{}"),
            FileType::Json
        );
        assert_eq!(
            detect(&PathBuf::from("pyproject.toml"), "[x]\n"),
            FileType::Json
        );
    }

    #[test]
    fn detects_env_by_content_sniff() {
        let head = "# dev config\nDATABASE_URL=postgres://localhost\nPORT=5432\n";
        assert_eq!(detect(&PathBuf::from("config.txt"), head), FileType::Env);
    }

    #[test]
    fn ignores_arbitrary_kv_in_text() {
        // First line has `=` but key has invalid chars → not env.
        let head = "some random = thing here\nmore text\n";
        assert_eq!(
            detect(&PathBuf::from("notes.txt"), head),
            FileType::Text
        );
    }

    #[test]
    fn falls_back_to_text() {
        assert_eq!(detect(&PathBuf::from("README.md"), "# hi\n"), FileType::Text);
    }
}
