use std::env;
use std::process::ExitCode;

const AJUDA: &str = "uso: gitx <comando>

  status                    branch e contagem de alterações
  log [n] [--autor nome]    últimos n commits (padrão 10), opcionalmente de um autor
  branches                  lista branches com data do último commit
  limpar [--aplicar]        lista branches já mescladas; só remove com --aplicar
  commit <mensagem>         commita o que já está em stage
  desfazer                  desfaz o último commit, se ainda não foi enviado
  sync                      fetch + pull somente fast-forward";

fn limpar(aplicar: bool) -> Result<String, String> {
    let dir = std::path::Path::new(".");
    let candidatas = gitx::merged_em(dir)?;
    if candidatas.is_empty() {
        return Ok("nenhuma branch mesclada para limpar".into());
    }
    if !aplicar {
        let lista: Vec<String> = candidatas.iter().map(|n| format!("  {n}")).collect();
        return Ok(format!(
            "branches já mescladas (nada foi removido):\n{}\nrode 'gitx limpar --aplicar' para apagar",
            lista.join("\n")
        ));
    }
    let (ok, falhas) = gitx::remover_branches(dir, &candidatas);
    let mut out = format!("removidas: {}", ok.join(", "));
    if !falhas.is_empty() {
        out.push_str(&format!("\nnão removidas: {}", falhas.join(", ")));
    }
    Ok(out)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let resultado = match args.first().map(String::as_str) {
        Some("status") | None => gitx::mostrar_status(),
        Some("log") => {
            let autor = args
                .iter()
                .position(|a| a == "--autor")
                .and_then(|i| args.get(i + 1))
                .cloned();
            let n = args
                .iter()
                .skip(1)
                .find_map(|s| s.parse().ok())
                .unwrap_or(10);
            gitx::mostrar_log(n, autor.as_deref())
        }
        Some("limpar") => limpar(args.iter().any(|a| a == "--aplicar")),
        Some("commit") if args.len() >= 2 => {
            gitx::commitar_em(std::path::Path::new("."), &args[1..].join(" "))
        }
        Some("desfazer") => gitx::desfazer_ultimo_em(std::path::Path::new(".")),
        Some("branches") => gitx::mostrar_branches(),
        Some("sync") => gitx::sincronizar(),
        Some("-h") | Some("--help") => {
            println!("{AJUDA}");
            return ExitCode::SUCCESS;
        }
        Some(outro) => Err(format!("comando desconhecido: {outro}\n\n{AJUDA}")),
    };
    match resultado {
        Ok(texto) => {
            println!("{texto}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("gitx: {e}");
            ExitCode::FAILURE
        }
    }
}
