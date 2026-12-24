//! doctor, du e gc.

use crate::config::{self, CONFIG_FILE};
use crate::home::{self, Home, MISE, PNPM, Tool, UV};
use crate::lock::{LOCK_FILE, Lock, sha256};
use crate::project::{Project, State, confirm};
use crate::{init, node, python};
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::IsTerminal;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

// ---------- doctor ----------

/// Imprime o diagnóstico e devolve quantos problemas achou.
pub fn doctor(home: &Home, cwd: &Path) -> Result<usize> {
    let mut problems = 0;
    let mut report = |r: Result<String>| match r {
        Ok(msg) => println!("ok        {msg}"),
        Err(e) => {
            problems += 1;
            println!("problema  {e:#}");
        }
    };

    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        report(Err(anyhow::anyhow!(
            "este sistema não é suportado: por enquanto, só Linux x86_64"
        )));
    }
    for tool in [MISE, UV, PNPM] {
        report(check_tool(&tool));
    }
    report(check_permissions(&home.dir));

    let root = match config::find_root(cwd) {
        Ok(root) => root,
        Err(_) => {
            println!("nota      nenhum {CONFIG_FILE} aqui; verifiquei só a instalação");
            return Ok(problems);
        }
    };
    let project = match Project::open(home, &root) {
        Ok(p) => p,
        Err(e) => {
            report(Err(e));
            return Ok(problems);
        }
    };
    report(Ok(format!("{CONFIG_FILE} válido")));
    report(check_lock(&project));
    report(check_environment(home, &project));
    for conflict in manifest_conflicts(&project)? {
        report(Err(anyhow::anyhow!(conflict)));
    }
    Ok(problems)
}

fn check_tool(tool: &Tool) -> Result<String> {
    let out = home::capture(home::clean_command(tool.name).arg("--version"))?;
    let v = parse_version(&out).with_context(|| format!("não entendi a versão do {}: {out:?}", tool.name))?;
    if v < tool.min {
        let [a, b, c] = tool.min;
        bail!(
            "{} {}.{}.{} é antigo; atualize para {a}.{b}.{c} ou mais novo ({})",
            tool.name,
            v[0],
            v[1],
            v[2],
            tool.site
        );
    }
    Ok(format!("{} {}.{}.{}", tool.name, v[0], v[1], v[2]))
}

/// Primeira palavra no formato x.y.z.
fn parse_version(text: &str) -> Option<[u32; 3]> {
    text.split_whitespace().find_map(|word| {
        let parts: Vec<u32> = word
            .trim_start_matches('v')
            .split('.')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        parts.try_into().ok()
    })
}

fn check_permissions(dir: &Path) -> Result<String> {
    if fs::metadata(dir)?.permissions().mode() & 0o022 != 0 {
        bail!(
            "outros usuários podem gravar em {0}. Rode: chmod go-w {0}",
            dir.display()
        );
    }
    Ok(format!("pasta de dados: {}", dir.display()))
}

fn check_lock(p: &Project) -> Result<String> {
    match Lock::load(&p.root)? {
        None => bail!("{LOCK_FILE} não existe. Rode `polyenv sync` e versione o arquivo"),
        Some(l) if !l.matches(&p.config)? || !l.matches_files(&p.root, &p.config)? => {
            bail!("{LOCK_FILE} desatualizado. Rode `polyenv sync`")
        }
        Some(_) => Ok(format!("{LOCK_FILE} válido e em dia")),
    }
}

fn check_environment(home: &Home, p: &Project) -> Result<String> {
    let state = State::load(&p.dir);
    let current = fs::read(p.root.join(LOCK_FILE)).is_ok_and(|t| state.lock_sha == sha256(t));
    let tools_present = state
        .tools
        .iter()
        .filter_map(|t| t.split_once('@'))
        .all(|(t, v)| home.tool_dir(t, v).is_dir());
    let versions = Lock::load(&p.root)
        .ok()
        .flatten()
        .map(|l| l.languages)
        .unwrap_or_default();
    if !current || !tools_present || !p.contexts(home, &versions, true).all(|(a, cx)| a.installed(&cx)) {
        bail!("ambiente incompleto ou diferente do lock. Rode `polyenv sync`");
    }
    Ok(format!("ambiente instalado: {}", state.tools.join(", ")))
}

