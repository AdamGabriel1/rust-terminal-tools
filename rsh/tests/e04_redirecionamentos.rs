mod common;
use common::{Tmp, rsh_in};

fn read(t: &Tmp, f: &str) -> String {
    std::fs::read_to_string(t.0.join(f)).unwrap()
}

#[test]
fn entrada_saida_e_acrescimo() {
    let t = Tmp::new("redir");
    let r = rsh_in(&t, "echo um >f\necho dois >> f\ncat < f\necho tres > f\n");
    assert_eq!(r.out, "um\ndois\n");
    assert_eq!(read(&t, "f"), "tres\n");
}

#[test]
fn stderr_e_ordem_do_dup() {
    let t = Tmp::new("dup");
    let r = rsh_in(&t, "ls nao_ha 2>e\nls nao_ha >junto 2>&1\nls nao_ha 2>&1 >vazio\n");
    assert!(read(&t, "e").contains("nao_ha"));
    assert!(read(&t, "junto").contains("nao_ha"));
    // Aqui 2 copia o stdout original, antes de ele ir para o arquivo.
    assert!(r.out.contains("nao_ha"));
    assert_eq!(read(&t, "vazio"), "");
}

#[test]
fn builtin_redirecionado_devolve_os_descritores() {
    let t = Tmp::new("builtin");
    let r = rsh_in(&t, "pwd > f\npwd 3>g\necho volta\n>novo\ncd /nao/ha 2>err\n");
    let d = format!("{}\n", t.0.display());
    assert_eq!(read(&t, "f"), d);
    assert_eq!(r.out, format!("{d}volta\n"));
    assert_eq!(read(&t, "novo"), "");
    assert!(read(&t, "err").contains("/nao/ha"));
    assert_eq!(r.err.matches("cd:").count(), 0);
}

#[test]
fn erros_nao_derrubam() {
    let t = Tmp::new("erros");
    let r = rsh_in(&t, "cat < nao_ha\npwd > /nao/ha\necho x 2>&7\necho vivo\n");
    assert_eq!(r.out, "vivo\n");
    assert!(r.err.contains("nao_ha: No such file"));
    assert!(r.err.contains("7: Bad file number") || r.err.contains("7: Bad file descriptor"), "{}", r.err);
}

#[test]
fn filho_so_recebe_os_descritores_pedidos() {
    let t = Tmp::new("fds");
    // O descritor extra é o do próprio diretório aberto pelo ls.
    let r = rsh_in(&t, "ls /proc/self/fd\nls /proc/self/fd 5>x\npwd >y\nls /proc/self/fd\n");
    assert_eq!(r.out, "0\n1\n2\n3\n0\n1\n2\n3\n5\n0\n1\n2\n3\n");
}
