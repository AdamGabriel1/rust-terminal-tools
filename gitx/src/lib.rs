//! Atalhos sobre o comando `git`. As funções de análise recebem a saída do git
//! como texto, então podem ser testadas sem repositório.

use std::process::Command;

/// Executa `git` com os argumentos dados no diretório atual e devolve a saída.
pub fn git(args: &[&str]) -> Result<String, String> {
    git_em(std::path::Path::new("."), args)
}

/// Executa `git` dentro de `dir`.
pub fn git_em(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let saida = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| format!("não foi possível executar git: {e}"))?;
    if !saida.status.success() {
        return Err(String::from_utf8_lossy(&saida.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&saida.stdout).to_string())
}

#[derive(Debug, Default, PartialEq)]
pub struct Estado {
    pub branch: String,
    pub staged: usize,
    pub modificados: usize,
    pub nao_rastreados: usize,
}

/// Interpreta a saída de `git status --porcelain=v1 -b`.
pub fn analisar_status(saida: &str) -> Estado {
    let mut e = Estado::default();
    for linha in saida.lines() {
        if let Some(resto) = linha.strip_prefix("## ") {
            let nome = resto.split("...").next().unwrap_or(resto);
            // Repositório sem commits: o git escreve "No commits yet on <branch>".
            e.branch = nome
                .trim_start_matches("No commits yet on ")
                .trim_start_matches("No branch yet on ")
                .to_string();
            continue;
        }
        let mut cs = linha.chars();
        let x = cs.next().unwrap_or(' ');
        let y = cs.next().unwrap_or(' ');
        match (x, y) {
            ('?', '?') => e.nao_rastreados += 1,
            _ => {
                if x != ' ' && x != '?' {
                    e.staged += 1;
                }
                if y != ' ' && y != '?' {
                    e.modificados += 1;
                }
            }
        }
    }
    e
}

#[derive(Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub autor: String,
    pub quando: String,
    pub assunto: String,
}

/// Interpreta a saída de `git log --format=%h%x1f%an%x1f%ar%x1f%s`.
pub fn analisar_log(saida: &str) -> Vec<Commit> {
    saida
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\x1f');
            Some(Commit {
                hash: p.next()?.to_string(),
                autor: p.next()?.to_string(),
                quando: p.next()?.to_string(),
                assunto: p.next()?.to_string(),
            })
        })
        .collect()
}

#[derive(Debug, PartialEq)]
pub struct Ramo {
    pub nome: String,
    pub atual: bool,
    pub quando: String,
}

/// Interpreta a saída de `git branch` com campos separados por TAB (git branch não aceita %x).
pub fn analisar_branches(saida: &str) -> Vec<Ramo> {
    saida
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            let marca = p.next()?;
            Some(Ramo {
                atual: marca.trim() == "*",
                nome: p.next()?.to_string(),
                quando: p.next()?.to_string(),
            })
        })
        .collect()
}

pub fn mostrar_status() -> Result<String, String> {
    let e = analisar_status(&git(&["status", "--porcelain=v1", "-b"])?);
    Ok(format!(
        "branch: {}\nstaged: {}  modificados: {}  não rastreados: {}",
        e.branch, e.staged, e.modificados, e.nao_rastreados
    ))
}

/// Commits recentes de `dir`, já analisados.
pub fn commits_em(dir: &std::path::Path, n: usize) -> Result<Vec<Commit>, String> {
    let n_str = n.to_string();
    let saida = git_em(
        dir,
        &["log", "-n", &n_str, "--format=%h%x1f%an%x1f%ar%x1f%s"],
    )?;
    Ok(analisar_log(&saida))
}

/// Ramos de `dir`, já analisados.
pub fn ramos_em(dir: &std::path::Path) -> Result<Vec<Ramo>, String> {
    let saida = git_em(
        dir,
        &[
            "branch",
            "--format=%(HEAD)\t%(refname:short)\t%(committerdate:relative)",
        ],
    )?;
    Ok(analisar_branches(&saida))
}

pub fn mostrar_log(n: usize, autor: Option<&str>) -> Result<String, String> {
    let n_str = n.to_string();
    let autor_arg = autor.map(|a| format!("--author={a}"));
    let mut args = vec!["log", "-n", &n_str, "--format=%h%x1f%an%x1f%ar%x1f%s"];
    if let Some(a) = autor_arg.as_deref() {
        args.push(a);
    }
    let saida = git(&args)?;
    let linhas: Vec<String> = analisar_log(&saida)
        .iter()
        .map(|c| format!("{}  {:<14} {:<16} {}", c.hash, c.autor, c.quando, c.assunto))
        .collect();
    Ok(linhas.join("\n"))
}

