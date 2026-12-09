//! Modelo da lista de tarefas: filtros, busca, prioridade, datas limite, desfazer e persistência.
//!
//! Arquivo: uma tarefa por linha, `[x] texto` (feita) ou `[ ] texto` (pendente).
//! Prioridade e data limite ficam dentro do próprio texto, então o formato do arquivo não muda:
//! `!`, `!!` ou `!!!` para prioridade e `@AAAA-MM-DD` para o prazo.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const LIMITE_DESFAZER: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tarefa {
    pub texto: String,
    pub feita: bool,
}

impl Tarefa {
    /// Prioridade de 0 (nenhuma) a 3 (urgente), lida do texto.
    pub fn prioridade(&self) -> u8 {
        self.texto
            .split_whitespace()
            .filter(|p| p.chars().all(|c| c == '!'))
            .map(|p| p.len().min(3) as u8)
            .max()
            .unwrap_or(0)
    }

    /// Prazo no formato AAAA-MM-DD, se houver um token `@AAAA-MM-DD` válido.
    pub fn prazo(&self) -> Option<&str> {
        self.texto
            .split_whitespace()
            .find_map(|p| p.strip_prefix('@'))
            .filter(|d| data_valida(d))
    }
}

/// Confere o formato AAAA-MM-DD e os limites de mês e dia (sem calendário completo).
pub fn data_valida(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| s[r].parse::<u32>().ok();
    match (num(0..4), num(5..7), num(8..10)) {
        (Some(_), Some(m), Some(d)) => (1..=12).contains(&m) && (1..=31).contains(&d),
        _ => false,
    }
}

/// Como a lista é mostrada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filtro {
    #[default]
    Todas,
    Pendentes,
    Feitas,
}

impl Filtro {
    pub fn proximo(self) -> Self {
        match self {
            Filtro::Todas => Filtro::Pendentes,
            Filtro::Pendentes => Filtro::Feitas,
            Filtro::Feitas => Filtro::Todas,
        }
    }

    pub fn nome(self) -> &'static str {
        match self {
            Filtro::Todas => "todas",
            Filtro::Pendentes => "pendentes",
            Filtro::Feitas => "feitas",
        }
    }
}

#[derive(Debug, Default)]
pub struct Lista {
    pub tarefas: Vec<Tarefa>,
    /// Posição da seleção dentro da visão filtrada (não do vetor completo).
    pub selecionada: usize,
    pub filtro: Filtro,
    pub busca: String,
    caminho: Option<PathBuf>,
    desfazer: Vec<Vec<Tarefa>>,
    sujo: bool,
}

impl Lista {
    pub fn vazia() -> Self {
        Self::default()
    }