/// package.json/pyproject.toml continuam sendo do projeto; aqui só apontamos quando divergem.
fn manifest_conflicts(p: &Project) -> Result<Vec<String>> {
    let (detected, _) = init::detect(&p.root)?;
    let mut out = Vec::new();
    for (lang, manifest) in detected {
        let file = init::manifest(lang);
        let Some(ours) = p.config.get(&lang) else {
            out.push(format!(
                "existe um {file}, mas [{}] não está no {CONFIG_FILE}",
                lang.name()
            ));
            continue;
        };
        for (name, spec) in manifest.dependencies {
            match ours.dependencies.get(&name) {
                None => out.push(format!(
                    "{name} está no {file} e não no {CONFIG_FILE}. Adicione com `polyenv add {} '{name}'`",
                    lang.name()
                )),
                Some(s) if *s != spec => out.push(format!(
                    "{name} pede {spec:?} no {file} e {s:?} no {CONFIG_FILE}. Deixe os dois iguais"
                )),
                Some(_) => {}
            }
        }
    }
    Ok(out)
}

// ---------- du ----------

/// Tamanho em disco. Com `seen`, cada arquivo físico conta uma vez só (hardlinks não somam).
fn disk_usage(path: &Path, seen: &mut Option<HashSet<(u64, u64)>>) -> u64 {
    let Ok(meta) = path.symlink_metadata() else { return 0 };
    if let Some(seen) = seen
        && !seen.insert((meta.dev(), meta.ino()))
    {
        return 0;
    }
    let children = if meta.is_dir() { fs::read_dir(path).ok() } else { None };
    meta.blocks() * 512
        + children
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| disk_usage(&e.path(), seen))
            .sum::<u64>()
}

pub fn human(bytes: u64) -> String {
    match bytes {
        0..1_048_576 => format!("{:.0} KiB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GiB", bytes as f64 / 1_073_741_824.0),
    }
}

pub fn du(home: &Home) -> Result<()> {
    let _lock = home.lock(false)?;
    let mut shared = Some(HashSet::new());
    let mut separate = 0;
    let mut used_by_projects = 0;
    println!("Se cada projeto tivesse a própria cópia de tudo:");
    for (dir, state) in projects(home)? {
        let mut paths = vec![dir];
        paths.extend(
            state
                .tools
                .iter()
                .filter_map(|t| t.split_once('@'))
                .map(|(t, v)| home.tool_dir(t, v)),
        );
        let alone: u64 = paths.iter().map(|p| disk_usage(p, &mut Some(HashSet::new()))).sum();
        used_by_projects += paths.iter().map(|p| disk_usage(p, &mut shared)).sum::<u64>();
        separate += alone;
        println!("  {:>10}  {}", human(alone), state.root);
    }
    println!("  {:>10}  soma", human(separate));
    println!(
        "Com compartilhamento, os mesmos arquivos ocupam {}.",
        human(used_by_projects)
    );
    println!("Economizado: {}", human(separate - used_by_projects));
    let total = disk_usage(&home.dir, &mut Some(HashSet::new()));
    println!("\nTotal ocupado em {}: {}", home.dir.display(), human(total));
    println!(
        "(inclui {} de caches e versões sem uso pelos projetos acima)",
        human(total.saturating_sub(used_by_projects))
    );
    Ok(())
}

fn projects(home: &Home) -> Result<Vec<(PathBuf, State)>> {
    let mut out: Vec<_> = subdirs(&home.projects())
        .into_iter()
        .map(|d| {
            let s = State::load(&d);
            (d, s)
        })
        .collect();
    out.sort_by(|a, b| a.1.root.cmp(&b.1.root));
    Ok(out)
}

