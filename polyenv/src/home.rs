//! Pasta de dados do polyenv e execução das ferramentas externas com ambiente isolado.

use anyhow::{Context, Result, anyhow, bail};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Tool {
    pub name: &'static str,
    /// Versão mais antiga com que o polyenv foi testado.
    pub min: [u32; 3],
    pub site: &'static str,
}

pub const MISE: Tool = Tool {
    name: "mise",
    min: [2026, 12, 16],
    site: "https://mise.jdx.dev/installing-mise.html",
};
pub const UV: Tool = Tool {
    name: "uv",
    min: [0, 11, 32],
    site: "https://docs.astral.sh/uv/getting-started/installation/",
};
pub const PNPM: Tool = Tool {
    name: "pnpm",
    min: [12, 30, 1],
    site: "https://pnpm.io/installation",
};

pub struct Home {
    pub dir: PathBuf,
}

impl Home {
    pub fn open() -> Result<Home> {
        let var = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let dir = var("POLYENV_HOME")
            .or_else(|| var("XDG_DATA_HOME").map(|d| d.join("polyenv")))
            .or_else(|| var("HOME").map(|d| d.join(".local/share/polyenv")))
            .context("não sei onde guardar os dados: defina HOME ou POLYENV_HOME")?;
        if !dir.is_absolute() {
            bail!("POLYENV_HOME precisa ser um caminho absoluto; recebi {}", dir.display());
        }
        // 0700: outros usuários não podem plantar arquivos aqui.
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir.join("projects"))
            .with_context(|| {
                format!(
                    "não consegui criar {}. Verifique a permissão ou defina POLYENV_HOME",
                    dir.display()
                )
            })?;
        let dir = dir.canonicalize()?;
        if dir.to_str().is_none_or(|s| s.contains(':')) {
            bail!("a pasta de dados não pode ter \":\" nem caracteres fora do UTF-8. Defina outro POLYENV_HOME.");
        }
        Ok(Home { dir })
    }

    pub fn projects(&self) -> PathBuf {
        self.dir.join("projects")
    }

    /// `sync` usa a trava compartilhada e `gc` a exclusiva: gc nunca apaga algo em instalação.
    pub fn lock(&self, exclusive: bool) -> Result<File> {
        lock_file(&self.dir.join("home.flock"), exclusive)
    }

    pub fn tool_dir(&self, tool: &str, version: &str) -> PathBuf {
        if tool == "rust" {
            // O mise delega o Rust ao rustup, que guarda os arquivos em outra pasta.
            return self
                .dir
                .join("rustup/toolchains")
                .join(format!("{version}-x86_64-unknown-linux-gnu"));
        }
        self.dir.join("mise/installs").join(tool).join(version)
    }

    pub fn mise(&self, cwd: &Path, offline: bool) -> Command {
        let mut c = clean_command(MISE.name);
        c.current_dir(cwd)
            .env("MISE_DATA_DIR", self.dir.join("mise"))
            .env("MISE_CACHE_DIR", self.dir.join("mise-cache"))
            .env("MISE_STATE_DIR", self.dir.join("mise-state"))
            // Pasta vazia: a configuração global do usuário e a do sistema não entram aqui.
            .env("MISE_CONFIG_DIR", self.dir.join("mise-config"))
            .env("MISE_SYSTEM_CONFIG_DIR", self.dir.join("mise-config"))
            .env("MISE_CEILING_PATHS", self.projects())
            .env("MISE_TRUSTED_CONFIG_PATHS", self.projects())
            .env("MISE_YES", "1")
            .env("MISE_LOCKFILE", "1")
            .env("MISE_PYTHON_COMPILE", "0")
            .env("MISE_RUSTUP_HOME", self.dir.join("rustup"))
            .env("MISE_CARGO_HOME", self.dir.join("cargo"))
            // Sem isto, ~/.default-*-packages do usuário seria instalado dentro da versão compartilhada.
            .env("HOME", self.dir.join("mise-config"));
        if offline {
            c.env("MISE_OFFLINE", "1");
        }
        c
    }

    pub fn uv(&self, cwd: &Path, offline: bool) -> Command {
        let mut c = clean_command(UV.name);
        c.current_dir(cwd)
            .env("UV_CACHE_DIR", self.dir.join("uv-cache"))
            .env("UV_NO_CONFIG", "1")
            .env("UV_PYTHON_DOWNLOADS", "never")
            .env("UV_LINK_MODE", "hardlink");
        if offline {
            c.env("UV_OFFLINE", "1");
        }
        c
    }

    pub fn pnpm_store(&self) -> PathBuf {
        self.dir.join("pnpm-store")
    }
}

