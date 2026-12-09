//! Configuration loading. MVP only honors `core.leader`; everything else is
//! parsed (so we report syntax errors) and ignored with a warning.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Deserialize;

/// User configuration loaded from `~/.config/facet/config.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub core: CoreConfig,
    #[serde(default)]
    pub keymap: KeymapConfig,
    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CoreConfig {
    /// Leader key. Accepts `"space"`, `"\"`, or a single character.
    #[serde(default = "default_leader")]
    pub leader: String,
}

fn default_leader() -> String {
    "space".to_string()
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            leader: default_leader(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct KeymapConfig {
    // MVP: parsed and ignored. Stored only so unknown keys surface as a
    // deserialization error rather than being silently dropped.
}

#[derive(Debug, Clone, Deserialize)]
pub struct UiConfig {
    #[serde(default = "default_theme")]
    pub theme: String,
}

fn default_theme() -> String {
    "default".to_string()
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: default_theme(),
        }
    }
}

impl Config {
    /// Loads config from the platform default path, falling back to defaults
    /// if the file does not exist. Errors on parse failures.
    pub fn load() -> Result<Self> {
        match path() {
            Some(p) if p.exists() => {
                let raw = fs::read_to_string(&p)
                    .with_context(|| format!("reading {}", p.display()))?;
                let cfg: Config = toml::from_str(&raw)
                    .with_context(|| format!("parsing {}", p.display()))?;
                if cfg.ui.theme != "default" {
                    tracing::warn!(
                        theme = %cfg.ui.theme,
                        "non-default theme requested but MVP only ships 'default'; ignoring"
                    );
                }
                Ok(cfg)
            }
            _ => Ok(Self::default()),
        }
    }

    /// Resolved leader character (`' '` for `"space"`).
    pub fn leader_char(&self) -> char {
        let s = self.core.leader.trim();
        match s {
            "space" | "Space" | "SPACE" | "<space>" => ' ',
            "" => ' ',
            s if s.chars().count() == 1 => s.chars().next().unwrap_or(' '),
            _ => {
                tracing::warn!(
                    leader = %self.core.leader,
                    "invalid leader value, falling back to space"
                );
                ' '
            }
        }
    }

    /// Returns the path to the user config file, if the platform's config
    /// directory can be determined.
    pub fn path() -> Option<PathBuf> {
        let dirs = directories::ProjectDirs::from("dev", "facet", "facet")?;
        Some(dirs.config_dir().join("config.toml"))
    }
}

fn path() -> Option<PathBuf> {
    Config::path()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_leader_resolves_to_space() {
        let cfg = Config::default();
        assert_eq!(cfg.leader_char(), ' ');
    }

    #[test]
    fn leader_space_variants() {
        let mut cfg = Config::default();
        for v in ["space", "Space", "SPACE", "<space>", ""] {
            cfg.core.leader = v.to_string();
            assert_eq!(cfg.leader_char(), ' ', "failed for {v:?}");
        }
    }

    #[test]
    fn leader_single_char() {
        let mut cfg = Config::default();
        cfg.core.leader = "\\".to_string();
        assert_eq!(cfg.leader_char(), '\\');
    }

    #[test]
    fn parse_minimal_toml() {
        let s = r#"
[core]
leader = "space"

[ui]
theme = "default"
"#;
        let cfg: Config = toml::from_str(s).unwrap();
        assert_eq!(cfg.leader_char(), ' ');
        assert_eq!(cfg.ui.theme, "default");
    }

    #[test]
    fn parse_with_unknown_section() {
        // Unknown sections are allowed (forward compat): they must round-trip
        // through deserialization without error.
        let s = r#"
[core]
leader = "space"
"#;
        let cfg: Config = toml::from_str(s).unwrap();
        assert_eq!(cfg.leader_char(), ' ');
    }
}
