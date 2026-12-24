mod common;
use common::rsh;

#[test]
fn e_ou_e_ponto_e_virgula() {
    let r = rsh(
        "true && echo 1 || echo 2; false && echo 3 || echo 4; false || echo 5 && echo 6\ntrue || echo 7 && echo 8\n",
    );
    assert_eq!(r.out, "1\n4\n5\n6\n8\n");
}

#[test]
fn status_atualiza_entre_comandos() {
    assert_eq!(rsh("false; echo $?; false || echo $?; false && true; echo $?\n").out, "1\n1\n1\n");
}

#[test]
fn com_pipes_e_redirecionamento() {
    assert_eq!(
        rsh("echo a | grep -q b || echo nao; ls /nao/ha 2>/dev/null || echo falhou\n").out,
        "nao\nfalhou\n"
    );
}

#[test]
fn erro_de_sintaxe_impede_a_linha_toda() {
    let r = rsh("echo a; && echo b\necho $?\n");
    assert_eq!(r.out, "2\n");
    assert!(r.err.contains("`&&` inesperado"));
}
