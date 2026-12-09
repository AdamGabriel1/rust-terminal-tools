//! Testes de integração: criam um repositório Git real em pasta temporária.
use std::path::Path;
use std::process::Command;

fn sh(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "teste")
        .env("GIT_AUTHOR_EMAIL", "teste@example.com")
        .env("GIT_COMMITTER_NAME", "teste")
        .env("GIT_COMMITTER_EMAIL", "teste@example.com")
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?} falhou");
}

#[test]
fn status_log_e_branches_em_repositorio_real() {
    let dir = std::env::temp_dir().join(format!("gitx-int-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "1").unwrap();
    sh(&dir, &["add", "a.txt"]);
    sh(&dir, &["commit", "-q", "-m", "primeiro commit"]);
    std::fs::write(dir.join("b.txt"), "2").unwrap();
    // um arquivo novo sem staged = não rastreado
    let st =
        gitx::analisar_status(&gitx::git_em(&dir, &["status", "--porcelain=v1", "-b"]).unwrap());
    assert_eq!(st.branch, "main");
    assert_eq!(st.nao_rastreados, 1);

    let log = gitx::commits_em(&dir, 5).unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].assunto, "primeiro commit");

    sh(&dir, &["branch", "feature"]);
    let ramos = gitx::ramos_em(&dir).unwrap();
    assert_eq!(ramos.len(), 2);
    assert!(ramos.iter().any(|r| r.nome == "main" && r.atual));
    std::fs::remove_dir_all(&dir).unwrap();
}

fn repo_com_commit(nome: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("gitx-{nome}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "1").unwrap();
    sh(&dir, &["add", "a.txt"]);
    sh(&dir, &["commit", "-q", "-m", "inicial"]);
    dir
}

#[test]
fn commit_recusa_sem_stage_e_aceita_com_stage() {
    let dir = repo_com_commit("commit");
    std::fs::write(dir.join("b.txt"), "2").unwrap();
    assert!(
        gitx::commitar_em(&dir, "nova").is_err(),
        "sem stage não deve commitar"
    );
    sh(&dir, &["add", "b.txt"]);
    gitx::commitar_em(&dir, "nova").unwrap();
    assert_eq!(gitx::commits_em(&dir, 5).unwrap()[0].assunto, "nova");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn desfazer_funciona_so_local_e_recusa_commit_enviado() {
    let dir = repo_com_commit("desfazer");
    // Commit local, sem upstream: pode desfazer.
    std::fs::write(dir.join("b.txt"), "2").unwrap();
    sh(&dir, &["add", "b.txt"]);
    sh(&dir, &["commit", "-q", "-m", "segundo"]);
    gitx::desfazer_ultimo_em(&dir).unwrap();
    assert_eq!(gitx::commits_em(&dir, 5).unwrap().len(), 1);

    // Com remoto e commit já enviado: deve recusar.
    let remoto = dir
        .parent()
        .unwrap()
        .join(format!("gitx-remoto-{}.git", std::process::id()));
    let _ = std::fs::remove_dir_all(&remoto);
    sh(
        dir.parent().unwrap(),
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            remoto.to_str().unwrap(),
        ],
    );
    sh(&dir, &["remote", "add", "origin", remoto.to_str().unwrap()]);
    sh(&dir, &["push", "-q", "-u", "origin", "main"]);
    assert!(
        gitx::desfazer_ultimo_em(&dir).is_err(),
        "commit já enviado não pode ser desfeito"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&remoto).unwrap();
}
