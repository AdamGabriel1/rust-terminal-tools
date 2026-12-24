mod common;
#[path = "common/pty.rs"]
mod pty;
use common::Tmp;
use pty::{PROMPT, Pty};

#[test]
fn historico_persiste_entre_sessoes() {
    let t = Tmp::new("hist");
    let mut p = Pty::start(&t.0);
    p.run("echo primeiro");
    p.run(" echo segredo");
    p.send("echo 'duas\r");
    p.wait(PROMPT);
    p.run("linhas'");
    p.send("exit\r");
    p.child.wait().unwrap();

    let file = t.0.join(".rsh_history");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("echo primeiro") && !text.contains("segredo"), "{text}");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    // Seta para cima: exit, depois o comando de duas linhas.
    let mut p = Pty::start(&t.0);
    assert!(p.run("\x1b[A\x1b[A").replace('\r', "").contains("duas\nlinhas"));
}

#[test]
fn edicao_de_linha() {
    let t = Tmp::new("edit");
    let mut p = Pty::start(&t.0);
    // Seta para a esquerda insere no meio; Ctrl+A volta ao início; Ctrl+U apaga.
    assert!(p.run("echo ac\x1b[Db").contains("abc"));
    assert!(p.run("ho fim\x01ec").contains("fim"));
    assert!(p.run("lixo\x15echo limpo").contains("limpo"));
}

#[test]
fn autocompletar() {
    let t = Tmp::new("tab");
    std::fs::write(t.0.join("arquivo longo.txt"), "conteudo\n").unwrap();
    std::fs::create_dir(t.0.join("bin")).unwrap();
    std::fs::write(t.0.join("bin/zz_programa"), "#!/bin/echo\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(t.0.join("bin/zz_programa"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut p = Pty::start(&t.0);
    assert!(p.run("cat arq\t").contains("conteudo"));
    // O PATH alterado dentro do shell vale para o Tab.
    p.run("PATH=$PATH:~/bin");
    assert!(p.run("zz_p\t").contains("bin/zz_programa"));
    assert!(p.run("true; expor\t TAB_OK=sim; printenv TAB_OK").contains("sim"));
}

#[test]
fn continuacao_e_ctrl_c_e_ctrl_d() {
    let t = Tmp::new("cont");
    let mut p = Pty::start(&t.0);
    p.send("echo 'aberto\r");
    p.wait("> ");
    p.send("\x03");
    p.wait(PROMPT);
    assert!(p.run("echo st=$?").contains("st=130"));
    p.run("false");
    p.send("\x04");
    assert_eq!(p.child.wait().unwrap().code(), Some(1));
}

#[test]
fn erros_nao_derrubam_a_sessao() {
    let t = Tmp::new("erros9");
    let mut p = Pty::start(&t.0);
    for l in ["nao_existe_xyz", "|", "cd /nao/ha", "fg", "cat < nada", "echo $(x)", "export 1=2", "fi"] {
        p.run(l);
    }
    assert!(p.run("echo vivo").contains("vivo"));
}
