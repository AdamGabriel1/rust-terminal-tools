//! Log em arquivo. A interface ocupa stdout e stderr, então nada pode ser escrito neles.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

static LOG: OnceLock<Mutex<File>> = OnceLock::new();

/// `$XDG_STATE_HOME/mdforge/mdforge.log` ou o equivalente da plataforma.
pub fn default_log_path() -> Option<PathBuf> {
    let var = |name| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let state = var("XDG_STATE_HOME")
        .or_else(|| var("LOCALAPPDATA"))
        .or_else(|| var("HOME").map(|home| home.join(".local/state")))?;
    Some(state.join("mdforge").join("mdforge.log"))
}

pub(crate) fn open(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    // Já aberto por uma chamada anterior: continua valendo o primeiro.
    let _ = LOG.set(Mutex::new(file));
    Ok(())
}

pub(crate) fn write(message: &str) {
    let Some(log) = LOG.get() else { return };
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut file = log.lock().unwrap_or_else(PoisonError::into_inner);
    // Não há outro lugar para relatar que o próprio log falhou.
    let _ = writeln!(file, "{seconds} {message}");
}
