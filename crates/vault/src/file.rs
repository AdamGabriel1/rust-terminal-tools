//! Leitura validada e gravação atômica de um arquivo.

use crate::{Conflict, VaultError};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use textbuf::Rope;

pub const DEFAULT_MAX_BYTES: u64 = 16 * 1024 * 1024;

const BOM: &str = "\u{FEFF}";

/// Identidade do conteúdo: tamanho e FNV-1a de 128 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub hash: u128,
}

impl Stamp {
    const EMPTY: Self = Self {
        len: 0,
        hash: 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d,
    };

    fn update(&mut self, bytes: &[u8]) {
        self.len += bytes.len() as u64;
        for &b in bytes {
            self.hash = (self.hash ^ u128::from(b)).wrapping_mul(0x0100_0000_0000_0000_0000_013B);
        }
    }

    pub fn of(bytes: &[u8]) -> Self {
        let mut stamp = Self::EMPTY;
        stamp.update(bytes);
        stamp
    }

    fn of_file(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let mut stamp = Self::EMPTY;
        let mut chunk = [0; 64 * 1024];
        loop {
            match file.read(&mut chunk) {
                Ok(0) => return Ok(stamp),
                Ok(n) => stamp.update(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// O que foi retirado do texto na leitura e precisa voltar na gravação.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextFormat {
    pub crlf: bool,
    pub bom: bool,
}

#[derive(Debug, Clone)]
pub struct Loaded {
    pub rope: Rope,
    pub format: TextFormat,
    pub stamp: Stamp,
}

/// Lê um arquivo de texto, recusando os grandes demais, binários ou que não são UTF-8.
pub fn load(path: &Path, max_bytes: u64) -> Result<Loaded, VaultError> {
    let meta = fs::metadata(path).map_err(VaultError::io("ler", path))?;
    if !meta.is_file() {
        return Err(VaultError::NotAFile { path: path.into() });
    }
    let too_large = |bytes| VaultError::TooLarge {
        path: path.into(),
        bytes,
        limit: max_bytes,
    };
    if meta.len() > max_bytes {
        return Err(too_large(meta.len()));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // `take`: o arquivo pode crescer entre o `metadata` e a leitura.
    File::open(path)
        .and_then(|f| f.take(max_bytes.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(VaultError::io("ler", path))?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large(bytes.len() as u64));
    }
    if bytes.contains(&0) {
        return Err(VaultError::Binary { path: path.into() });
    }
    let stamp = Stamp::of(&bytes);
    let text = std::str::from_utf8(&bytes).map_err(|e| VaultError::InvalidUtf8 {
        path: path.into(),
        offset: e.valid_up_to(),
    })?;
    let (text, bom) = match text.strip_prefix(BOM) {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    let crlf_count = text.matches("\r\n").count();
    // Só normaliza se todas as quebras forem CRLF; um arquivo misto fica como está.
    let crlf = crlf_count > 0 && crlf_count == text.matches('\n').count();
    let rope = if crlf {
        Rope::from(text.replace("\r\n", "\n").as_str())
    } else {
        Rope::from(text)
    };
    Ok(Loaded {
        rope,
        format: TextFormat { crlf, bom },
        stamp,
    })
}

#[derive(Debug)]
pub struct Saved {
    pub stamp: Stamp,
    /// O conteúdo foi gravado, mas a pasta não pôde ser sincronizada: a gravação pode não
    /// resistir a uma queda de energia imediata.
    pub sync_warning: Option<io::Error>,
}

/// Remove o temporário se a gravação não chegar ao fim.
struct TempFile {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            // Já estamos devolvendo o erro que interessa; um temporário que sobra é inofensivo.
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_temp(target: &Path) -> io::Result<(File, TempFile)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = target.parent().unwrap_or(Path::new(""));
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".mdforge-{}-{n}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, TempFile { path, armed: true })),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

fn write_text(out: &mut impl Write, rope: &Rope, format: TextFormat) -> io::Result<Stamp> {
    let mut stamp = Stamp::EMPTY;
    let mut put = |bytes: &[u8]| {
        stamp.update(bytes);
        out.write_all(bytes)
    };
    if format.bom {
        put(BOM.as_bytes())?;
    }
    for chunk in rope.chunks() {
        if format.crlf {
            for (i, part) in chunk.split('\n').enumerate() {
                if i > 0 {
                    put(b"\r\n")?;
                }
                put(part.as_bytes())?;
            }
        } else {
            put(chunk.as_bytes())?;
        }
    }
    Ok(stamp)
}

fn check_conflict(path: &Path, expected: Option<Stamp>) -> Result<(), VaultError> {
    let actual = match Stamp::of_file(path) {
        Ok(stamp) => Some(stamp),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(VaultError::io("conferir", path)(e)),
    };
    let kind = match (expected, actual) {
        (Some(a), Some(b)) if a != b => Conflict::Changed,
        (Some(_), None) => Conflict::Deleted,
        (None, Some(_)) => Conflict::Created,
        _ => return Ok(()),
    };
    Err(VaultError::Conflict {
        path: path.into(),
        kind,
    })
}

/// Grava de forma atômica: ou o arquivo novo inteiro, ou o antigo intacto.
///
/// `expected` é o conteúdo que deveria estar no disco (`None`: o arquivo não deveria
/// existir). Se não for o caso, nada é gravado, a menos que `force`.
pub fn save(
    path: &Path,
    rope: &Rope,
    format: TextFormat,
    expected: Option<Stamp>,
    force: bool,
) -> Result<Saved, VaultError> {
    // Segue link simbólico, para gravar no alvo em vez de trocar o link por um arquivo.
    let real = match fs::canonicalize(path) {
        Ok(real) => real,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_owned(),
        Err(e) => return Err(VaultError::io("localizar", path)(e)),
    };
    let write_error = || VaultError::io("gravar", path);
    let permissions = match fs::metadata(&real) {
        Ok(meta) if !meta.is_file() => return Err(VaultError::NotAFile { path: path.into() }),
        // O rename só depende da pasta e passaria por cima da proteção do arquivo.
        Ok(meta) if meta.permissions().readonly() => {
            return Err(VaultError::ReadOnly { path: path.into() })
        }
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(write_error()(e)),
    };

    let (file, mut temp) = create_temp(&real).map_err(write_error())?;
    let mut writer = BufWriter::new(file);
    let stamp = write_text(&mut writer, rope, format).map_err(write_error())?;
    let file = writer
        .into_inner()
        .map_err(|e| write_error()(e.into_error()))?;
    if let Some(p) = permissions {
        file.set_permissions(p).map_err(write_error())?;
    }
    file.sync_all().map_err(write_error())?;
    drop(file);

    // Conferido por último para que a janela até o rename seja a menor possível.
    if !force {
        check_conflict(&real, expected)?;
    }
    fs::rename(&temp.path, &real).map_err(write_error())?;
    temp.armed = false;
    Ok(Saved {
        stamp,
        sync_warning: sync_parent(&real).err(),
    })
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => File::open(dir)?.sync_all(),
        _ => File::open(".")?.sync_all(),
    }
}

/// Fora do Unix a biblioteca padrão não abre pastas; o sistema de arquivos cuida do rename.
#[cfg(not(unix))]
fn sync_parent(_: &Path) -> io::Result<()> {
    Ok(())
}
