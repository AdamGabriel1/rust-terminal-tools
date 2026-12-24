mod config;
mod home;
mod init;
mod lock;
mod maintenance;
mod mise;
mod node;
mod project;
mod python;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use config::{CONFIG_FILE, Lang};
use home::Home;
use project::{Project, SyncOptions};
use std::path::Path;
use std::process::ExitCode;

/// Gerencia linguagens, versões e dependências por projeto com mise, uv e pnpm.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Cria o polyenv.toml, aproveitando package.json e pyproject.toml
    Init,
    /// Adiciona pacotes: `add python "requests>=2.32"`, `add node left-pad@^1.3.0`
    Add {
        linguagem: String,
        #[arg(required = true)]
        pacotes: Vec<String>,
        /// Libera e aprova os scripts de instalação destes pacotes
        #[arg(long)]
        allow_scripts: bool,
    },
    /// Remove pacotes
    Remove {
        linguagem: String,
        #[arg(required = true)]
        pacotes: Vec<String>,
    },
    /// Instala o que falta e atualiza o polyenv.lock
    Sync {
        /// Usa só o cache, sem acessar a rede
        #[arg(long)]
        offline: bool,
        /// Falha se o polyenv.lock estiver ausente ou desatualizado
        #[arg(long)]
        locked: bool,
        /// Aprova sem perguntar os scripts pedidos em allow_scripts
        #[arg(long)]
        allow_scripts: bool,
    },
    /// Executa um comando no ambiente do projeto
    Run {
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        comando: Vec<String>,
    },
    /// Procura ferramentas ausentes, conflitos e problemas no lock
    Doctor,
    /// Mostra o espaço usado e o economizado
    Du,
    /// Remove o que nenhum projeto usa
    Gc {
        /// Só mostra o que seria removido
        #[arg(long)]
        dry_run: bool,
        /// Não pede confirmação
        #[arg(long)]
        yes: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match execute(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("erro: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn execute(cmd: Cmd) -> Result<()> {
    let cwd = std::env::current_dir().context("não consegui descobrir a pasta atual")?;
    match cmd {
        Cmd::Init => init::run(&cwd),
        Cmd::Add { linguagem, pacotes, allow_scripts } => {
            let lang = Lang::parse(&linguagem)?;
            let deps = pacotes.iter().map(|p| config::split_requirement(lang, p)).collect::<Result<Vec<_>>>()?;
            let approve = if allow_scripts {
                deps.iter().map(|(n, _)| format!("{}:{}", lang.name(), config::base_name(n))).collect()
            } else {
                Vec::new()
            };
            let opts = SyncOptions { approve, ..Default::default() };
            edit_and_sync(&cwd, &opts, |text| config::with_added(text, lang, &deps, allow_scripts))
        }
        Cmd::Remove { linguagem, pacotes } => {
            let lang = Lang::parse(&linguagem)?;
            edit_and_sync(&cwd, &SyncOptions::default(), |text| config::with_removed(text, lang, &pacotes))
        }
        Cmd::Sync { offline, locked, allow_scripts } => {
            let home = Home::open()?;
            let opts = SyncOptions { offline, locked, approve_all: allow_scripts, ..Default::default() };
            Project::open(&home, &cwd)?.sync(&home, &opts)
        }
        Cmd::Run { comando } => {
            let home = Home::open()?;
            Project::open(&home, &cwd)?.run(&home, &comando)
        }
        Cmd::Doctor => match maintenance::doctor(&Home::open()?, &cwd)? {
            0 => Ok(()),
            n => bail!("{n} problema(s) encontrado(s)"),
        },
        Cmd::Du => maintenance::du(&Home::open()?),
        Cmd::Gc { dry_run, yes } => maintenance::gc(&Home::open()?, dry_run, yes),
    }
}

/// Se o sync falhar, o polyenv.toml volta a ser o que era (o lock só é gravado no fim do sync).
fn edit_and_sync(cwd: &Path, opts: &SyncOptions, edit: impl Fn(&str) -> Result<String>) -> Result<()> {
    let home = Home::open()?;
    let path = config::find_root(cwd)?.join(CONFIG_FILE);
    let before = std::fs::read_to_string(&path)?;
    config::write_atomic(&path, &edit(&before)?)?;
    let result = Project::open(&home, cwd).and_then(|p| p.sync(&home, opts));
    if result.is_err() {
        config::write_atomic(&path, &before)?;
        eprintln!("O {CONFIG_FILE} foi restaurado como estava.");
    }
    result
}
