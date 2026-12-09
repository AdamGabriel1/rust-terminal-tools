//! Pomodoro para o terminal: máquina de estados do ciclo, registro de focos e estatísticas.

use std::time::Duration;

/// Fases do ciclo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fase {
    Foco,
    PausaCurta,
    PausaLonga,
}

/// Durações e tamanho do ciclo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub foco: Duration,
    pub pausa_curta: Duration,
    pub pausa_longa: Duration,
    /// Depois de quantos focos vem a pausa longa.
    pub focos_ate_pausa_longa: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            foco: Duration::from_secs(25 * 60),
            pausa_curta: Duration::from_secs(5 * 60),
            pausa_longa: Duration::from_secs(15 * 60),
            focos_ate_pausa_longa: 4,
        }
    }
}

/// Estado do ciclo em andamento.
#[derive(Debug)]
pub struct Ciclo {
    pub config: Config,
    pub fase: Fase,
    /// Focos concluídos desde o início.
    pub focos_concluidos: u32,
}

impl Ciclo {
    pub fn novo(config: Config) -> Self {
        Self {
            config,
            fase: Fase::Foco,
            focos_concluidos: 0,
        }
    }

    pub fn duracao(&self) -> Duration {
        match self.fase {
            Fase::Foco => self.config.foco,
            Fase::PausaCurta => self.config.pausa_curta,
            Fase::PausaLonga => self.config.pausa_longa,
        }
    }

    /// Chamado quando a fase atual termina. Devolve a próxima fase.
    pub fn avancar(&mut self) -> Fase {
        self.fase = match self.fase {
            Fase::Foco => {
                self.focos_concluidos += 1;
                if self
                    .focos_concluidos
                    .is_multiple_of(self.config.focos_ate_pausa_longa)
                {
                    Fase::PausaLonga
                } else {
                    Fase::PausaCurta
                }
            }
            Fase::PausaCurta | Fase::PausaLonga => Fase::Foco,
        };
        self.fase
    }
}

pub fn descrever(fase: Fase) -> &'static str {
    match fase {
        Fase::Foco => "foco",
        Fase::PausaCurta => "pausa curta",
        Fase::PausaLonga => "pausa longa",
    }
}

/// Formata uma duração como MM:SS (ou HH:MM:SS se passar de uma hora).
pub fn formatar(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Opções lidas da linha de comando.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Comando {
    /// Roda o temporizador com a configuração e o rótulo da tarefa, se houver.
    Executar {
        config: Config,
        tarefa: Option<String>,
        silencioso: bool,
    },
    /// Minutos de foco de hoje.
    Hoje,
    /// Minutos de foco por dia nos últimos N dias (padrão 7).
    Estatisticas {
        dias: u32,
    },
    Ajuda,
    Versao,
}

/// Interpreta os argumentos. Não toca em disco nem em rede.
pub fn interpretar(args: &[String]) -> Result<Comando, String> {
    match args.first().map(String::as_str) {
        Some("hoje") => return Ok(Comando::Hoje),
        Some("estatisticas") | Some("semana") => {
            let dias = match args.get(1) {
                Some(n) => n
                    .parse::<u32>()
                    .ok()
                    .filter(|d| (1..=366).contains(d))
                    .ok_or("estatisticas: use um número de dias entre 1 e 366")?,
                None => 7,
            };
            return Ok(Comando::Estatisticas { dias });
        }
        Some("-h") | Some("--ajuda") | Some("--help") => return Ok(Comando::Ajuda),
        Some("-V") | Some("--versao") => return Ok(Comando::Versao),
        _ => {}
    }

    let mut config = Config::default();
    let mut tarefa = None;
    let mut silencioso = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut valor = |nome: &str| -> Result<String, String> {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{nome} precisa de um valor"))
        };
        match a.as_str() {
            "--foco" => config.foco = minutos(&valor("--foco")?, "--foco")?,
            "--pausa" => config.pausa_curta = minutos(&valor("--pausa")?, "--pausa")?,
            "--pausa-longa" => {
                config.pausa_longa = minutos(&valor("--pausa-longa")?, "--pausa-longa")?
            }
            "--ciclos" => {
                let v = valor("--ciclos")?;
                config.focos_ate_pausa_longa = v
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or("--ciclos deve ser um número maior que zero")?;
            }
            "-t" | "--tarefa" => {
                let v = valor("-t")?.trim().to_string();
                if !v.is_empty() {
                    tarefa = Some(v);
                }
            }
            "--teste" => {
                config.foco = Duration::from_secs(5);
                config.pausa_curta = Duration::from_secs(2);
                config.pausa_longa = Duration::from_secs(3);
            }
            "--silencioso" => silencioso = true,
            outro => return Err(format!("opção desconhecida: {outro} (use -h)")),
        }
    }
    Ok(Comando::Executar {
        config,
        tarefa,
        silencioso,
    })
}

