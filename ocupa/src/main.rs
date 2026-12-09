//! ocupa: mostra o que mais ocupa espaço em uma pasta, em texto ou JSON.

use std::path::PathBuf;
use std::process::ExitCode;

use ocupa::{itens, relatorio_json, relatorio_texto, Opcoes};

const AJUDA: &str = "\
uso: ocupa [pasta] [opções]

Mostra os itens que mais ocupam espaço dentro da pasta (padrão: diretório atual).

opções:
  -n N              quantos itens mostrar (padrão 15)
  -p N              profundidade da árvore (padrão 1; 2 mostra filhos das pastas, etc.)
  -a, --aparente    usa o tamanho aparente em vez do espaço alocado no disco
  -x, --um-fs       não entra em outros sistemas de arquivos (pontos de montagem)
  --ignorar a,b     nomes a pular, separados por vírgula (ex.: node_modules,target)
  --json            saída em JSON
  -V, --versao      mostra a versão
  -h, --ajuda       mostra esta ajuda

Por padrão o tamanho é o espaço alocado (como `du`): hardlinks contam uma vez e
links simbólicos não são seguidos. Itens sem permissão de leitura são ignorados.";

fn main() -> ExitCode {
    match executar(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("ocupa: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn valor<I: Iterator<Item = String>>(args: &mut I, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{flag} precisa de um valor"))
}

fn executar(args: Vec<String>) -> Result<(), String> {
    let mut pasta = PathBuf::from(".");
    let mut n: usize = 15;
    let mut profundidade: usize = 1;
    let mut op = Opcoes::default();
    let mut json = false;
    let mut args = args.into_iter();

    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--ajuda" | "--help" => {
                println!("{AJUDA}");
                return Ok(());
            }
            "-V" | "--versao" => {
                println!("ocupa {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-n" => {
                n = valor(&mut args, "-n")?
                    .parse()
                    .map_err(|_| "-n precisa de um número".to_string())?
            }
            "-p" | "--profundidade" => {
                profundidade = valor(&mut args, "-p")?
                    .parse()
                    .map_err(|_| "-p precisa de um número".to_string())?;
                if profundidade == 0 {
                    return Err("-p deve ser pelo menos 1".into());
                }
            }
            "-a" | "--aparente" => op.aparente = true,
            "-x" | "--um-fs" => op.um_filesystem = true,
            "--ignorar" => {
                op.ignorar = valor(&mut args, "--ignorar")?
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
            "--json" => json = true,
            outro if outro.starts_with('-') => {
                return Err(format!("opção desconhecida: {outro} (use -h)"))
            }
            outro => pasta = PathBuf::from(outro),
        }
    }

    let lista =
        itens(&pasta, n, profundidade, &op).map_err(|e| format!("{}: {e}", pasta.display()))?;
    if json {
        println!("{}", relatorio_json(&pasta, &lista));
    } else {
        print!("{}", relatorio_texto(&pasta, &lista));
    }
    Ok(())
}
