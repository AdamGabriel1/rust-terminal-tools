mod common;
#[path = "common/pty.rs"]
mod pty;
use common::{Tmp, feed, rsh_c};
use std::process::Command;

fn file(t: &Tmp, name: &str, text: &str, args: &[&str]) -> common::Out {
    std::fs::write(t.0.join(name), text).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_rsh"));
    c.current_dir(&t.0).env("PWD", &t.0).arg(name).args(args);
    feed(c, "")
}

#[test]
fn arquivo_com_parametros() {
    let t = Tmp::new("script");
    let r = file(
        &t,
        "s.sh",
        "#!/usr/bin/env rsh\necho $0 $# \"$2\"\nfor a; do echo \"<$a>\"; done\nexit 3\n",
        &["um", "do is"],
    );
    assert_eq!((r.out.as_str(), r.code), ("s.sh 2 do is\n<um>\n<do is>\n", 3));
}

#[test]
fn opcao_c() {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rsh"));
    c.args(["-c", "echo $0 $1", "nome", "arg"]);
    assert_eq!(feed(c, "").out, "nome arg\n");
    let mut c = Command::new(env!("CARGO_BIN_EXE_rsh"));
    c.arg("-c");
    assert_eq!(feed(c, "").code, 2);
    let mut c = Command::new(env!("CARGO_BIN_EXE_rsh"));
    c.arg("/nao/ha.sh");
    assert_eq!(feed(c, "").code, 127);
}

#[test]
fn se_enquanto_para() {
    let r = rsh_c(
        "for i in 1 2 3; do\n if [ $i = 2 ]; then echo dois\n elif test $i = 3; then echo tres; else echo outro; fi\ndone",
    );
    assert_eq!(r.out, "outro\ndois\ntres\n");
    let t = Tmp::new("while");
    let r = common::rsh_in(
        &t,
        "while ! test -e abc; do\n if test -e ab; then >abc; elif test -e a; then >ab; else >a; fi\ndone; ls\n",
    );
    assert_eq!(r.out, "a\nab\nabc\n");
}

#[test]
fn break_e_continue() {
    let r = rsh_c(
        "for i in a b c; do for j in 1 2 3; do test $j = 2 && continue 2; test $i = c && break 2; echo $i$j; done; done; echo $?",
    );
    assert_eq!(r.out, "a1\nb1\n0\n");
    assert!(rsh_c("break; echo vivo").out.contains("vivo"));
}

#[test]
fn laco_com_pipe_e_redirecionamento() {
    let t = Tmp::new("laco");
    let r = common::rsh_in(
        &t,
        "for i in 3 1 2; do echo $i; done | sort > f\nwhile true; do cat; break; done < f\nif true; then echo x; fi >g\ncat g\n",
    );
    assert_eq!(r.out, "1\n2\n3\nx\n");
}

#[test]
fn erro_de_sintaxe_roda_o_que_veio_antes_e_para() {
    let t = Tmp::new("sint");
    let r = file(&t, "s.sh", "echo antes\n\nif true; then fi\necho depois\n", &[]);
    assert_eq!((r.out.as_str(), r.code), ("antes\n", 2));
    assert!(r.err.contains("linha 3, coluna 15"), "{}", r.err);
    let r = file(&t, "s.sh", "echo a\nwhile true; do\necho b\n", &[]);
    assert!(r.err.contains("falta `done`") && r.code == 2);
}

