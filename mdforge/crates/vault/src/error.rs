use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// O que mudou no disco desde que o arquivo foi aberto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    Changed,
    Deleted,
    /// O arquivo não existia e agora existe.
    Created,
}

#[derive(Debug)]
pub enum VaultError {
    Io {
        /// O que se tentava fazer, no infinitivo ("ler", "gravar").
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    TooLarge {
        path: PathBuf,
        bytes: u64,
        limit: u64,
    },
    Binary {
        path: PathBuf,
    },
    InvalidUtf8 {
        path: PathBuf,
        /// Primeiro byte inválido.
        offset: usize,
    },
    NotAFile {
        path: PathBuf,
    },
    ReadOnly {
        path: PathBuf,
    },
    /// Nome de arquivo que não é UTF-8 e por isso não pode ser citado em um link.
    BadName {
        path: PathBuf,
    },
    OutsideVault {
        path: String,
    },
    Conflict {
        path: PathBuf,
        kind: Conflict,
    },
    Cancelled,
}

impl VaultError {
    pub(crate) fn io<'a>(
        action: &'static str,
        path: &'a Path,
    ) -> impl FnOnce(io::Error) -> Self + 'a {
        move |source| Self::Io {
            action,
            path: path.to_owned(),
            source,
        }
    }

    /// Identificador estável, usado na saída JSON.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "io",
            Self::TooLarge { .. } => "too_large",
            Self::Binary { .. } => "binary",
            Self::InvalidUtf8 { .. } => "invalid_utf8",
            Self::NotAFile { .. } => "not_a_file",
            Self::ReadOnly { .. } => "read_only",
            Self::BadName { .. } => "bad_name",
            Self::OutsideVault { .. } => "outside_vault",
            Self::Conflict { .. } => "conflict",
            Self::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                action,
                path,
                source,
            } => write!(f, "não foi possível {action} {}: {source}", path.display()),
            Self::TooLarge { path, bytes, limit } => write!(
                f,
                "{} tem {bytes} bytes; o limite é {limit} (use --max-bytes para mudar)",
                path.display()
            ),
            Self::Binary { path } => {
                write!(f, "{} parece binário (contém byte nulo)", path.display())
            }
            Self::InvalidUtf8 { path, offset } => {
                write!(f, "{} não é UTF-8 válido (byte {offset})", path.display())
            }
            Self::NotAFile { path } => write!(f, "{} não é um arquivo comum", path.display()),
            Self::ReadOnly { path } => write!(f, "{} é somente leitura", path.display()),
            Self::BadName { path } => {
                write!(f, "{} tem nome que não é UTF-8", path.display())
            }
            Self::OutsideVault { path } => write!(f, "{path} fica fora do vault"),
            Self::Conflict { path, kind } => {
                let what = match kind {
                    Conflict::Changed => "foi alterado por outro programa",
                    Conflict::Deleted => "foi apagado por outro programa",
                    Conflict::Created => "já existe",
                };
                write!(f, "{} {what}", path.display())
            }
            Self::Cancelled => f.write_str("operação cancelada"),
        }
    }
}

impl std::error::Error for VaultError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