pub fn mostrar_branches() -> Result<String, String> {
    let saida = git(&[
        "branch",
        "--format=%(HEAD)\t%(refname:short)\t%(committerdate:relative)",
    ])?;
    Ok(analisar_branches(&saida)
        .iter()
        .map(|r| {
            format!(
                "{} {:<24} {}",
                if r.atual { "*" } else { " " },
                r.nome,
                r.quando
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Branches já mescladas na branch atual, sem contar a atual nem main/master.
/// Não remove nada: só devolve os nomes.
pub fn merged_em(dir: &std::path::Path) -> Result<Vec<String>, String> {
    let saida = git_em(dir, &["branch", "--merged", "--format=%(refname:short)"])?;
    Ok(analisar_merged(&saida))
}

/// Interpreta a saída de `git branch --merged --format=%(refname:short)`.
pub fn analisar_merged(saida: &str) -> Vec<String> {
    saida
        .lines()
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != "main" && *n != "master")
        .map(str::to_string)
        .collect()
}

/// Remove as branches informadas com `git branch -d` (seguro: recusa se não estiver mesclada).
/// Devolve as que foram removidas e as que falharam.
pub fn remover_branches(dir: &std::path::Path, nomes: &[String]) -> (Vec<String>, Vec<String>) {
    let mut ok = Vec::new();
    let mut falhas = Vec::new();
    for n in nomes {
        match git_em(dir, &["branch", "-d", n]) {
            Ok(_) => ok.push(n.clone()),
            Err(_) => falhas.push(n.clone()),
        }
    }
    (ok, falhas)
}

/// Quantidade de commits da branch atual que ainda não estão no upstream.
/// None se a branch não tem upstream.
pub fn commits_nao_enviados(dir: &std::path::Path) -> Option<usize> {
    git_em(dir, &["rev-list", "--count", "@{u}..HEAD"])
        .ok()
        .and_then(|s| s.trim().parse().ok())
}

/// Commit com a mensagem dada, usando só o que já está em stage. Recusa se não houver nada em stage.
pub fn commitar_em(dir: &std::path::Path, mensagem: &str) -> Result<String, String> {
    let mensagem = mensagem.trim();
    if mensagem.is_empty() {
        return Err("a mensagem do commit não pode ser vazia".into());
    }
    let staged = git_em(dir, &["diff", "--cached", "--name-only"])?;
    if staged.trim().is_empty() {
        return Err("nada em stage: use git add antes (gitx não adiciona arquivos sozinho)".into());
    }
    git_em(dir, &["commit", "-m", mensagem])
}

/// Desfaz o último commit mantendo as alterações em stage.
/// Recusa se o commit já estiver no remoto, porque reescreveria histórico público.
/// Sem upstream (repositório só local), é permitido.
pub fn desfazer_ultimo_em(dir: &std::path::Path) -> Result<String, String> {
    if git_em(dir, &["rev-parse", "--verify", "-q", "HEAD~1"]).is_err()
        && git_em(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_err()
    {
        return Err("não há commit para desfazer".into());
    }
    if commits_nao_enviados(dir) == Some(0) {
        return Err(
            "o último commit já está no remoto: desfazer reescreveria histórico público".into(),
        );
    }
    git_em(dir, &["reset", "--soft", "HEAD~1"])?;
    Ok("último commit desfeito; alterações continuam em stage".into())
}

/// Busca as mudanças remotas e atualiza a branch atual somente se for fast-forward.
pub fn sincronizar() -> Result<String, String> {
    git(&["fetch", "--prune"])?;
    let saida = git(&["pull", "--ff-only"])?;
    Ok(saida.trim().to_string())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn status_conta_arquivos() {
        let saida =
            "## main...origin/main [ahead 1]\nM  src/a.rs\n M src/b.rs\nMM c.rs\n?? novo.txt\n";
        let e = analisar_status(saida);
        assert_eq!(e.branch, "main");
        assert_eq!(e.staged, 2);
        assert_eq!(e.modificados, 2);
        assert_eq!(e.nao_rastreados, 1);
    }

    #[test]
    fn status_repositorio_novo() {
        let e = analisar_status("## No commits yet on main\n?? a.txt\n");
        assert_eq!(e.branch, "main");
        assert_eq!(e.nao_rastreados, 1);
        let e = analisar_status("## No branch yet on main\n");
        assert_eq!(e.branch, "main");
    }

    #[test]
    fn log_com_separador() {
        let saida = "a1b2c3\x1fAna\x1f2 dias atrás\x1fcorrige bug\n";
        let c = analisar_log(saida);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].assunto, "corrige bug");
    }

    #[test]
    fn merged_ignora_main_e_vazios() {
        let r = analisar_merged("main\nfeature/x\n\nmaster\n  antiga \n");
        assert_eq!(r, vec!["feature/x".to_string(), "antiga".to_string()]);
    }

    #[test]
    fn branches_marca_a_atual() {
        let saida = "*\tmain\t3 hours ago\n \tfeature/x\tyesterday\n";
        let r = analisar_branches(saida);
        assert!(r[0].atual);
        assert!(!r[1].atual);
        assert_eq!(r[1].nome, "feature/x");
    }
}
