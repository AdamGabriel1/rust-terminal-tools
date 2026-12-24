//! Um projeto: sincronização do ambiente e execução de comandos nele.

use crate::adapter::{Adapter, Cx, adapter};
use crate::config::{self, Config, Lang};
use crate::home::{self, Home};
use crate::lock::{LOCK_FILE, Lock, sha256};
use crate::mise::{self, Versions};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Project {
    pub root: PathBuf,
    pub config: Config,
    /// Ambiente gerado. Fica fora do repositório para que ninguém consiga plantar arquivos nele.
    pub dir: PathBuf,
}

/// O que o polyenv sabe do projeto entre execuções (state.toml em `dir`).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct State {
    pub root: String,
    /// sha256 do polyenv.lock instalado; vazio enquanto um sync não terminou.
    pub lock_sha: String,
    pub tools: Vec<String>,
    /// Scripts que o usuário aprovou, como "node:esbuild".
    pub approved: Vec<String>,
}

impl State {
    pub fn load(dir: &Path) -> State {
        fs::read_to_string(dir.join("state.toml"))
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, dir: &Path) -> Result<()> {
        config::write_atomic(&dir.join("state.toml"), &toml::to_string(self)?)
    }
}

#[derive(Default)]
pub struct SyncOptions {
    pub offline: bool,
    pub locked: bool,
    pub approve_all: bool,
    /// Já aprovados na linha de comando, como "node:esbuild".
    pub approve: Vec<String>,
}

impl Project {
    pub fn open(home: &Home, cwd: &Path) -> Result<Project> {
        let root = config::find_root(cwd)?.canonicalize()?;
        let config = config::load(&root)?;
        let id = sha256(
            root.to_str()
                .context("o caminho do projeto precisa ser UTF-8. Renomeie a pasta")?,
        );
        Ok(Project {
            dir: home.projects().join(&id[..16]),
            root,
            config,
        })
    }

    pub fn sync(&self, home: &Home, opts: &SyncOptions) -> Result<()> {
        let _home_lock = home.lock(false)?;
        fs::create_dir_all(&self.dir)?;
        let _project_lock = home::lock_file(&self.dir.join("sync.flock"), true)?;

        let old = Lock::load(&self.root)?;
        let current = match &old {
            Some(l) if l.matches(&self.config)? && l.matches_files(&self.root, &self.config)? => Some(l.clone()),
            _ => None,
        };
        // go.mod e Cargo.toml mudam sem o polyenv saber; sem --locked, a própria ferramenta reconfere.
        let external = self.config.keys().any(|&l| !adapter(l).manifests().is_empty());
        let current = current.filter(|_| opts.locked || !external);
        if opts.locked && current.is_none() {
            let why = if old.is_some() {
                "está desatualizado em relação aos arquivos do projeto"
            } else {
                "não existe"
            };
            bail!("{LOCK_FILE} {why}. Rode `polyenv sync` sem --locked e versione o arquivo gerado.");
        }

        let mut state = State::load(&self.dir);
        state.root = self.root.to_str().unwrap_or_default().to_string();
        self.approve_scripts(&mut state, opts)?;
        for lang in Lang::ALL {
            let wanted = self
                .config
                .get(&lang)
                .is_some_and(|lc| adapter(lang).has_deps(&self.root, lc));
            adapter(lang).attach(home, &self.root, &self.dir, wanted)?;
        }

        let lock = self
            .prepare(home, opts.offline, old, current, &mut state)
            .map_err(|e| {
                if opts.offline {
                    e.context("não deu para concluir só com o cache. Rode `polyenv sync` uma vez com rede")
                } else {
                    e
                }
            })?;
        let text = match fs::read_to_string(self.root.join(LOCK_FILE)) {
            Ok(text) if toml::from_str::<Lock>(&text).is_ok_and(|l| l == lock) => text,
            _ => lock.save(&self.root)?,
        };
        state.lock_sha = sha256(text);
        state.tools = lock
            .languages
            .iter()
            .map(|(l, v)| format!("{}@{v}", l.name()))
            .collect();
        state.save(&self.dir)?;
        println!("Ambiente pronto: {}", state.tools.join(", "));
        Ok(())
    }