pub fn lock_file(path: &Path, exclusive: bool) -> Result<File> {
    let f = File::options().create(true).truncate(false).write(true).open(path)?;
    if exclusive { f.lock() } else { f.lock_shared() }
        .with_context(|| format!("não consegui travar {}", path.display()))?;
    Ok(f)
}

const LEAKY_VARS: [&str; 8] = [
    "VIRTUAL_ENV",
    "PYTHONHOME",
    "PYTHONPATH",
    "NODE_PATH",
    "GOROOT",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
];

/// Comando sem as variáveis que mudariam o comportamento das ferramentas ou vazariam outro ambiente.
pub fn clean_command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    for (k, _) in std::env::vars_os() {
        let key = k.to_string_lossy().to_ascii_uppercase();
        if ["MISE_", "__MISE_", "UV_", "PNPM_CONFIG_"]
            .iter()
            .any(|p| key.starts_with(p))
            || LEAKY_VARS.contains(&key.as_str())
        {
            c.env_remove(k);
        }
    }
    c
}

pub fn write_or_remove(path: &Path, text: Option<&str>) -> Result<()> {
    match text {
        Some(text) => Ok(fs::write(path, text)?),
        None => match fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        },
    }
}

/// PATH com as pastas dadas na frente do PATH atual.
pub fn path_with(dirs: impl IntoIterator<Item = PathBuf>) -> Result<OsString> {
    let current = std::env::var_os("PATH").unwrap_or_default();
    Ok(std::env::join_paths(
        dirs.into_iter().chain(std::env::split_paths(&current)),
    )?)
}

/// Falha de uma ferramenta externa, com o stderr para quem chamou explicar melhor.
#[derive(Debug)]
pub struct ToolError {
    pub message: String,
    pub stderr: String,
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolError {}

/// Roda mostrando a saída (tudo no stderr) e guardando uma cópia para o diagnóstico.
pub fn run(cmd: &mut Command) -> Result<()> {
    let name = program_name(cmd);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr()))
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| spawn_error(&name, e))?;
    let mut pipe = child.stderr.take().context("stderr indisponível")?;
    let (mut seen, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        let n = pipe.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let _ = std::io::stderr().write_all(&buf[..n]);
        seen.extend_from_slice(&buf[..n]);
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(ToolError {
            message: format!("{name} falhou ({status}). A causa está na saída acima"),
            stderr: String::from_utf8_lossy(&seen).into_owned(),
        }
        .into());
    }
    Ok(())
}

pub fn capture(cmd: &mut Command) -> Result<String> {
    let name = program_name(cmd);
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| spawn_error(&name, e))?;
    if !out.status.success() {
        bail!(
            "{name} falhou ({}):\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn program_name(cmd: &Command) -> String {
    Path::new(cmd.get_program())
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn spawn_error(name: &str, e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        let site = [MISE, UV, PNPM].iter().find(|t| t.name == name).map_or("", |t| t.site);
        anyhow!("{name} não encontrado no PATH. Instale-o ({site}) e confira com `polyenv doctor`")
    } else {
        anyhow!("não consegui executar {name}: {e}")
    }
}