    /// Carrega do arquivo; se não existir, começa vazia. Lembra o caminho para salvar.
    pub fn abrir(caminho: &Path) -> io::Result<Self> {
        let tarefas = match fs::read_to_string(caminho) {
            Ok(c) => c.lines().filter_map(parse_linha).collect(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok(Lista {
            tarefas,
            caminho: Some(caminho.to_path_buf()),
            ..Default::default()
        })
    }

    pub fn caminho(&self) -> Option<&Path> {
        self.caminho.as_deref()
    }

    /// Há alterações que ainda não foram gravadas no arquivo?
    pub fn sujo(&self) -> bool {
        self.sujo
    }

    pub fn salvar(&mut self) -> io::Result<()> {
        if let Some(c) = &self.caminho {
            let conteudo: String = self
                .tarefas
                .iter()
                .map(|t| format!("{}\n", formatar(t)))
                .collect();
            fs::write(c, conteudo)?;
        }
        self.sujo = false;
        Ok(())
    }

    /// Guarda o estado atual para desfazer, antes de uma alteração.
    fn registrar(&mut self) {
        self.desfazer.push(self.tarefas.clone());
        if self.desfazer.len() > LIMITE_DESFAZER {
            self.desfazer.remove(0);
        }
        self.sujo = true;
    }

    pub fn desfazer(&mut self) -> bool {
        match self.desfazer.pop() {
            Some(anterior) => {
                self.tarefas = anterior;
                self.sujo = true;
                self.ajustar_selecao();
                true
            }
            None => false,
        }
    }

    pub fn adicionar(&mut self, texto: &str) -> bool {
        let texto = texto.trim();
        if texto.is_empty() {
            return false;
        }
        self.registrar();
        self.tarefas.push(Tarefa {
            texto: texto.to_string(),
            feita: false,
        });
        self.selecionar_indice_real(self.tarefas.len() - 1);
        true
    }

    /// Troca o texto da tarefa selecionada.
    pub fn editar(&mut self, texto: &str) -> bool {
        let texto = texto.trim();
        let Some(idx) = self.indice_real() else {
            return false;
        };
        if texto.is_empty() {
            return false;
        }
        self.registrar();
        self.tarefas[idx].texto = texto.to_string();
        true
    }

    pub fn texto_selecionado(&self) -> Option<&str> {
        self.indice_real().map(|i| self.tarefas[i].texto.as_str())
    }

    pub fn alternar(&mut self) {
        if let Some(idx) = self.indice_real() {
            self.registrar();
            self.tarefas[idx].feita = !self.tarefas[idx].feita;
        }
    }

    pub fn remover(&mut self) {
        if let Some(idx) = self.indice_real() {
            self.registrar();
            self.tarefas.remove(idx);
            self.ajustar_selecao();
        }
    }

    /// Ordena: prioridade maior primeiro, depois prazo mais próximo, depois pendentes antes de feitas.
    pub fn ordenar(&mut self) {
        self.registrar();
        self.tarefas.sort_by(|a, b| {
            b.prioridade()
                .cmp(&a.prioridade())
                .then_with(|| match (a.prazo(), b.prazo()) {
                    (Some(x), Some(y)) => x.cmp(y),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                })
                .then(a.feita.cmp(&b.feita))
        });
    }

    pub fn definir_busca(&mut self, termo: &str) {
        self.busca = termo.trim().to_lowercase();
        self.selecionada = 0;
    }

    pub fn alternar_filtro(&mut self) {
        self.filtro = self.filtro.proximo();
        self.selecionada = 0;
    }

    /// Índices reais (no vetor completo) das tarefas visíveis com o filtro e a busca atuais.
    pub fn visiveis(&self) -> Vec<usize> {
        self.tarefas
            .iter()
            .enumerate()
            .filter(|(_, t)| match self.filtro {
                Filtro::Todas => true,
                Filtro::Pendentes => !t.feita,
                Filtro::Feitas => t.feita,
            })
            .filter(|(_, t)| self.busca.is_empty() || t.texto.to_lowercase().contains(&self.busca))
            .map(|(i, _)| i)
            .collect()
    }

    fn indice_real(&self) -> Option<usize> {
        self.visiveis().get(self.selecionada).copied()
    }

    fn selecionar_indice_real(&mut self, real: usize) {
        if let Some(pos) = self.visiveis().iter().position(|&i| i == real) {
            self.selecionada = pos;
        }
    }

    fn ajustar_selecao(&mut self) {
        let n = self.visiveis().len();
        self.selecionada = if n == 0 {
            0
        } else {
            self.selecionada.min(n - 1)
        };
    }

    pub fn proxima(&mut self) {
        let n = self.visiveis().len();
        if n > 0 {
            self.selecionada = (self.selecionada + 1).min(n - 1);
        }
    }

    pub fn anterior(&mut self) {
        self.selecionada = self.selecionada.saturating_sub(1);
    }

    pub fn pendentes(&self) -> usize {
        self.tarefas.iter().filter(|t| !t.feita).count()
    }
}

fn parse_linha(linha: &str) -> Option<Tarefa> {
    let linha = linha.trim_end();
    if let Some(r) = linha.strip_prefix("[x] ") {
        Some(Tarefa {
            texto: r.to_string(),
            feita: true,
        })
    } else {
        linha.strip_prefix("[ ] ").map(|r| Tarefa {
            texto: r.to_string(),
            feita: false,
        })
    }
}

fn formatar(t: &Tarefa) -> String {
    format!("{} {}", if t.feita { "[x]" } else { "[ ]" }, t.texto)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn lista_com(textos: &[&str]) -> Lista {
        let mut l = Lista::vazia();
        for t in textos {
            l.adicionar(t);
        }
        l
    }

    #[test]
    fn adicionar_alternar_e_remover() {
        let mut l = Lista::vazia();
        assert!(!l.adicionar("   "));
        assert!(l.adicionar("comprar guaraná"));
        assert!(l.adicionar("estudar Rust"));
        assert_eq!(l.pendentes(), 2);
        l.selecionada = 0;
        l.alternar();
        assert_eq!(l.pendentes(), 1);
        l.remover();
        assert_eq!(l.tarefas.len(), 1);
        assert_eq!(l.selecionada, 0);
    }

    #[test]
    fn navegacao_respeita_limites() {
        let mut l = lista_com(&["a", "b"]);
        l.selecionada = 0;
        l.anterior();
        assert_eq!(l.selecionada, 0);
        l.proxima();
        l.proxima();
        assert_eq!(l.selecionada, 1);
    }

    #[test]
    fn filtro_e_busca_mudam_a_visao() {
        let mut l = lista_com(&["comprar pão", "estudar Rust", "pagar conta"]);
        l.selecionada = 0;
        l.alternar(); // "comprar pão" feita
        l.alternar_filtro(); // pendentes
        assert_eq!(l.visiveis().len(), 2);
        l.alternar_filtro(); // feitas
        assert_eq!(l.visiveis().len(), 1);
        l.alternar_filtro(); // todas
        l.definir_busca("RUST");
        assert_eq!(l.visiveis().len(), 1);
        assert_eq!(l.texto_selecionado(), Some("estudar Rust"));
    }

    #[test]
    fn selecao_aponta_para_a_tarefa_certa_com_filtro() {
        let mut l = lista_com(&["um", "dois", "tres"]);
        l.selecionada = 0;
        l.alternar(); // "um" feita
        l.alternar_filtro(); // pendentes: [dois, tres]
        l.selecionada = 1;
        assert_eq!(l.texto_selecionado(), Some("tres"));
        l.alternar();
        assert!(
            l.tarefas[2].feita,
            "alternar deve afetar a tarefa visível selecionada"
        );
    }

    #[test]
    fn prioridade_e_prazo_lidos_do_texto() {
        let t = Tarefa {
            texto: "pagar conta !! @2026-12-10".into(),
            feita: false,
        };
        assert_eq!(t.prioridade(), 2);
        assert_eq!(t.prazo(), Some("2026-12-10"));
        let ruim = Tarefa {
            texto: "algo @2026-13-40".into(),
            feita: false,
        };
        assert_eq!(ruim.prazo(), None);
        assert_eq!(
            Tarefa {
                texto: "oi".into(),
                feita: false
            }
            .prioridade(),
            0
        );
    }

    #[test]
    fn ordenar_por_prioridade_e_prazo() {
        let mut l = lista_com(&[
            "simples",
            "urgente !!!",
            "com prazo @2026-05-01",
            "prazo cedo @2026-01-01",
        ]);
        l.ordenar();
        let textos: Vec<&str> = l.tarefas.iter().map(|t| t.texto.as_str()).collect();
        assert_eq!(textos[0], "urgente !!!");
        assert_eq!(textos[1], "prazo cedo @2026-01-01");
        assert_eq!(textos[2], "com prazo @2026-05-01");
    }

    #[test]
    fn desfazer_volta_a_alteracao() {
        let mut l = lista_com(&["a", "b"]);
        l.selecionada = 0;
        l.remover();
        assert_eq!(l.tarefas.len(), 1);
        assert!(l.desfazer());
        assert_eq!(l.tarefas.len(), 2);
        assert!(!Lista::vazia().desfazer());
    }

    #[test]
    fn sujo_depois_de_mudar_e_limpo_ao_salvar() {
        let dir = std::env::temp_dir().join(format!("tarefas-sujo-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut l = Lista::abrir(&dir.join("t.txt")).unwrap();
        assert!(!l.sujo());
        l.adicionar("x");
        assert!(l.sujo());
        l.salvar().unwrap();
        assert!(!l.sujo());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ida_e_volta_do_arquivo() {
        let dir = std::env::temp_dir().join(format!("tarefas-teste-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let caminho = dir.join("t.txt");
        let mut l = Lista::abrir(&caminho).unwrap();
        l.adicionar("primeira");
        l.adicionar("segunda");
        l.selecionada = 0;
        l.alternar();
        l.salvar().unwrap();

        let lida = Lista::abrir(&caminho).unwrap();
        assert_eq!(
            lida.tarefas,
            vec![
                Tarefa {
                    texto: "primeira".into(),
                    feita: true
                },
                Tarefa {
                    texto: "segunda".into(),
                    feita: false
                },
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
