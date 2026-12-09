//! pomo: temporizador Pomodoro para o terminal, com registro de focos e estatísticas.

use std::io::{self, Write};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::{Duration, Instant};

use pomo::{descrever, formatar, interpretar, registro, Ciclo, Comando, Config, Fase};

const AJUDA: &str = "\
uso:
  pomo [opções]                 roda o ciclo Pomodoro
  pomo hoje                     minutos de foco de hoje
  pomo semana [dias]            minutos por dia nos últimos N dias (padrão 7)
  pomo estatisticas [dias]      igual a semana, e lista as tarefas mais trabalhadas

opções do ciclo:
  --foco MIN          duração do foco (padrão 25)
  --pausa MIN         pausa curta (padrão 5)
  --pausa-longa MIN   pausa longa (padrão 15)
  --ciclos N          focos até a pausa longa (padrão 4)
  -t, --tarefa TEXTO  rótulo registrado com cada foco concluído
  --silencioso        não emite o sinal sonoro do terminal
  --teste             5s de foco e 2s/3s de pausa, para testar
  -V, --versao        versão
  -h, --ajuda         esta ajuda

Arquivo de dados: $POMO_FILE, ou ~/.local/share/pomo/sessoes.tsv.
Ctrl+C encerra. Só focos completos são registrados.";

fn notificar(texto: &str, silencioso: bool) {
    // notify-send é opcional: sem ele, a notificação vira só texto no terminal.
    let _ = Command::new("notify-send").arg("pomo").arg(texto).status();
    if silencioso {
        println!("{texto}");
    } else {
        println!("\x07{texto}");
    }
}

/// Data local no formato AAAA-MM-DD, via `date`, para não depender de crate de tempo.
fn hoje() -> String {
    Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() == 10)
        .unwrap_or_else(|| "1970-01-01".into())
}

/// Data de N dias atrás (inclusive hoje como dia 0), via `date`.
fn dias_atras(n: u32) -> String {
    Command::new("date")
        .arg(format!("-d{n} days ago"))
        .arg("+%Y-%m-%d")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() == 10)
        .unwrap_or_else(hoje)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match interpretar(&args) {
        Ok(Comando::Ajuda) => {
            println!("{AJUDA}");
            ExitCode::SUCCESS
        }
        Ok(Comando::Versao) => {
            println!("pomo {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Comando::Hoje) => {
            let conteudo = registro::ler(&registro::caminho_padrao()).unwrap_or_default();
            println!(
                "foco hoje: {} min",
                registro::total_do_dia(&conteudo, &hoje())
            );
            ExitCode::SUCCESS
        }
        Ok(Comando::Estatisticas { dias }) => {
            estatisticas(dias);
            ExitCode::SUCCESS
        }
        Ok(Comando::Executar {
            config,
            tarefa,
            silencioso,
        }) => executar(config, tarefa, silencioso),
        Err(msg) => {
            eprintln!("pomo: {msg}");
            ExitCode::from(2)
        }
    }
}

fn estatisticas(dias: u32) {
    let conteudo = registro::ler(&registro::caminho_padrao()).unwrap_or_default();
    let inicio = dias_atras(dias - 1);
    let fim = hoje();
    let por_dia = registro::totais_por_dia(&conteudo);
    let no_periodo: Vec<(&String, &u32)> = por_dia
        .iter()
        .filter(|(d, _)| d.as_str() >= inicio.as_str() && d.as_str() <= fim.as_str())
        .collect();
    let total: u32 = no_periodo.iter().map(|(_, m)| **m).sum();
    println!("foco nos últimos {dias} dias: {total} min");
    let max = no_periodo
        .iter()
        .map(|(_, m)| **m)
        .max()
        .unwrap_or(0)
        .max(1);
    for (data, minutos) in &no_periodo {
        let barras = "█".repeat(((**minutos as f64 / max as f64) * 30.0).round() as usize);
        println!("  {data}  {minutos:>4} min  {barras}");
    }
    let tarefas: Vec<(String, u32)> = registro::totais_por_tarefa(&conteudo);
    if !tarefas.is_empty() {
        println!("\ntarefas (todo o histórico):");
        for (tarefa, minutos) in tarefas.iter().take(10) {
            println!("  {minutos:>5} min  {tarefa}");
        }
    }
}

fn executar(config: Config, tarefa: Option<String>, silencioso: bool) -> ExitCode {
    let mut ciclo = Ciclo::novo(config);
    let arquivo = registro::caminho_padrao();
    println!(
        "pomo iniciado{}. Ctrl+C para sair.",
        tarefa
            .as_deref()
            .map(|t| format!(" · {t}"))
            .unwrap_or_default()
    );
    loop {
        let fase = ciclo.fase;
        let total = ciclo.duracao();
        notificar(&format!("começou: {}", descrever(fase)), silencioso);
        let inicio = Instant::now();
        while inicio.elapsed() < total {
            let restante = total - inicio.elapsed();
            print!("\r{} {:<12}", formatar(restante), descrever(fase));
            let _ = io::stdout().flush();
            thread::sleep(Duration::from_millis(500));
        }
        println!();
        if fase == Fase::Foco {
            let minutos = (total.as_secs() / 60) as u32;
            if let Err(e) = registro::registrar(&arquivo, &hoje(), minutos, tarefa.as_deref()) {
                eprintln!(
                    "aviso: não foi possível registrar o foco em {}: {e}",
                    arquivo.display()
                );
            }
        }
        let proxima = ciclo.avancar();
        notificar(
            &format!(
                "fim de {}. Próximo: {}",
                descrever(fase),
                descrever(proxima)
            ),
            silencioso,
        );
    }
}
