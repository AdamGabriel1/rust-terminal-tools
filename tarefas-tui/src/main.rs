//! tarefas-tui: lista de tarefas no terminal, com filtros, busca, prioridade e prazo.
//!
//! Uso: tarefas-tui [arquivo] [--manual]
//!   --manual  não salva sozinho; use `s` para gravar

use std::io;
use std::path::PathBuf;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph};
use ratatui::{DefaultTerminal, Frame};

use tarefas_tui::Lista;

#[derive(PartialEq)]
enum Modo {
    Navegar,
    /// Digitando uma nova tarefa.
    Nova,
    /// Editando o texto da tarefa selecionada.
    Editar,
    /// Digitando o termo de busca.
    Buscar,
}

struct App {
    lista: Lista,
    modo: Modo,
    entrada: String,
    estado: ListState,
    mensagem: String,
    autosalvar: bool,
    /// Segundo `q` seguido confirma a saída sem salvar.
    confirmar_saida: bool,
    sair: bool,
}

impl App {
    fn new(lista: Lista, autosalvar: bool) -> Self {
        Self {
            lista,
            modo: Modo::Navegar,
            entrada: String::new(),
            estado: ListState::default(),
            mensagem: String::new(),
            autosalvar,
            confirmar_saida: false,
            sair: false,
        }
    }

    /// Depois de cada mudança: grava se o modo automático estiver ligado.
    fn persistir(&mut self) {
        if self.autosalvar {
            if let Err(e) = self.lista.salvar() {
                self.mensagem = format!("erro ao salvar: {e}");
            }
        }
    }

    fn tecla(&mut self, code: KeyCode) {
        if !matches!(code, KeyCode::Char('q')) {
            self.confirmar_saida = false;
        }
        match self.modo {
            Modo::Nova | Modo::Editar | Modo::Buscar => self.tecla_digitar(code),
            Modo::Navegar => self.tecla_navegar(code),
        }
    }

