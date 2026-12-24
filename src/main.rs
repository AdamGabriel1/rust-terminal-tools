mod config;
mod home;
mod init;
mod mise;
mod node;
mod python;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use config::{CONFIG_FILE, Lang};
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
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match execute(cli.command) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("erro: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn execute(cmd: Cmd) -> Result<ExitCode> {
    let cwd = std::env::current_dir().context("não consegui descobrir a pasta atual")?;
    match cmd {
        Cmd::Init => init::run(&cwd)?,
        Cmd::Add { linguagem, pacotes, allow_scripts } => {
            let lang = Lang::parse(&linguagem)?;
            let deps = pacotes.iter().map(|p| config::split_requirement(lang, p)).collect::<Result<Vec<_>>>()?;
            let path = config::find_root(&cwd)?.join(CONFIG_FILE);
            let text = std::fs::read_to_string(&path)?;
            config::write_atomic(&path, &config::with_added(&text, lang, &deps, allow_scripts)?)?;
        }
        Cmd::Remove { linguagem, pacotes } => {
            let lang = Lang::parse(&linguagem)?;
            let path = config::find_root(&cwd)?.join(CONFIG_FILE);
            let text = std::fs::read_to_string(&path)?;
            config::write_atomic(&path, &config::with_removed(&text, lang, &pacotes)?)?;
        }
    }
    Ok(ExitCode::SUCCESS)
}