fn subdirs(path: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    entries
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

// ---------- gc ----------

#[derive(Debug, Default, PartialEq)]
struct Garbage {
    projects: Vec<PathBuf>,
    /// "python@3.12.1" -> pasta
    tools: BTreeMap<String, PathBuf>,
    python_packages: BTreeSet<String>,
    /// Caches de Go e Rust, quando nenhum projeto usa a linguagem.
    caches: Vec<PathBuf>,
}

/// Só decide; não apaga nada.
fn find_garbage(home: &Home) -> Result<Garbage> {
    let mut garbage = Garbage::default();
    let mut used_tools = BTreeSet::new();
    let mut used_packages = BTreeSet::new();
    for (dir, state) in projects(home)? {
        // Erro ao consultar (disco com falha, sem permissão) conta como projeto vivo.
        let alive = !state.root.is_empty() && Path::new(&state.root).join(CONFIG_FILE).try_exists().unwrap_or(true);
        if !alive {
            garbage.projects.push(dir);
            continue;
        }
        used_tools.extend(state.tools);
        // Cobre também um lock novo que ainda não foi sincronizado.
        if let Ok(Some(lock)) = Lock::load(Path::new(&state.root)) {
            used_tools.extend(lock.languages.iter().map(|(l, v)| format!("{}@{v}", l.name())));
        }
        let uv_lock = fs::read_to_string(dir.join("python").join(python::LOCK)).unwrap_or_default();
        used_packages.extend(python::packages(&uv_lock));
    }
    for tool in subdirs(&home.dir.join("mise/installs")) {
        // Nomes como "3.12" e "latest" são links do mise e ficam de fora do subdirs.
        for version in subdirs(&tool) {
            let id = format!("{}@{}", file_name(&tool), file_name(&version));
            if !used_tools.contains(&id) {
                garbage
                    .tools
                    .insert(id, home.tool_dir(&file_name(&tool), &file_name(&version)));
            }
        }
    }
    // shortcut: Go e Cargo não dizem qual pacote é de qual projeto, então o cache sai inteiro ou fica;
    // rever quando `cargo clean gc` ou equivalente for estável.
    for (tool, caches) in [("go", ["go-mod", "go-build"].as_slice()), ("rust", &["cargo"])] {
        if !used_tools.iter().any(|t| t.starts_with(&format!("{tool}@"))) {
            garbage
                .caches
                .extend(caches.iter().map(|c| home.dir.join(c)).filter(|p| p.is_dir()));
        }
    }
    // Só lê os nomes; quem apaga é `uv cache clean`. Se o uv mudar o formato, nada é listado.
    for bucket in subdirs(&home.dir.join("uv-cache")) {
        let name = file_name(&bucket);
        if name.starts_with("wheels-") || name.starts_with("sdists-") {
            let names = subdirs(&bucket.join("pypi"))
                .iter()
                .map(|p| file_name(p))
                .collect::<Vec<_>>();
            garbage
                .python_packages
                .extend(names.into_iter().filter(|n| !used_packages.contains(n)));
        }
    }
    Ok(garbage)
}

pub fn gc(home: &Home, dry_run: bool, yes: bool) -> Result<()> {
    let _lock = home.lock(true)?;
    let garbage = find_garbage(home)?;
    let size = |p: &Path| human(disk_usage(p, &mut Some(HashSet::new())));

    println!("Sem uso por nenhum projeto:");
    for dir in &garbage.projects {
        let root = State::load(dir).root;
        println!(
            "  ambiente de {} (o projeto não existe mais): {}",
            if root.is_empty() { "?" } else { &root },
            size(dir)
        );
    }
    for (id, dir) in &garbage.tools {
        println!("  {id}: {}", size(dir));
    }
    if !garbage.tools.is_empty() {
        println!(
            "  instaladores baixados pelo mise: {}",
            size(&home.dir.join("mise-cache"))
        );
    }
    for dir in &garbage.caches {
        println!("  cache {}: {}", file_name(dir), size(dir));
    }
    if !garbage.python_packages.is_empty() {
        let names: Vec<_> = garbage.python_packages.iter().map(String::as_str).collect();
        println!("  pacotes Python no cache: {}", names.join(", "));
    }
    let has_store = home.pnpm_store().is_dir();
    if has_store {
        println!("  pacotes Node sem referência (o pnpm só informa quais são ao remover)");
    }
    if garbage == Garbage::default() && !has_store {
        println!("  nada");
        return Ok(());
    }
    if dry_run {
        println!("\nSimulação: nada foi removido.");
        return Ok(());
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("gc precisa de confirmação. Rode em um terminal ou use --yes.");
        }
        if !confirm("Remover tudo isso?")? {
            println!("Nada foi removido.");
            return Ok(());
        }
    }

    let before = disk_usage(&home.dir, &mut Some(HashSet::new()));
    for dir in &garbage.projects {
        fs::remove_dir_all(dir).with_context(|| format!("não consegui apagar {}", dir.display()))?;
    }
    if !garbage.tools.is_empty() {
        home::run(
            home.mise(&home.projects(), true)
                .arg("uninstall")
                .args(garbage.tools.keys()),
        )?;
        home::run(home.mise(&home.projects(), true).args(["cache", "clear"]))?;
    }
    for dir in &garbage.caches {
        fs::remove_dir_all(dir).with_context(|| format!("não consegui apagar {}", dir.display()))?;
    }
    if home.dir.join("uv-cache").is_dir() {
        if !garbage.python_packages.is_empty() {
            home::run(
                home.uv(&home.dir, true)
                    .args(["cache", "clean"])
                    .args(&garbage.python_packages),
            )?;
        }
        home::run(home.uv(&home.dir, true).args(["cache", "prune"]))?;
    }
    if has_store {
        home::run(node::store_prune(home).current_dir(&home.dir))?;
    }
    let after = disk_usage(&home.dir, &mut Some(HashSet::new()));
    println!("Liberado: {}", human(before.saturating_sub(after)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_versoes_das_ferramentas() {
        assert_eq!(parse_version("2026.12.16 linux-x64 (2026-12-23)"), Some([2026, 12, 16]));
        assert_eq!(parse_version("uv 0.14.0 (x86_64-unknown-linux-gnu)"), Some([0, 14, 0]));
        assert_eq!(parse_version("v22.1.0"), Some([22, 1, 0]));
        assert_eq!(parse_version("sem versão"), None);
    }

    #[test]
    fn hardlink_conta_uma_vez() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), vec![1u8; 100_000]).unwrap();
        let one = disk_usage(d.path(), &mut Some(HashSet::new()));
        fs::hard_link(d.path().join("a"), d.path().join("b")).unwrap();
        assert_eq!(disk_usage(d.path(), &mut Some(HashSet::new())), one);
        assert!(disk_usage(d.path(), &mut None) >= one + 100_000);
    }

    #[test]
    fn gc_preserva_o_que_projeto_vivo_usa() {
        let d = tempfile::tempdir().unwrap();
        let home = Home {
            dir: d.path().join("home"),
        };
        let project = |id: &str, tools: &[&str], alive: bool| {
            let (dir, root) = (home.projects().join(id), d.path().join(id));
            fs::create_dir_all(dir.join("python")).unwrap();
            fs::create_dir_all(&root).unwrap();
            if alive {
                fs::write(root.join(CONFIG_FILE), "").unwrap();
            }
            let tools: Vec<String> = tools.iter().map(|t| t.to_string()).collect();
            let state = State {
                root: root.to_str().unwrap().into(),
                tools,
                ..Default::default()
            };
            fs::write(dir.join("state.toml"), toml::to_string(&state).unwrap()).unwrap();
            fs::write(dir.join("python/uv.lock"), format!("[[package]]\nname = \"so-{id}\"\n")).unwrap();
        };
        project("vivo", &["python@3.12.1"], true);
        project("morto", &["python@3.12.1", "python@3.13.1"], false);
        for v in ["3.12.1", "3.13.1"] {
            fs::create_dir_all(home.tool_dir("python", v)).unwrap();
        }
        std::os::unix::fs::symlink("3.12.1", home.tool_dir("python", "3.12")).unwrap();
        for p in ["so-vivo", "so-morto"] {
            fs::create_dir_all(home.dir.join("uv-cache/wheels-v8/pypi").join(p)).unwrap();
        }
        let g = find_garbage(&home).unwrap();
        assert_eq!(g.projects, [home.projects().join("morto")]);
        assert_eq!(g.tools.keys().collect::<Vec<_>>(), ["python@3.13.1"]);
        assert_eq!(g.python_packages, BTreeSet::from(["so-morto".to_string()]));
    }
}