fn minutos(v: &str, nome: &str) -> Result<Duration, String> {
    v.parse::<u64>()
        .ok()
        .filter(|m| (1..=600).contains(m))
        .map(|m| Duration::from_secs(m * 60))
        .ok_or_else(|| format!("{nome} deve ser um número de minutos entre 1 e 600"))
}

/// Registro de focos concluídos. Formato por linha: `AAAA-MM-DD<TAB>minutos[<TAB>tarefa]`.
/// Arquivos antigos (sem a coluna de tarefa) continuam válidos.
pub mod registro {
    use std::collections::BTreeMap;
    use std::fs::{self, OpenOptions};
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};

    /// Caminho padrão: $POMO_FILE, ou $XDG_DATA_HOME/pomo/sessoes.tsv, ou ~/.local/share/pomo/sessoes.tsv.
    pub fn caminho_padrao() -> PathBuf {
        if let Ok(p) = std::env::var("POMO_FILE") {
            return PathBuf::from(p);
        }
        let base = std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|_| PathBuf::from("."));
        base.join("pomo").join("sessoes.tsv")
    }

    /// Acrescenta um foco ao registro. Tarefa com TAB ou quebra de linha é normalizada.
    pub fn registrar(
        caminho: &Path,
        data: &str,
        minutos: u32,
        tarefa: Option<&str>,
    ) -> io::Result<()> {
        if let Some(p) = caminho.parent() {
            fs::create_dir_all(p)?;
        }
        let mut f = OpenOptions::new().create(true).append(true).open(caminho)?;
        match tarefa {
            Some(t) => {
                let limpa: String = t
                    .chars()
                    .map(|c| if c == '\t' || c == '\n' { ' ' } else { c })
                    .collect();
                writeln!(f, "{data}\t{minutos}\t{limpa}")
            }
            None => writeln!(f, "{data}\t{minutos}"),
        }
    }

    /// Soma os minutos de focos de uma data (AAAA-MM-DD). Linhas inválidas são ignoradas.
    pub fn total_do_dia(conteudo: &str, data: &str) -> u32 {
        totais_por_dia(conteudo).get(data).copied().unwrap_or(0)
    }

    /// Minutos por data, em ordem crescente de data.
    pub fn totais_por_dia(conteudo: &str) -> BTreeMap<String, u32> {
        let mut mapa = BTreeMap::new();
        for linha in conteudo.lines() {
            let mut campos = linha.split('\t');
            let (Some(data), Some(min)) = (campos.next(), campos.next()) else {
                continue;
            };
            if let Ok(m) = min.trim().parse::<u32>() {
                *mapa.entry(data.to_string()).or_insert(0) += m;
            }
        }
        mapa
    }

    /// Totais por tarefa, do mais para o menos tempo. Focos sem tarefa entram como "(sem tarefa)".
    pub fn totais_por_tarefa(conteudo: &str) -> Vec<(String, u32)> {
        let mut mapa: BTreeMap<String, u32> = BTreeMap::new();
        for linha in conteudo.lines() {
            let campos: Vec<&str> = linha.split('\t').collect();
            if campos.len() < 2 {
                continue;
            }
            let Ok(m) = campos[1].trim().parse::<u32>() else {
                continue;
            };
            let tarefa = campos
                .get(2)
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
                .unwrap_or("(sem tarefa)");
            *mapa.entry(tarefa.to_string()).or_insert(0) += m;
        }
        let mut v: Vec<(String, u32)> = mapa.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    }

    pub fn ler(caminho: &Path) -> io::Result<String> {
        match fs::read_to_string(caminho) {
            Ok(s) => Ok(s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn ciclo_completo_com_pausa_longa_no_quarto_foco() {
        let mut c = Ciclo::novo(Config::default());
        let fases: Vec<Fase> = (0..8).map(|_| c.avancar()).collect();
        assert_eq!(fases[0], Fase::PausaCurta);
        assert_eq!(fases[1], Fase::Foco);
        assert_eq!(fases[6], Fase::PausaLonga);
        assert_eq!(c.focos_concluidos, 4);
    }

    #[test]
    fn formata_minutos_horas() {
        assert_eq!(formatar(Duration::from_secs(25 * 60)), "25:00");
        assert_eq!(formatar(Duration::from_secs(65)), "01:05");
        assert_eq!(formatar(Duration::from_secs(3725)), "01:02:05");
    }

    #[test]
    fn interpreta_duracoes_e_tarefa() {
        let c = interpretar(&s(&["--foco", "50", "--pausa", "10", "-t", "rust"])).unwrap();
        match c {
            Comando::Executar { config, tarefa, .. } => {
                assert_eq!(config.foco, Duration::from_secs(50 * 60));
                assert_eq!(config.pausa_curta, Duration::from_secs(10 * 60));
                assert_eq!(tarefa.as_deref(), Some("rust"));
            }
            outro => panic!("{outro:?}"),
        }
    }

    #[test]
    fn recusa_valores_invalidos() {
        assert!(interpretar(&s(&["--foco", "0"])).is_err());
        assert!(interpretar(&s(&["--foco", "abc"])).is_err());
        assert!(interpretar(&s(&["--ciclos", "0"])).is_err());
        assert!(interpretar(&s(&["--foco"])).is_err());
        assert!(interpretar(&s(&["--nope"])).is_err());
    }

    #[test]
    fn subcomandos_de_estatistica() {
        assert_eq!(interpretar(&s(&["hoje"])), Ok(Comando::Hoje));
        assert_eq!(
            interpretar(&s(&["semana"])),
            Ok(Comando::Estatisticas { dias: 7 })
        );
        assert_eq!(
            interpretar(&s(&["estatisticas", "30"])),
            Ok(Comando::Estatisticas { dias: 30 })
        );
        assert!(interpretar(&s(&["estatisticas", "0"])).is_err());
    }

    #[test]
    fn registro_antigo_e_novo_convivem() {
        let c = "2026-06-01\t25\n2026-06-01\t25\trust\nlixo\n2026-06-01\tx\n2026-06-02\t50\n";
        assert_eq!(registro::total_do_dia(c, "2026-06-01"), 50);
        assert_eq!(registro::total_do_dia(c, "2026-06-02"), 50);
        assert_eq!(registro::total_do_dia(c, "2026-07-01"), 0);
    }

    #[test]
    fn totais_por_tarefa_ordenados() {
        let c = "2026-06-01\t25\trust\n2026-06-02\t50\trust\n2026-06-02\t25\n";
        let t = registro::totais_por_tarefa(c);
        assert_eq!(t[0], ("rust".to_string(), 75));
        assert_eq!(t[1], ("(sem tarefa)".to_string(), 25));
    }

    #[test]
    fn registrar_com_tarefa_sem_quebrar_colunas() {
        let dir = std::env::temp_dir().join(format!("pomo-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let caminho = dir.join("s.tsv");
        registro::registrar(&caminho, "2026-06-01", 25, Some("estudar\tbem")).unwrap();
        registro::registrar(&caminho, "2026-06-01", 25, None).unwrap();
        let conteudo = registro::ler(&caminho).unwrap();
        assert_eq!(registro::total_do_dia(&conteudo, "2026-06-01"), 50);
        let tarefas = registro::totais_por_tarefa(&conteudo);
        assert!(
            tarefas.contains(&("estudar bem".to_string(), 25)),
            "{tarefas:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
