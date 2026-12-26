//! Arquivos do vault: varredura, leitura/gravação segura, cache e indexação em background.

mod error;
mod file;
mod index;
mod workspace;

pub use error::{Conflict, VaultError};
pub use file::{load, save, Loaded, Saved, Stamp, TextFormat, DEFAULT_MAX_BYTES};
pub use index::{scan, CancelToken, Index, Options, RefreshStats, SharedIndex};
pub use workspace::{ContentHit, Event, Workspace};
