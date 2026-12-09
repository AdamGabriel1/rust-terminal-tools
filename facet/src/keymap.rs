//! Keymap state. MVP only resolves the leader key; per-mode bindings are
//! hard-coded in [`crate::app`] for now.

use crate::config::Config;

/// Resolved keymap. Currently just the leader char.
#[derive(Debug, Clone, Copy)]
pub struct Keymap {
    pub leader: char,
}

impl Keymap {
    /// Builds the keymap from a loaded [`Config`].
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            leader: cfg.leader_char(),
        }
    }
}

impl Default for Keymap {
    fn default() -> Self {
        Self { leader: ' ' }
    }
}
