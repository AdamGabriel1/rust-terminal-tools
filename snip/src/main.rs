//! snip: guarda comandos que você usa com frequência, com placeholders, busca e confirmação.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

use snip::{placeholders, preencher, Biblioteca};

const AJUDA: &str = "uso: snip [-f arquivo] <comando>

  list                   lista todos os snippets
  show <nome>            mostra o comando completo
  find <termo>           busca por nome ou comando
  add <nome> <comando>   salva (ou substitui) um snippet
  rm <nome>              remove um snippet
  run <nome>             pede os valores dos {{placeholders}}, mostra e confirma antes de executar
  copy <nome>            pede os valores e copia o comando para a área de transferência
  edit                   abre o arquivo de snippets no $EDITOR

Um comando pode ter placeholders, por exemplo:
  snip add enviar \"scp {{arquivo}} {{usuario}}@{{host}}:/tmp\"

O arquivo padrão é ~/.config/snip/snippets.tsv (ou $SNIP_FILE).";

fn caminho_padrao() -> PathBuf {
    if let Ok(p) = std::env::var("SNIP_FILE") {
        return PathBuf::from(p);
    }
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|_| PathBuf::from("."));
    base.join("snip").join("snippets.tsv")
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut caminho = caminho_padrao();
    if args.first().map(String::as_str) == Some("-f") && args.len() >= 2 {
        caminho = PathBuf::from(&args[1]);
        args.drain(0..2);
    }
    if let Some(parent) = caminho.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    if args.first().map(String::as_str) == Some("edit") {
        return editar(&caminho);
    }

    let mut biblioteca = match Biblioteca::abrir(&caminho) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("snip: {e}");
            return ExitCode::FAILURE;
        }
    };

    let resultado = match args.first().map(String::as_str) {
        None | Some("-h") | Some("--help") => {
            println!("{AJUDA}");
            Ok(())
        }
        Some("list") => {
            listar(&biblioteca.snippets.iter().collect::<Vec<_>>());
            Ok(())
        }
        Some("show") if args.len() == 2 => biblioteca
            .obter(&args[1])
            .map(|s| println!("{}\n{}", s.nome, s.comando))
            .ok_or_else(|| format!("snippet não encontrado: {}", args[1])),
        Some("find") if args.len() == 2 => {
            listar(&biblioteca.buscar(&args[1]));
            Ok(())
        }
        Some("add") if args.len() >= 3 => biblioteca.adicionar(&args[1], &args[2..].join(" ")),
        Some("rm") if args.len() == 2 => biblioteca.remover(&args[1]),
        Some("run") if args.len() == 2 => rodar(&biblioteca, &args[1]),
        Some("copy") if args.len() == 2 => copiar(&biblioteca, &args[1]),
        Some(_) => Err(format!("uso inválido\n\n{AJUDA}")),
    };

    match resultado {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("snip: {e}");
            ExitCode::FAILURE
        }
    }
}

fn listar(snippets: &[&snip::Snippet]) {
    if snippets.is_empty() {
        println!("(nenhum snippet)");
    }
    for s in snippets {
        println!("{:<18} {}", s.nome, s.comando);
    }
}

fn ler_linha(pergunta: &str) -> Result<String, String> {
    print!("{pergunta}");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut resposta = String::new();
    io::stdin()
        .lock()
        .read_line(&mut resposta)
        .map_err(|e| e.to_string())?;
    Ok(resposta.trim_end_matches(['\r', '\n']).to_string())
}

/// Pede o valor de cada placeholder e devolve o comando pronto.
fn preencher_interativo(comando: &str) -> Result<String, String> {
    let mut valores = Vec::new();
    for nome in placeholders(comando) {
        let valor = ler_linha(&format!("{nome}: "))?;
        if valor.is_empty() {
            return Err(format!("valor de '{nome}' não pode ser vazio"));
        }
        valores.push((nome, valor));
    }
    Ok(preencher(comando, &valores))
}

fn rodar(biblioteca: &Biblioteca, nome: &str) -> Result<(), String> {
    let s = biblioteca
        .obter(nome)
        .ok_or_else(|| format!("snippet não encontrado: {nome}"))?;
    let comando = preencher_interativo(&s.comando)?;
    println!("$ {comando}");
    let resposta = ler_linha("executar? [s/N] ")?;
    if !resposta.trim().eq_ignore_ascii_case("s") {
        println!("cancelado");
        return Ok(());
    }
    let status = Command::new("sh")
        .arg("-c")
        .arg(&comando)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("comando terminou com código {:?}", status.code()))
    }
}

/// Copia o comando para a área de transferência usando wl-copy (Wayland), xclip ou xsel.
fn copiar(biblioteca: &Biblioteca, nome: &str) -> Result<(), String> {
    let s = biblioteca
        .obter(nome)
        .ok_or_else(|| format!("snippet não encontrado: {nome}"))?;
    let comando = preencher_interativo(&s.comando)?;
    for (programa, args) in [
        ("wl-copy", vec![]),
        ("xclip", vec!["-selection", "clipboard"]),
        ("xsel", vec!["--clipboard", "--input"]),
    ] {
        let tentativa = Command::new(programa)
            .args(&args)
            .stdin(Stdio::piped())
            .spawn();
        if let Ok(mut filho) = tentativa {
            if let Some(stdin) = filho.stdin.as_mut() {
                stdin
                    .write_all(comando.as_bytes())
                    .map_err(|e| e.to_string())?;
            }
            let _ = filho.wait();
            println!("copiado: {comando}");
            return Ok(());
        }
    }
    Err("nenhum utilitário de área de transferência encontrado (instale wl-clipboard, xclip ou xsel)".into())
}

/// Abre o arquivo de snippets no editor definido em $VISUAL ou $EDITOR.
fn editar(caminho: &std::path::Path) -> ExitCode {
    if !caminho.exists() {
        if let Err(e) = std::fs::write(caminho, "") {
            eprintln!("snip: {e}");
            return ExitCode::FAILURE;
        }
    }
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    match Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(caminho)
        .status()
    {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => {
            eprintln!("snip: o editor terminou com código {:?}", s.code());
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("snip: não foi possível abrir o editor '{editor}': {e}");
            ExitCode::FAILURE
        }
    }
}
