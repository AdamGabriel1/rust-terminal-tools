//! Monta uma linha de status a partir do IPC do niri (`niri msg --json`) e da bateria.

use serde_json::Value;
use std::fs;
use std::process::Command;

#[derive(Debug, Default, PartialEq)]
pub struct Status {
    pub workspace: Option<String>,
    pub janela: Option<String>,
    pub bateria: Option<u8>,
    /// Bateria em carregamento (None se não há bateria ou o estado não foi lido).
    pub carregando: Option<bool>,
}

/// Abaixo deste percentual (sem carregador) a classe passa a "critico".
pub const LIMITE_CRITICO: u8 = 15;
/// Abaixo deste percentual (sem carregador) a classe passa a "aviso".
pub const LIMITE_AVISO: u8 = 30;

/// Classe CSS para barras como Waybar: "critico", "aviso" ou "normal".
pub fn classe_bateria(s: &Status) -> &'static str {
    match (s.bateria, s.carregando) {
        (Some(_), Some(true)) => "carregando",
        (Some(b), _) if b < LIMITE_CRITICO => "critico",
        (Some(b), _) if b < LIMITE_AVISO => "aviso",
        _ => "normal",
    }
}

/// Extrai o workspace ativo de `niri msg --json workspaces`.
pub fn workspace_ativo(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let lista = v.as_array()?;
    let ativo = lista
        .iter()
        .find(|w| w["is_focused"].as_bool().unwrap_or(false))
        .or_else(|| {
            lista
                .iter()
                .find(|w| w["is_active"].as_bool().unwrap_or(false))
        })?;
    Some(match ativo["name"].as_str() {
        Some(nome) if !nome.is_empty() => nome.to_string(),
        _ => ativo["idx"].as_u64()?.to_string(),
    })
}

/// Extrai o título da janela em foco de `niri msg --json focused-window`.
pub fn janela_em_foco(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    if v.is_null() {
        return None;
    }
    let titulo = v["title"]
        .as_str()
        .filter(|t| !t.is_empty())
        .or_else(|| v["app_id"].as_str())?;
    Some(truncar(titulo, 60))
}

fn truncar(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let corte: String = s.chars().take(max - 1).collect();
        format!("{corte}…")
    }
}

fn niri(args: &[&str]) -> Option<String> {
    let saida = Command::new("niri")
        .arg("msg")
        .arg("--json")
        .args(args)
        .output()
        .ok()?;
    if !saida.status.success() {
        return None;
    }
    String::from_utf8(saida.stdout).ok()
}

/// Lê capacidade e estado (carregando ou não) da primeira bateria em /sys/class/power_supply.
pub fn bateria() -> Option<(u8, bool)> {
    bateria_em(std::path::Path::new("/sys/class/power_supply"))
}

/// Como `bateria`, mas em uma raiz qualquer (para testes).
pub fn bateria_em(raiz: &std::path::Path) -> Option<(u8, bool)> {
    for entrada in fs::read_dir(raiz).ok()?.flatten() {
        let tipo = fs::read_to_string(entrada.path().join("type")).unwrap_or_default();
        if tipo.trim() != "Battery" {
            continue;
        }
        let capacidade = fs::read_to_string(entrada.path().join("capacity"))
            .ok()
            .and_then(|t| t.trim().parse::<u8>().ok());
        if let Some(c) = capacidade {
            let estado = fs::read_to_string(entrada.path().join("status")).unwrap_or_default();
            let carregando = matches!(estado.trim(), "Charging" | "Full");
            return Some((c.min(100), carregando));
        }
    }
    None
}

pub fn coletar() -> Status {
    let (bateria, carregando) = match bateria() {
        Some((c, car)) => (Some(c), Some(car)),
        None => (None, None),
    };
    Status {
        workspace: niri(&["workspaces"]).and_then(|j| workspace_ativo(&j)),
        janela: niri(&["focused-window"]).and_then(|j| janela_em_foco(&j)),
        bateria,
        carregando,
    }
}

pub fn formatar(s: &Status) -> String {
    let mut partes = Vec::new();
    if let Some(w) = &s.workspace {
        partes.push(format!("[{w}]"));
    }
    if let Some(j) = &s.janela {
        partes.push(j.clone());
    }
    if let Some(b) = s.bateria {
        let marca = if s.carregando == Some(true) { "+" } else { "" };
        partes.push(format!("bat {marca}{b}%"));
    }
    if partes.is_empty() {
        "niri: sem dados".into()
    } else {
        partes.join("  |  ")
    }
}

