mod common;
use common::{Tmp, rsh, rsh_in};

#[test]
fn executa_pelo_path_e_por_caminho() {
    let r = rsh("echo ola mundo\n/bin/echo direto\n");
    assert_eq!(r.out, "ola mundo\ndireto\n");
    assert_eq!(r.code, 0);
}

#[test]
fn comando_inexistente_da_127_e_o_shell_continua() {
    let r = rsh("nao_existe_xyz\necho segue\n");
    assert_eq!(r.out, "segue\n");
    assert!(r.err.contains("nao_existe_xyz: comando não encontrado"));
    assert_eq!(rsh("nao_existe_xyz\n").code, 127);
}

#[test]
fn sem_permissao_e_diretorio_dao_126() {
    let t = Tmp::new("perm");
    std::fs::write(t.0.join("arq"), "x").unwrap();
    assert_eq!(rsh_in(&t, "./arq\n").code, 126);
    assert_eq!(rsh("/tmp\n").code, 126);
}

#[test]
fn status_do_ultimo_comando() {
    assert_eq!(rsh("false\n").code, 1);
    assert_eq!(rsh("false\ntrue\n").code, 0);
}
