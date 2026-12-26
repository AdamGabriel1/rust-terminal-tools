//! Comandos internos: precisam rodar no próprio shell porque alteram o estado dele.

use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use nix::errno::Errno;

use crate::shell::{Flow, Shell, Unwind, Var, is_name};
use crate::{err, jobs};

pub type Builtin = fn(&mut Shell, &[String]) -> Flow;

pub const BUILTINS: &[(&str, Builtin)] = &[
    ("bg", jobs::bg),
    ("break", |sh, args| leave_loop(sh, "break", args, Unwind::Break)),
    ("cd", cd),
    ("continue", |sh, args| leave_loop(sh, "continue", args, Unwind::Continue)),
    ("exit", exit),
    ("export", export),
    ("fg", jobs::fg),
    ("jobs", jobs::jobs),
    ("pwd", pwd),
    ("unset", unset),
];

pub fn find(name: &str) -> Option<Builtin> {
    BUILTINS.iter().find(|(n, _)| *n == name).map(|&(_, f)| f)
}

/// Escreve em stdout sem buffer. O da biblioteca padrão guardaria os bytes de uma escrita
/// que falhou e os soltaria depois, já com o descritor 1 apontando para outro lugar.
pub fn print(name: &str, mut bytes: &[u8]) -> i32 {
    while !bytes.is_empty() {
        match nix::unistd::write(std::io::stdout(), bytes) {
            Ok(n) => bytes = &bytes[n..],
            Err(Errno::EINTR) => {}
            Err(e) => {
                err!("{name}: escrita: {}", e.desc());
                return 1;
            }
        }
    }
    0
}

/// Resolve `.` e `..` pelo texto, como `cd -L` em POSIX: sair de um link simbólico
/// volta ao diretório onde o link está.
fn logical(base: &Path, dir: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in base.join(dir).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
            _ => {}
        }
    }
    out
}

fn cd(sh: &mut Shell, args: &[String]) -> Flow {
    let (dir, show) = match args {
        [] => (sh.get("HOME").map(String::from).ok_or("HOME não definida"), false),
        [d] if d == "-" => (sh.get("OLDPWD").map(String::from).ok_or("OLDPWD não definida"), true),
        [d] => (Ok(d.clone()), false),
        _ => (Err("argumentos demais"), false),
    };
    let dir = match dir {
        Ok(d) => d,
        Err(e) => {
            err!("cd: {e}");
            return Ok(1);
        }
    };
    if dir.is_empty() {
        return Ok(0);
    }
    let new = logical(&sh.cwd, Path::new(&dir));
    if let Err(e) = nix::unistd::chdir(&new) {
        err!("cd: {dir}: {}", e.desc());
        return Ok(1);
    }
    let old = std::mem::replace(&mut sh.cwd, new);
    sh.set("OLDPWD", old.to_string_lossy().into_owned());
    sh.set("PWD", sh.cwd.to_string_lossy().into_owned());
    if show { pwd(sh, &[]) } else { Ok(0) }
}

fn pwd(sh: &mut Shell, _: &[String]) -> Flow {
    let mut line = sh.cwd.as_os_str().as_bytes().to_vec();
    line.push(b'\n');
    Ok(print("pwd", &line))
}

/// Primeira tentativa de sair com jobs parados só avisa; a segunda sai.
pub fn may_exit(sh: &mut Shell) -> bool {
    if sh.interactive && sh.has_stopped_jobs() && !sh.exit_warned {
        err!("há jobs parados (repita para sair mesmo assim)");
        sh.exit_warned = true;
        return false;
    }
    true
}

fn exit(sh: &mut Shell, args: &[String]) -> Flow {
    if !may_exit(sh) {
        return Ok(1);
    }
    match args {
        [] => Err(Unwind::Exit(sh.status)),
        [n] => match n.parse::<i32>() {
            Ok(n) => Err(Unwind::Exit(n & 0xff)),
            Err(_) => {
                err!("exit: {n}: é preciso um número");
                Err(Unwind::Exit(2))
            }
        },
        _ => {
            err!("exit: argumentos demais");
            Ok(1)
        }
    }
}

fn export(sh: &mut Shell, args: &[String]) -> Flow {
    if args.is_empty() || args == ["-p"] {
        let mut text = String::new();
        for (k, v) in sh.vars.iter().filter(|(_, v)| v.exported) {
            text += &match &v.value {
                Some(v) => format!("export {k}='{}'\n", v.replace('\'', r"'\''")),
                None => format!("export {k}\n"),
            };
        }
        return Ok(print("export", text.as_bytes()));
    }
    let mut status = 0;
    for a in args {
        let (name, value) = match a.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (a.as_str(), None),
        };
        if !is_name(name) {
            err!("export: {a}: nome inválido");
            status = 1;
            continue;
        }
        let var = sh.vars.entry(name.into()).or_insert(Var { value: None, exported: true });
        var.exported = true;
        if let Some(v) = value {
            var.value = Some(v.into());
        }
    }
    Ok(status)
}

fn unset(sh: &mut Shell, args: &[String]) -> Flow {
    let mut status = 0;
    for a in args.iter().skip_while(|a| *a == "-v") {
        if is_name(a) {
            sh.vars.remove(a);
        } else {
            err!("unset: {a}: nome inválido");
            status = 1;
        }
    }
    Ok(status)
}

fn leave_loop(sh: &mut Shell, name: &str, args: &[String], unwind: fn(usize) -> Unwind) -> Flow {
    let levels = match args {
        [] => Some(1),
        [n] => n.parse().ok().filter(|&n| n > 0),
        _ => None,
    };
    match levels {
        Some(_) if sh.loop_depth == 0 => err!("{name}: só faz sentido dentro de um laço"),
        Some(n) => return Err(unwind(n.min(sh.loop_depth))),
        None => err!("{name}: é preciso um número maior que zero"),
    }
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caminho_logico() {
        let l = |a: &str, b: &str| logical(Path::new(a), Path::new(b)).display().to_string();
        assert_eq!(l("/a/b", "../c"), "/a/c");
        assert_eq!(l("/a", "../../.."), "/");
        assert_eq!(l("/a", "/x/./y/"), "/x/y");
    }
}
