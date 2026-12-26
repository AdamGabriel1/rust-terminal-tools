mod common;
use common::{Tmp, rsh, rsh_in};

#[test]
fn variaveis_e_ambiente() {
    let r = rsh("X=1\necho $X\nprintenv X\nX=2 printenv X\necho $X\nexport X\nprintenv X\n");
    assert_eq!(r.out, "1\n2\n1\n1\n");
    assert_eq!(
        rsh("A='x  y'\necho $A \"$A\"\nB=$A\nexport C=$A\necho \"$B\"\nprintenv C\n").out,
        "x y x  y\nx  y\nx  y\n"
    );
    // As palavras são expandidas antes da atribuição temporária.
    assert_eq!(rsh("X=1\nX=2 echo $X\nHOME=/ cd\npwd\necho $HOME | grep -c /\n").out, "1\n/\n1\n");
}

#[test]
fn status_em_variavel() {
    assert_eq!(
        rsh("false\necho $?\necho $?\nnao_existe_xyz 2>/dev/null\necho $?\nsh -c 'kill -9 $$'\necho $?\n")
            .out,
        "1\n0\n127\n137\n"
    );
}

#[test]
fn comando_vindo_de_variavel_e_palavra_vazia() {
    assert_eq!(rsh("C='echo oi'\n$C\n$NADA echo x\n$NADA\necho $?\n").out, "oi\nx\n0\n");
    assert_eq!(rsh("''\n").code, 127);
}

#[test]
fn globbing() {
    let t = Tmp::new("glob");
    for f in ["b.txt", "a.txt", ".oculto", "c d.txt", "sub/x.rs", "sub2/y.rs"] {
        let p = t.0.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "").unwrap();
    }
    let r = rsh_in(
        &t,
        "printf '%s|' *.txt '*.txt' *.nada .o* */*.rs */ [ab].* sub/../a*\nP='*.rs'\necho sub/$P \"$P\"\n",
    );
    assert_eq!(
        r.out,
        "a.txt|b.txt|c d.txt|*.txt|*.nada|.oculto|sub/x.rs|sub2/y.rs|sub/|sub2/|a.txt|b.txt|sub/../a.txt|sub/x.rs *.rs\n"
    );
}

#[test]
fn til() {
    let r = rsh("HOME=/casa\necho ~ ~/a \"~\"\nP=~/bin:~/x:/y\necho $P\necho ~root\necho ~ninguem_xyz\n");
    assert_eq!(r.out, "/casa /casa/a ~\n/casa/bin:/casa/x:/y\n/root\n~ninguem_xyz\n");
}

#[test]
fn erro_de_expansao_e_claro() {
    let r = rsh("echo $(ls)\necho vivo\n");
    assert_eq!(r.out, "vivo\n");
    assert!(r.err.contains("substituição de comando"));
}