    fn cx<'a>(&'a self, home: &'a Home, lang: Lang, version: &'a str, offline: bool) -> Cx<'a> {
        Cx {
            home,
            root: &self.root,
            dir: &self.dir,
            lc: &self.config[&lang],
            version,
            offline,
        }
    }

    /// Uma `Cx` por linguagem do projeto, nas versões dadas.
    pub fn contexts<'a>(
        &'a self,
        home: &'a Home,
        versions: &'a Versions,
        offline: bool,
    ) -> impl Iterator<Item = (&'static dyn Adapter, Cx<'a>)> {
        self.config
            .keys()
            .filter_map(move |&l| Some((adapter(l), self.cx(home, l, versions.get(&l)?, offline))))
    }

    fn prepare(
        &self,
        home: &Home,
        offline: bool,
        old: Option<Lock>,
        current: Option<Lock>,
        state: &mut State,
    ) -> Result<Lock> {
        let relock = current.is_none();
        let old = current.or(old);
        let pinned = old.as_ref().map(|l| l.languages.clone()).unwrap_or_default();
        let versions = mise::resolve(home, &self.dir, &self.config, &pinned, offline)?;

        mise::write_config(&self.dir, &versions)?;
        // Mesmas versões: os endereços e hashes já travados continuam valendo.
        let same_versions = old.as_ref().filter(|_| pinned == versions);
        home::write_or_remove(
            &self.dir.join(mise::LOCK),
            same_versions.map(|l| l.file(mise::LOCK)).transpose()?,
        )?;
        let mise_lock = match same_versions {
            Some(l) => l.file(mise::LOCK)?.to_string(),
            None => mise::lock(home, &self.dir, offline)?,
        };
        mise::check_lock(&mise_lock, &versions)?;
        mise::install(home, &self.dir, offline)?;

        let lock = match old {
            Some(l) if !relock => l,
            old => {
                let mut files = BTreeMap::from([(mise::LOCK.to_string(), mise_lock)]);
                for (a, cx) in self
                    .contexts(home, &versions, offline)
                    .filter(|(a, cx)| a.has_deps(cx.root, cx.lc))
                {
                    // Com o lock antigo como ponto de partida, só muda o que o polyenv.toml obrigar.
                    let previous = old
                        .as_ref()
                        .and_then(|l| l.files.get(a.lock_name()))
                        .map(String::as_str);
                    files.insert(a.lock_name().into(), a.lock(&cx, previous)?);
                }
                Lock::new(&self.config, versions.clone(), files)?
            }
        };

        // Daqui em diante o ambiente muda: se algo falhar, `run` deve recusar até o próximo sync.
        state.lock_sha.clear();
        state.save(&self.dir)?;
        for (a, cx) in self
            .contexts(home, &versions, offline)
            .filter(|(a, cx)| a.has_deps(cx.root, cx.lc))
        {
            a.install(&cx, lock.file(a.lock_name())?)?;
        }
        Ok(lock)
    }

    /// `add`/`remove` de Go e Rust: a própria ferramenta edita o go.mod ou o Cargo.toml.
    pub fn edit_manifest(&self, home: &Home, lang: Lang, packages: &[String], remove: bool) -> Result<()> {
        let lock = Lock::load(&self.root)?.context("polyenv.lock não existe. Rode `polyenv sync` antes")?;
        let version = lock
            .languages
            .get(&lang)
            .context("linguagem fora do polyenv.lock. Rode `polyenv sync` antes")?;
        adapter(lang).edit(&self.cx(home, lang, version, false), packages, remove)
    }

    /// allow_scripts vem do repositório; quem decide é o usuário, e a decisão fica fora do repositório.
    fn approve_scripts(&self, state: &mut State, opts: &SyncOptions) -> Result<()> {
        let requested: Vec<String> = self
            .config
            .iter()
            .flat_map(|(l, lc)| lc.allow_scripts.iter().map(|p| format!("{}:{p}", l.name())))
            .collect();
        state.approved.retain(|a| requested.contains(a));
        let pending: Vec<String> = requested
            .into_iter()
            .filter(|r| !state.approved.contains(r) && !opts.approve_all && !opts.approve.contains(r))
            .collect();
        if !pending.is_empty() {
            eprintln!(
                "ATENÇÃO: o polyenv.toml pede para executar scripts de instalação destes pacotes:\n  {}\n\
                 Eles rodam com as suas permissões e podem ler e alterar seus arquivos.",
                pending.join("\n  ")
            );
            if !std::io::stdin().is_terminal() {
                bail!("aprovação necessária. Se confia nesses pacotes, rode de novo com --allow-scripts.");
            }
            if !confirm("Executar esses scripts?")? {
                bail!(
                    "scripts não aprovados; nada foi instalado. Tire os pacotes de allow_scripts para seguir sem eles."
                );
            }
        }
        state.approved = self
            .config
            .iter()
            .flat_map(|(l, lc)| lc.allow_scripts.iter().map(|p| format!("{}:{p}", l.name())))
            .collect();
        Ok(())
    }

    /// Troca este processo pelo comando; só retorna se algo der errado.
    pub fn run(&self, home: &Home, args: &[String]) -> Result<()> {
        let lock = Lock::load(&self.root)?;
        if !lock
            .as_ref()
            .map(|l| l.matches(&self.config))
            .transpose()?
            .unwrap_or(false)
        {
            bail!("{LOCK_FILE} ausente ou desatualizado. Rode `polyenv sync` antes.");
        }
        let lock = lock.context("lock ausente")?;
        if State::load(&self.dir).lock_sha != sha256(fs::read(self.root.join(LOCK_FILE))?) {
            bail!("o ambiente não corresponde ao {LOCK_FILE}. Rode `polyenv sync` antes.");
        }
        let (program, rest) = args.split_first().context("diga o comando: `polyenv run <comando>`")?;
        let (mut paths, mut vars) = (Vec::new(), Vec::new());
        for (a, cx) in self.contexts(home, &lock.languages, false) {
            let env = a.run_env(&cx)?;
            paths.extend(env.paths);
            vars.extend(env.vars);
        }
        let path = home::path_with(paths)?;
        let mut cmd: Command = home::clean_command(program);
        cmd.args(rest).env("PATH", &path).envs(vars);
        let e = cmd.exec();
        Err(match e.kind() {
            std::io::ErrorKind::NotFound => {
                anyhow!("comando não encontrado: {program}. Confira o nome ou adicione o pacote com `polyenv add`.")
            }
            _ => anyhow!("não consegui executar {program}: {e}"),
        })
    }
}

pub fn confirm(question: &str) -> Result<bool> {
    eprint!("{question} [s/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "s" | "sim"))
}