/// Monta a linha a partir de um modelo com {workspace}, {janela} e {bateria}.
/// Campos sem dado viram texto vazio, e espaços sobrando nas bordas são removidos.
pub fn formatar_modelo(s: &Status, modelo: &str) -> String {
    let bateria = match s.bateria {
        Some(b) => format!("{}{b}%", if s.carregando == Some(true) { "+" } else { "" }),
        None => String::new(),
    };
    modelo
        .replace("{workspace}", &s.workspace.clone().unwrap_or_default())
        .replace("{janela}", &s.janela.clone().unwrap_or_default())
        .replace("{bateria}", &bateria)
        .trim()
        .to_string()
}

/// Saída JSON no formato de módulo personalizado do Waybar: text, tooltip e class.
pub fn formatar_json(s: &Status) -> String {
    let texto = formatar(s);
    let tooltip = format!(
        "workspace: {}\njanela: {}\nbateria: {}",
        s.workspace.as_deref().unwrap_or("-"),
        s.janela.as_deref().unwrap_or("-"),
        s.bateria
            .map(|b| format!(
                "{b}%{}",
                if s.carregando == Some(true) {
                    " (carregando)"
                } else {
                    ""
                }
            ))
            .unwrap_or_else(|| "-".into())
    );
    serde_json::json!({
        "text": texto,
        "tooltip": tooltip,
        "class": classe_bateria(s),
    })
    .to_string()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn workspace_em_foco_pelo_nome() {
        let json = r#"[{"idx":1,"name":null,"is_active":false,"is_focused":false},
                       {"idx":2,"name":"web","is_active":true,"is_focused":true}]"#;
        assert_eq!(workspace_ativo(json), Some("web".into()));
    }

    #[test]
    fn workspace_sem_nome_usa_indice() {
        let json = r#"[{"idx":3,"name":null,"is_active":true,"is_focused":true}]"#;
        assert_eq!(workspace_ativo(json), Some("3".into()));
    }

    #[test]
    fn janela_nula_e_titulo_longo() {
        assert_eq!(janela_em_foco("null"), None);
        let longo = format!(r#"{{"title":"{}","app_id":"x"}}"#, "a".repeat(100));
        let t = janela_em_foco(&longo).unwrap();
        assert_eq!(t.chars().count(), 60);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn formata_com_e_sem_dados() {
        let s = Status {
            workspace: Some("1".into()),
            janela: None,
            bateria: Some(80),
            carregando: Some(false),
        };
        assert_eq!(formatar(&s), "[1]  |  bat 80%");
        assert_eq!(formatar(&Status::default()), "niri: sem dados");
    }

    #[test]
    fn classe_da_bateria_segue_os_limites() {
        let com = |b, c| Status {
            bateria: Some(b),
            carregando: Some(c),
            ..Default::default()
        };
        assert_eq!(classe_bateria(&com(10, false)), "critico");
        assert_eq!(classe_bateria(&com(25, false)), "aviso");
        assert_eq!(classe_bateria(&com(80, false)), "normal");
        assert_eq!(classe_bateria(&com(10, true)), "carregando");
    }

    #[test]
    fn modelo_personalizado_remove_campos_vazios() {
        let s = Status {
            workspace: Some("web".into()),
            janela: None,
            bateria: Some(50),
            carregando: Some(true),
        };
        assert_eq!(
            formatar_modelo(&s, "{workspace} {janela} {bateria}"),
            "web  +50%"
        );
        assert_eq!(formatar_modelo(&Status::default(), "{bateria}"), "");
    }

    #[test]
    fn json_para_waybar_tem_text_tooltip_e_class() {
        let s = Status {
            workspace: Some("1".into()),
            janela: Some("terminal".into()),
            bateria: Some(12),
            carregando: Some(false),
        };
        let v: serde_json::Value = serde_json::from_str(&formatar_json(&s)).unwrap();
        assert_eq!(v["class"], "critico");
        assert!(v["text"].as_str().unwrap().contains("terminal"));
        assert!(v["tooltip"].as_str().unwrap().contains("12%"));
    }

    #[test]
    fn le_bateria_de_raiz_falsa() {
        let raiz = std::env::temp_dir().join(format!("niri-bat-{}", std::process::id()));
        let bat = raiz.join("BAT0");
        std::fs::create_dir_all(&bat).unwrap();
        std::fs::write(bat.join("type"), "Battery\n").unwrap();
        std::fs::write(bat.join("capacity"), "63\n").unwrap();
        std::fs::write(bat.join("status"), "Charging\n").unwrap();
        assert_eq!(bateria_em(&raiz), Some((63, true)));
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
