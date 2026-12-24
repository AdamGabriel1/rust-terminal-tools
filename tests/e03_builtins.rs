mod common;
use common::{Tmp, rsh, rsh_in};

#[test]
fn cd_e_pwd() {
    let t = Tmp::new("cd");
    std::fs::create_dir_all(t.0.join("real/sub")).unwrap();
    std::os::unix::fs::symlink(t.0.join("real/sub"), t.0.join("link")).unwrap();
    let d = t.0.display();
    let r = rsh_in(&t, "cd link\npwd\n/bin/pwd -P\ncd ..\npwd\ncd -\ncd nao_existe\npwd\n");
    // `cd ..` sai do link, não do destino dele.
    assert_eq!(r.out, format!("{d}/link\n{d}/real/sub\n{d}\n{d}/link\n{d}/link\n"));
    assert!(r.err.contains("cd: nao_existe: No such file or directory"));
}

#[test]
fn exit_usa_codigo_ou_ultimo_status() {
    assert_eq!(rsh("exit 7\necho nunca\n").code, 7);
    assert_eq!(rsh("exit 7\necho nunca\n").out, "");
    assert_eq!(rsh("false\nexit\n").code, 1);
    assert_eq!(rsh("exit 256\n").code, 0);
    assert_eq!(rsh("exit abc\n").code, 2);
    assert_eq!(rsh("exit 1 2\necho vivo\n").out, "vivo\n");
}

#[test]
fn export_e_unset() {
    let r = rsh("export RSH_X='a b'\nprintenv RSH_X\nunset RSH_X\nprintenv RSH_X\n");
    assert_eq!((r.out.as_str(), r.code), ("a b\n", 1));
    let r = rsh("export 1x=2\n");
    assert_eq!(r.code, 1);
    assert!(r.err.contains("nome inválido"));
    let r = rsh("export RSH_Q=\"it's\"\nexport\n");
    assert!(r.out.contains(r"export RSH_Q='it'\''s'"));
}
