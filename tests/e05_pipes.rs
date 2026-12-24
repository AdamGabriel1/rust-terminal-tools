mod common;
use common::{Tmp, rsh, rsh_in};

#[test]
fn varios_comandos() {
    assert_eq!(rsh("printf '3\\n1\\n2\\n1\\n' | sort | uniq | tr '\\n' ,\n").out, "1,2,3,");
    let long = format!("printf x{}\n", " | cat".repeat(200));
    assert_eq!(rsh(&long).out, "x");
}

#[test]
fn volume_maior_que_o_buffer_do_pipe() {
    // 1 MB passa dos 64 KB do pipe: os processos precisam rodar ao mesmo tempo.
    assert_eq!(rsh("head -c 1000000 /dev/zero | cat | wc -c\n").out.trim(), "1000000");
}

#[test]
fn escritor_infinito_morre_com_sigpipe() {
    assert_eq!(rsh("yes | head -n 2\n").out, "y\ny\n");
}

#[test]
fn status_vem_do_ultimo() {
    assert_eq!(rsh("false | true\n").code, 0);
    assert_eq!(rsh("true | false\n").code, 1);
    assert_eq!(rsh("true | nao_existe_xyz\n").code, 127);
    assert_eq!(rsh("exit 3 | exit 4\necho vivo\n").out, "vivo\n");
}

#[test]
fn builtin_no_pipe_roda_em_subprocesso() {
    let t = Tmp::new("pipe");
    let r = rsh_in(&t, "cd / | cat\npwd\npwd | cat\nls nao_ha 2>&1 | wc -l\n");
    let d = t.0.display();
    assert_eq!(r.out, format!("{d}\n{d}\n1\n"));
}

#[test]
fn nao_vaza_descritor() {
    let s = "true | true | cat\nls nao_ha 2>/dev/null | cat\npwd | cat >/dev/null\n".repeat(20);
    let r = rsh(&format!("{s}ls /proc/self/fd\n"));
    assert_eq!(r.out, "0\n1\n2\n3\n");
}

#[test]
fn nao_vaza_descritor_em_lacos() {
    let r = rsh(
        "for a in 1 2 3 4 5 6 7 8 9; do for b in 1 2 3 4 5; do cd . >/dev/null 2>&1; true | cd . ; done >/dev/null; done; ls /proc/$$/fd\n",
    );
    assert_eq!(r.out, "0\n1\n2\n");
}
