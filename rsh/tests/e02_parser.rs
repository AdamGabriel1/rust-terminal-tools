mod common;
use common::rsh;

#[test]
fn aspas_chegam_ao_programa() {
    let r = rsh("printf '[%s]' 'a  b' \"c 'd'\" e\\ f '' \"\"x\n");
    assert_eq!(r.out, "[a  b][c 'd'][e f][][x]");
}

#[test]
fn aspas_abertas_continuam_na_linha_seguinte() {
    assert_eq!(rsh("echo 'a\nb'\necho c \\\nd\n").out, "a\nb\nc d\n");
}

#[test]
fn erro_de_sintaxe_nao_derruba() {
    let r = rsh("echo (\necho vivo\n");
    assert_eq!(r.out, "vivo\n");
    assert!(r.err.contains("linha 1, coluna 6"), "{}", r.err);
    let r = rsh("echo 'aberto\n");
    assert_eq!(r.code, 2);
    assert!(r.err.contains("aspas simples sem fechamento"));
}