    fn tecla_digitar(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter => {
                match self.modo {
                    Modo::Nova => {
                        if self.lista.adicionar(&self.entrada) {
                            self.mensagem = "tarefa adicionada".into();
                        }
                        self.persistir();
                    }
                    Modo::Editar => {
                        if self.lista.editar(&self.entrada) {
                            self.mensagem = "tarefa editada".into();
                        }
                        self.persistir();
                    }
                    Modo::Buscar => {
                        self.lista.definir_busca(&self.entrada);
                        self.mensagem = if self.lista.busca.is_empty() {
                            "busca limpa".into()
                        } else {
                            format!("busca: {}", self.lista.busca)
                        };
                    }
                    Modo::Navegar => {}
                }
                self.entrada.clear();
                self.modo = Modo::Navegar;
            }
            KeyCode::Esc => {
                self.entrada.clear();
                self.modo = Modo::Navegar;
            }
            KeyCode::Backspace => {
                self.entrada.pop();
            }
            KeyCode::Char(c) => self.entrada.push(c),
            _ => {}
        }
    }

    fn tecla_navegar(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('q') => {
                if self.lista.sujo() && !self.autosalvar && !self.confirmar_saida {
                    self.confirmar_saida = true;
                    self.mensagem =
                        "alterações não salvas: s salva, q de novo sai sem salvar".into();
                } else {
                    self.sair = true;
                }
            }
            KeyCode::Char('a') => {
                self.entrada.clear();
                self.modo = Modo::Nova;
            }
            KeyCode::Char('e') => {
                if let Some(texto) = self.lista.texto_selecionado() {
                    self.entrada = texto.to_string();
                    self.modo = Modo::Editar;
                }
            }
            KeyCode::Char('/') => {
                self.entrada = self.lista.busca.clone();
                self.modo = Modo::Buscar;
            }
            KeyCode::Char('f') => {
                self.lista.alternar_filtro();
                self.mensagem = format!("filtro: {}", self.lista.filtro.nome());
            }
            KeyCode::Char('o') => {
                self.lista.ordenar();
                self.mensagem = "ordenado por prioridade e prazo".into();
                self.persistir();
            }
            KeyCode::Char('u') => {
                self.mensagem = if self.lista.desfazer() {
                    "desfeito".into()
                } else {
                    "nada para desfazer".into()
                };
                self.persistir();
            }
            KeyCode::Char(' ') | KeyCode::Enter => {
                self.lista.alternar();
                self.persistir();
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                self.lista.remover();
                self.mensagem = "tarefa removida (u desfaz)".into();
                self.persistir();
            }
            KeyCode::Char('j') | KeyCode::Down => self.lista.proxima(),
            KeyCode::Char('k') | KeyCode::Up => self.lista.anterior(),
            KeyCode::Char('s') => {
                self.mensagem = match self.lista.salvar() {
                    Ok(()) => "salvo".into(),
                    Err(e) => format!("erro ao salvar: {e}"),
                };
            }
            _ => {}
        }
    }

    fn desenhar(&mut self, frame: &mut Frame) {
        let [topo, corpo, rodape] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(3),
            Constraint::Length(3),
        ])
        .areas(frame.area());

        let modo_visao = format!(
            "{} pendente(s) de {} · filtro: {}{}",
            self.lista.pendentes(),
            self.lista.tarefas.len(),
            self.lista.filtro.nome(),
            if self.lista.busca.is_empty() {
                String::new()
            } else {
                format!(" · busca: {}", self.lista.busca)
            }
        );
        frame.render_widget(
            Paragraph::new(modo_visao).block(Block::bordered().title(" tarefas ").bold()),
            topo,
        );

        let visiveis = self.lista.visiveis();
        let itens: Vec<ListItem> = visiveis
            .iter()
            .map(|&i| {
                let t = &self.lista.tarefas[i];
                let marca = if t.feita { "[x]" } else { "[ ]" };
                let mut spans = vec![Span::raw(format!("{marca} {}", t.texto))];
                if t.prioridade() > 0 {
                    spans.push(Span::styled(
                        format!("  {}", "!".repeat(t.prioridade() as usize)),
                        Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                    ));
                }
                let estilo = if t.feita {
                    Style::new().dim().add_modifier(Modifier::CROSSED_OUT)
                } else {
                    Style::new()
                };
                ListItem::new(Line::from(spans)).style(estilo)
            })
            .collect();
        self.estado.select(if visiveis.is_empty() {
            None
        } else {
            Some(self.lista.selecionada)
        });
        let lista = List::new(itens)
            .block(Block::bordered())
            .highlight_style(Style::new().reversed())
            .highlight_symbol("> ");
        frame.render_stateful_widget(lista, corpo, &mut self.estado);

        let linha = match self.modo {
            Modo::Nova => Line::from(format!("nova tarefa: {}_   (Enter confirma, Esc cancela)", self.entrada)),
            Modo::Editar => Line::from(format!("editar: {}_   (Enter confirma, Esc cancela)", self.entrada)),
            Modo::Buscar => Line::from(format!("buscar: {}_   (Enter aplica, vazio limpa)", self.entrada)),
            Modo::Navegar => Line::from(format!(
                "{}  |  a nova · e editar · espaço feita · d remover · u desfazer · / buscar · f filtro · o ordenar · s salvar · q sair",
                self.mensagem
            )),
        };
        frame.render_widget(Paragraph::new(linha).block(Block::bordered()), rodape);
    }
}

fn executar(terminal: &mut DefaultTerminal, app: &mut App) -> io::Result<()> {
    while !app.sair {
        terminal.draw(|f| app.desenhar(f))?;
        if let Event::Key(k) = event::read()? {
            if k.kind == KeyEventKind::Press {
                app.tecla(k.code);
            }
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut caminho = PathBuf::from("tarefas.txt");
    let mut manual = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--manual" => manual = true,
            "-h" | "--ajuda" => {
                println!("uso: tarefas-tui [arquivo] [--manual]\n\nprioridade: !, !!, !!!  ·  prazo: @AAAA-MM-DD (no texto da tarefa)\n--manual: não salva sozinho; use s");
                return Ok(());
            }
            outro => caminho = PathBuf::from(outro),
        }
    }
    let lista = Lista::abrir(&caminho)?;
    let mut app = App::new(lista, !manual);
    let mut terminal = ratatui::init();
    let resultado = executar(&mut terminal, &mut app);
    ratatui::restore();
    resultado
}
