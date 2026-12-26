mod common;
#[path = "common/pty.rs"]
mod pty;
use common::{Tmp, rsh};
use pty::{Pty, children, wait_children};
use std::time::Duration;

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn segundo_plano_sem_terminal() {
    let r = rsh("sleep 5 >/dev/null 2>&1 &\necho livre\njobs\nkill $!\nfalse && true &\necho $?\n");
    assert!(r.out.starts_with("livre\n[1]+ Executando"), "{}", r.out);
    assert!(r.out.ends_with("0\n"), "{}", r.out);
    assert_eq!(rsh("fg\n").code, 1);
    // O comando assíncrono não rouba a entrada do shell.
    assert_eq!(rsh("cat &\nsleep 0.1\necho fim\n").out, "fim\n");
}

#[test]
fn nao_ha_zumbis_nem_threads() {
    let s = "true &\ntrue | false &\n".repeat(20);
    let r = rsh(&format!(
        "{s}sleep 0.2\ntrue\ngrep -l 'State:.Z' /proc/[0-9]*/status 2>/dev/null | xargs -r grep -l \"PPid:.$$\\$\"\ngrep Threads /proc/$$/status\n"
    ));
    assert_eq!(r.out, "Threads:\t1\n");
}

#[test]
fn ctrl_c_mata_o_comando_e_nao_o_shell() {
    let t = Tmp::new("ctrlc");
    let mut p = Pty::start(&t.0);
    p.send("sleep 30; echo nao_devia\r");
    wait_children(p.child.id(), 1, "S");
    let out = p.interrupt();
    assert!(!out.contains("\nnao_devia"), "{out}");
    assert!(p.run("echo st=$?").contains("st=130"));
    // No prompt, só descarta a linha.
    p.send("echo lixo\x03");
    p.wait(pty::PROMPT);
    assert!(p.run("echo ok").contains("ok"));
}

#[test]
fn ctrl_z_bg_fg() {
    let t = Tmp::new("ctrlz");
    let mut p = Pty::start(&t.0);
    p.send("sleep 30 | cat\r");
    wait_children(p.child.id(), 2, "S");
    p.send("\x1a");
    assert!(p.wait(pty::PROMPT).contains("[1]+ Parado       sleep 30 | cat"));
    let kids = wait_children(p.child.id(), 2, "T");
    // Os dois processos do pipeline dividem um grupo, diferente do grupo do shell.
    let pgid = |pid: u32| nix::unistd::getpgid(Some(nix::unistd::Pid::from_raw(pid as i32))).unwrap();
    assert_eq!(pgid(kids[0].0), pgid(kids[1].0));
    assert_ne!(pgid(kids[0].0), pgid(p.child.id()));

    assert!(p.run("bg").contains("[1] sleep 30 | cat &"));
    assert!(p.run("jobs").contains("Executando"));
    wait_children(p.child.id(), 2, "S");
    p.send("fg %1\r");
    p.wait("sleep 30 | cat\r\n");
    sleep(200);
    p.interrupt();
    assert!(!p.run("jobs").contains("[1]"));
    assert!(children(p.child.id()).is_empty());
}

#[test]
fn terminal_volta_ao_shell_e_leitura_em_fundo_para_o_job() {
    let t = Tmp::new("tty");
    let mut p = Pty::start(&t.0);
    // `cat` no fundo tenta ler o terminal e recebe SIGTTIN.
    // O aviso sai no primeiro prompt depois da parada, que pode ser este ou o próximo.
    let mut out = p.run("cat &");
    wait_children(p.child.id(), 1, "T");
    out += &p.run("true");
    assert!(out.contains("Parado"), "{out}");
    p.send("fg\r");
    p.wait("cat\r\n");
    p.send("eco\r");
    p.wait("eco\r\neco");
    p.send("\x04");
    p.wait(pty::PROMPT);
    assert!(p.run("echo st=$?").contains("st=0"));
}

#[test]
fn filho_e_recolhido_com_o_prompt_parado() {
    let t = Tmp::new("zumbi");
    let mut p = Pty::start(&t.0);
    p.run("sleep 1 &");
    wait_children(p.child.id(), 1, "S");
    // Ninguém aperta Enter, e mesmo assim não sobra zumbi.
    wait_children(p.child.id(), 0, "");
    assert!(p.run("true").contains("[1]+ Concluído"));
}

#[test]
fn exit_avisa_sobre_jobs_parados() {
    let t = Tmp::new("exit");
    let mut p = Pty::start(&t.0);
    p.send("sleep 30\r");
    wait_children(p.child.id(), 1, "S");
    p.send("\x1a");
    p.wait(pty::PROMPT);
    assert!(p.run("exit").contains("há jobs parados"));
    p.send("exit 5\r");
    assert_eq!(p.child.wait().unwrap().code(), Some(5));
}

/// Ctrl+C logo depois do Enter, em instantes variados: nunca pode se perder entre o fork e o
/// execve, quando o filho já tem o terminal mas ainda carrega os sinais do shell.
#[test]
fn ctrl_c_durante_a_criacao_do_processo() {
    let t = Tmp::new("corrida");
    let mut p = Pty::start(&t.0);
    for i in 0..150 {
        p.send("sleep 20\r");
        p.wait("\x1b[?2004l");
        std::thread::sleep(Duration::from_micros(i * 10));
        p.interrupt();
    }
}