#[test]
fn script_sem_shebang_roda_no_proprio_rsh() {
    let t = Tmp::new("shebang");
    let p = t.0.join("s");
    std::fs::write(&p, "echo $1; cat /proc/$$/comm\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = common::rsh_in(&t, "./s oi\n");
    assert_eq!(r.out, "oi\nexe\n");
    std::fs::write(&p, [0u8, 159, 146, 150]).unwrap();
    assert_eq!(common::rsh_in(&t, "./s\n").code, 126);
}

#[test]
fn ctrl_c_e_ctrl_z_encerram_laco() {
    let t = Tmp::new("lacoc");
    let mut p = pty::Pty::start(&t.0);
    for (script, key) in [
        ("while true; do sleep 30; done; echo depois", "\x03"),
        ("while cd .; do cd .; done", "\x03"),
        ("while true; do sleep 30; done", "\x1a"),
    ] {
        p.send(&format!("{script}\r"));
        std::thread::sleep(std::time::Duration::from_millis(300));
        if key == "\x03" {
            p.interrupt();
        } else {
            p.send(key);
            p.wait(pty::PROMPT);
        }
        assert!(p.run("echo vivo").contains("vivo"), "{script}");
    }
}

/// Mesmo script no rsh e no sh do sistema: saída e status têm de ser iguais.
#[test]
fn comportamento_igual_ao_sh() {
    let scripts = [
        r#"printf '[%s]' a"b c"'d e'\ f "" '' "$HOME" "\$HOME" '\n' "\\" "\a""#,
        "A='x  y'; printf '[%s]' $A \"$A\" pre$A'pos' \"$NADA\" $NADA",
        "A=' x '; printf '[%s]' a${A}b",
        "A='a b'; B=$A; printf '[%s]' \"$B\"; for i in $A $A; do printf '(%s)' $i; done",
        "false; echo $?; ! false; echo $?; ! true; echo $?; ! false | true; echo $?",
        "true && false || echo a && echo b; false && echo c; echo $?",
        "false || true && echo x; echo $?",
        "nao_existe_xyz; echo $?; /tmp; echo $?; /etc/passwd; echo $?",
        "sh -c 'kill -TERM $$'; echo $?; sh -c 'exit 300'; echo $?",
        "exit 3 | exit 4; echo $?; true | false; echo $?",
        "X=1; X=2 | true; echo $X; X=3 true; echo $X; X=4; echo $X",
        "echo a >f; echo b >>f; cat <f; cat <f >g 2>&1; cat g; cat <nada || echo falhou",
        "ls nada 2>&1 >/dev/null | wc -l; ls nada >/dev/null 2>&1; echo $?",
        "echo x >&2 2>/dev/null; { true; } 2>/dev/null || true",
        "cd /usr/bin; pwd; cd ..; pwd; cd - >/dev/null; pwd; echo $OLDPWD; cd /nao_ha || echo falhou; pwd",
        "cd /usr/./lib/../bin/; pwd; echo $PWD",
        "touch b a .c 'd e'; echo *; echo .[!.]*; echo '*' \\*; echo *z*; echo [ab]; echo [!a]*; echo ./*",
        "mkdir -p d/e; touch d/e/x d/y; echo d/*; echo */*/x; echo */; echo d/e/..",
        "A='*'; touch q; echo $A \"$A\"; B=*; echo \"$B\"",
        "HOME=/h; echo ~ ~/x \"~\" a~ ~/'b c'; A=~/b:~/c; echo $A",
        "if false; then echo 1; fi; echo $?; if false; then :; elif true; then echo 2; else echo 3; fi",
        "for i in; do echo x; done; echo $?; for i in 1 2; do false; done; echo $?; echo $i",
        "while false; do echo x; done; echo $?; for i in 1 2 3; do test $i = 2 && break; echo $i; done; echo $?",
        "for i in 1 2 3; do test $i = 2 && continue; echo $i; done",
        "export A=1; sh -c 'echo $A'; B=2; sh -c 'echo [$B]'; unset A; sh -c 'echo [$A]'; export B; sh -c 'echo $B'",
        "echo a#b # comentario\necho c\\\nd; echo \"e\\\nf\"; echo 'g\nh'",
        "echo a |\n cat &&\n echo b ||\n echo c",
        "echo $#; echo \"$@\" | wc -l; echo ${HOME}x | grep -c x; echo $; echo \"$\"; echo a$",
        "true & echo $?; false; echo $?",
        "exit",
        "false; exit",
        "exit 7; echo nunca",
        "echo if then; for in in in; do echo $in; done",
        "echo antes\necho )",
        "echo 2>f 1; cat f; echo a2>f; cat f; echo 'x'>f; cat f",
    ];
    // Divergências conhecidas e documentadas: `:` e `{ }` não existem no rsh.
    let skip = |s: &str| s.contains(":;") || s.contains("{ ");
    let mut diffs = String::new();
    for s in scripts.into_iter().filter(|s| !skip(s)) {
        let run = |shell: &str| {
            let t = Tmp::new("cmp");
            let mut c = Command::new(shell);
            c.current_dir(&t.0).env("PWD", &t.0).env("LC_ALL", "C").args(["-c", s]);
            let r = feed(c, "");
            (r.out, r.code)
        };
        let ours = run(env!("CARGO_BIN_EXE_rsh"));
        for shell in ["/bin/sh", "/usr/bin/dash", "/bin/bash"] {
            if std::path::Path::new(shell).exists() && run(shell) != ours {
                diffs += &format!("{s}\n  rsh: {ours:?}\n  {shell}: {:?}\n", run(shell));
            }
        }
    }
    assert!(diffs.is_empty(), "\n{diffs}");
}

#[test]
fn script_morre_quando_o_leitor_do_pipe_some() {
    let rsh = env!("CARGO_BIN_EXE_rsh");
    let mut c = Command::new("timeout");
    c.args(["5", rsh, "-c", &format!("{rsh} -c 'while true; do pwd; done' | head -n 1 | wc -l")]);
    let r = feed(c, "");
    assert_eq!((r.out.trim(), r.code, r.err.as_str()), ("1", 0, ""));
}

#[test]
fn escrita_que_falhou_nao_reaparece_depois() {
    let r = rsh_c("cd /; pwd >/dev/full; echo $?; cd /tmp; pwd");
    assert_eq!(r.out, "1\n/tmp\n");
    assert!(r.err.contains("No space left"));
}
