//! niri-status: linha de status para o niri, em texto, JSON (Waybar) ou modelo personalizado.

use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use niri_status::{coletar, formatar, formatar_json, formatar_modelo};

const AJUDA: &str = "uso: niri-status [opções]

  (sem opções)            atualiza no terminal a cada 2 segundos
  --uma-vez               imprime uma linha e sai
  --json                  saída JSON para o módulo custom do Waybar (text, tooltip, class)
  --formato MODELO        modelo com {workspace}, {janela} e {bateria}
                          ex.: --formato \"{workspace} · {janela} · {bateria}\"
  --intervalo SEGUNDOS    intervalo de atualização no modo contínuo (padrão 2)
  -h, --ajuda             esta ajuda

Fora do niri a linha mostra 'niri: sem dados'.";

enum Saida {
    Texto,
    Json,
    Modelo(String),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut uma_vez = false;
    let mut saida = Saida::Texto;
    let mut intervalo = 2u64;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--ajuda" | "--help" => {
                println!("{AJUDA}");
                return ExitCode::SUCCESS;
            }
            "--uma-vez" => uma_vez = true,
            "--json" => saida = Saida::Json,
            "--formato" => match it.next() {
                Some(m) => saida = Saida::Modelo(m.clone()),
                None => return erro("--formato precisa de um modelo"),
            },
            "--intervalo" => match it
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|n| *n >= 1)
            {
                Some(n) => intervalo = n,
                None => return erro("--intervalo precisa de um número de segundos (1 ou mais)"),
            },
            outro => return erro(&format!("opção desconhecida: {outro} (use -h)")),
        }
    }

    let linha = |s: &niri_status::Status| match &saida {
        Saida::Texto => formatar(s),
        Saida::Json => formatar_json(s),
        Saida::Modelo(m) => formatar_modelo(s, m),
    };

    if uma_vez || matches!(saida, Saida::Json) {
        println!("{}", linha(&coletar()));
        return ExitCode::SUCCESS;
    }
    loop {
        print!("\r{}\x1b[K", linha(&coletar()));
        let _ = std::io::Write::flush(&mut std::io::stdout());
        thread::sleep(Duration::from_secs(intervalo));
    }
}

fn erro(msg: &str) -> ExitCode {
    eprintln!("niri-status: {msg}");
    ExitCode::from(2)
}
