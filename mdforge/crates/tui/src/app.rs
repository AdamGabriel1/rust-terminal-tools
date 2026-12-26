//! Estado e comportamento do editor. Não toca no terminal: recebe eventos e o relógio, e
//! `render` devolve um `Frame`.

use crate::frame::Frame;
use crate::{draw, log};
use crossterm::event::{Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mdgraph::{is_note_path, parse, search_notes, Backlink, ContentQuery};
use std::ops::Range;
use textbuf::{Buffer, Cursor, Motion, Point, Rope};
use vault::{Conflict, Event, Loaded, Stamp, TextFormat, VaultError, Workspace};

const UNDO_WINDOW_MS: u64 = 1000;
const LIVE_DELAY_MS: u64 = 150;
const TAB: &str = "    ";
const HINT: &str = "Ctrl-p notas · / conteúdo · B backlinks · :help ajuda · :q sai";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Command,
    Search,
    Backlinks,
}

pub(crate) struct Document {
    /// `None` até a primeira gravação com nome.
    pub path: Option<String>,
    pub buffer: Buffer,
    pub cursor: Cursor,
    pub format: TextFormat,
    /// Conteúdo que o disco deve ter; `None` se o arquivo não existe.
    stamp: Option<Stamp>,
}

impl Document {
    fn new(path: Option<String>, file: Option<Loaded>) -> Self {
        let (rope, format, stamp) = match file {
            Some(f) => (f.rope, f.format, Some(f.stamp)),
            None => (Rope::default(), TextFormat::default(), None),
        };
        Self {
            path,
            buffer: Buffer::new(rope, UNDO_WINDOW_MS),
            cursor: Cursor::default(),
            format,
            stamp,
        }
    }

    pub fn rope(&self) -> &Rope {
        self.buffer.rope()
    }

    pub fn point(&self) -> Point {
        let point = self.rope().byte_to_point(self.cursor.byte);
        point.unwrap_or_default()
    }

    fn go_to_line(&mut self, line: usize) {
        let line = line.min(self.rope().len_lines() - 1);
        self.cursor = Cursor::at(self.rope().line_to_byte(line).unwrap_or(0));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerKind {
    Notes,
    Content,
}

pub(crate) struct Item {
    pub path: String,
    pub detail: String,
    line: Option<usize>,
}

pub(crate) struct Picker {
    pub kind: PickerKind,
    pub input: String,
    pub items: Vec<Item>,
    pub selected: usize,
    /// Identificador da busca de conteúdo em andamento.
    pub searching: Option<u64>,
}

pub(crate) struct Message {
    pub text: String,
    pub error: bool,
}

struct Place {
    path: String,
    byte: usize,
}

pub struct App {
    pub(crate) ws: Workspace,
    pub(crate) doc: Document,
    pub(crate) mode: Mode,
    pub(crate) message: Message,
    pub(crate) command: String,
    pub(crate) picker: Picker,
    pub(crate) backlinks: Vec<Backlink>,
    pub(crate) backlink: usize,
    pub(crate) panel: bool,
    pub(crate) help: bool,
    /// Notas indexadas e total; `None` quando não há varredura em andamento.
    pub(crate) progress: Option<(usize, usize)>,
    /// Primeira linha e primeira coluna visíveis do texto.
    pub(crate) top: usize,
    pub(crate) left: usize,
    /// Altura do texto no último desenho, para PgUp/PgDn.
    pub(crate) page: usize,
    history: Vec<Place>,
    /// Primeira tecla de `gg` ou `dd`.
    prefix: Option<char>,
    live_due: Option<u64>,
    dirty: bool,
    quit: bool,
}

impl App {
    /// Falha se a nota pedida existe mas não pode ser aberta.
    pub fn new(ws: Workspace, note: Option<&str>) -> Result<Self, VaultError> {
        let doc = match note {
            Some(note) => read_document(&ws, note)?,
            None => Document::new(None, None),
        };
        let mut app = Self {
            ws,
            doc,
            mode: Mode::Normal,
            message: Message {
                text: HINT.into(),
                error: false,
            },
            command: String::new(),
            picker: Picker {
                kind: PickerKind::Notes,
                input: String::new(),
                items: Vec::new(),
                selected: 0,
                searching: None,
            },
            backlinks: Vec::new(),
            backlink: 0,
            panel: false,
            help: false,
            progress: Some((0, 0)),
            top: 0,
            left: 0,
            page: 1,
            history: Vec::new(),
            prefix: None,
            live_due: None,
            dirty: true,
            quit: false,
        };
        if note.is_none() {
            app.open_picker(PickerKind::Notes);
        }
        Ok(app)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn text(&self) -> String {
        self.doc.rope().to_string()
    }

    pub fn note(&self) -> Option<&str> {
        self.doc.path.as_deref()
    }

    pub fn cursor(&self) -> Point {
        self.doc.point()
    }

    pub fn status(&self) -> &str {
        &self.message.text
    }

    pub fn is_indexing(&self) -> bool {
        self.progress.is_some()
    }

    pub fn backlink_count(&self, note: &str) -> usize {
        self.ws.index.read().graph.backlinks(note).len()
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn unsaved_text(&self) -> Option<&Rope> {
        self.doc.buffer.is_modified().then(|| self.doc.rope())
    }

    pub fn render(&mut self, width: u16, height: u16) -> Frame {
        draw::render(self, width, height)
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Message {
            text: text.into(),
            error: false,
        };
    }

    pub fn fail(&mut self, text: &str) {
        log::write(text);
        self.message = Message {
            text: text.into(),
            error: true,
        };
    }

    // ---- trabalho em background -------------------------------------------------

    /// Recebe o que as threads concluíram e envia a elas o texto que mudou.
    pub fn tick(&mut self, now: u64) {
        let mut graph_changed = false;
        while let Some(event) = self.ws.poll() {
            self.dirty = true;
            match event {
                Event::Progress { done, total } => {
                    self.progress = Some((done, total));
                    graph_changed = true;
                }
                Event::Refreshed(result) => {
                    self.progress = None;
                    graph_changed = true;
                    match result {
                        Ok(stats) => log::write(&format!("índice atualizado: {stats:?}")),
                        Err(e) => self.fail(&format!("indexação interrompida: {e}")),
                    }
                    for issue in self.ws.index.read().issues.values() {
                        log::write(&format!("nota ignorada: {issue}"));
                    }
                }
                Event::GraphChanged => graph_changed = true,
                Event::Found { id, hits } => {
                    // O resultado de uma consulta que já mudou não interessa.
                    if self.picker.searching == Some(id) {
                        self.picker.searching = None;
                        self.picker.selected = 0;
                        let items = hits.into_iter().map(|h| Item {
                            detail: format!("{}: {}", h.found.line + 1, h.found.context),
                            line: Some(h.found.line),
                            path: h.path,
                        });
                        self.picker.items = items.collect();
                    }
                }
            }
        }
        if graph_changed {
            self.update_backlinks();
            if self.mode == Mode::Search && self.picker.kind == PickerKind::Notes {
                self.filter_notes();
            }
        }
        if self.live_due.is_some_and(|due| now >= due) {
            self.publish();
        }
    }

    /// Envia o texto atual para o grafo.
    fn publish(&mut self) {
        self.live_due = None;
        if let Some(path) = self.doc.path.as_deref().filter(|p| is_note_path(p)) {
            if !self.ws.set_live(path, self.doc.rope().clone()) {
                self.fail("a indexação parou; salve e reabra o mdforge");
            }
        }
    }

    fn update_backlinks(&mut self) {
        self.backlinks = match &self.doc.path {
            Some(path) => self.ws.index.read().graph.backlinks(path),
            None => Vec::new(),
        };
        let last = self.backlinks.len().saturating_sub(1);
        self.backlink = self.backlink.min(last);
    }

    // ---- entrada ----------------------------------------------------------------

    pub fn handle(&mut self, input: Input, now: u64) {
        match input {
            Input::Key(key) if key.kind != KeyEventKind::Release => {
                self.dirty = true;
                self.key(key, now);
            }
            Input::Paste(text) => {
                self.dirty = true;
                self.paste(&text, now);
            }
            Input::Resize(..) => self.dirty = true,
            _ => {}
        }
    }

    fn key(&mut self, key: KeyEvent, now: u64) {
        if self.help {
            self.help = false;
            return;
        }
        // No Windows, AltGr chega como Ctrl+Alt e produz texto, não um atalho.
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL) && !alt;
        if ctrl && key.code == KeyCode::Char('s') {
            self.save(false);
            return;
        }
        if ctrl && key.code == KeyCode::Char('c') {
            if self.mode == Mode::Normal {
                self.say("use :q para sair");
            } else {
                self.leave_mode();
            }
            return;
        }
        if key.code == KeyCode::Esc {
            self.leave_mode();
            return;
        }
        match self.mode {
            Mode::Normal => self.normal_key(key.code, ctrl, now),
            Mode::Insert => self.insert_key(key.code, ctrl, now),
            Mode::Command => self.command_key(key.code, ctrl, now),
            Mode::Search => self.search_key(key.code, ctrl),
            Mode::Backlinks => self.backlinks_key(key.code, ctrl),
        }
    }

    fn leave_mode(&mut self) {
        self.prefix = None;
        self.doc.buffer.seal();
        if self.mode == Mode::Search {
            self.ws.cancel_search();
            self.picker.searching = None;
        }
        self.mode = Mode::Normal;
    }

    fn paste(&mut self, text: &str, now: u64) {
        // O byte nulo faria a nota ser recusada como binária na próxima abertura.
        let text = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\0', "");
        match self.mode {
            Mode::Normal | Mode::Insert => {
                self.doc.buffer.seal();
                let at = self.doc.cursor.byte;
                self.edit(at..at, &text, now);
                self.doc.buffer.seal();
            }
            Mode::Command => self.command.push_str(&text.replace('\n', " ")),
            Mode::Search => {
                self.picker.input.push_str(&text.replace('\n', " "));
                self.query_changed();
            }
            Mode::Backlinks => {}
        }
    }

    fn motion(&self, code: KeyCode, ctrl: bool) -> Option<Motion> {
        Some(match code {
            KeyCode::Left if ctrl => Motion::WordLeft,
            KeyCode::Right if ctrl => Motion::WordRight,
            KeyCode::Home if ctrl => Motion::BufferStart,
            KeyCode::End if ctrl => Motion::BufferEnd,
            KeyCode::Left => Motion::Left,
            KeyCode::Right => Motion::Right,
            KeyCode::Up => Motion::Up(1),
            KeyCode::Down => Motion::Down(1),
            KeyCode::PageUp => Motion::Up(self.page),
            KeyCode::PageDown => Motion::Down(self.page),
            KeyCode::Home => Motion::LineStart,
            KeyCode::End => Motion::LineEnd,
            _ => return None,
        })
    }

    fn go(&mut self, motion: Motion) {
        self.doc.buffer.seal();
        self.doc.cursor = self.doc.cursor.moved(self.doc.rope(), motion);
    }

    fn normal_key(&mut self, code: KeyCode, ctrl: bool, now: u64) {
        let prefix = self.prefix.take();
        if let Some(motion) = self.motion(code, ctrl) {
            return self.go(motion);
        }
        match code {
            KeyCode::Char(c) if ctrl => match c {
                'd' => self.go(Motion::Down((self.page / 2).max(1))),
                'u' => self.go(Motion::Up((self.page / 2).max(1))),
                'r' => self.travel(true),
                'o' => self.back(),
                'p' => self.open_picker(PickerKind::Notes),
                _ => {}
            },
            KeyCode::Char(c) => match c {
                'h' => self.go(Motion::Left),
                'l' => self.go(Motion::Right),
                'k' => self.go(Motion::Up(1)),
                'j' => self.go(Motion::Down(1)),
                'w' => self.go(Motion::WordRight),
                'b' => self.go(Motion::WordLeft),
                '0' => self.go(Motion::LineStart),
                '$' => self.go(Motion::LineEnd),
                'G' => self.go(Motion::BufferEnd),
                'g' if prefix == Some('g') => self.go(Motion::BufferStart),
                'd' if prefix == Some('d') => self.delete_line(now),
                'g' | 'd' => self.prefix = Some(c),
                'x' => self.delete_forward(false, now),
                'u' => self.travel(false),
                'i' => self.insert_mode(),
                'I' => {
                    self.go(Motion::LineStart);
                    self.insert_mode();
                }
                'a' => {
                    if self.doc.cursor.byte < self.line_range().end {
                        self.go(Motion::Right);
                    }
                    self.insert_mode();
                }
                'A' => {
                    self.go(Motion::LineEnd);
                    self.insert_mode();
                }
                'o' => {
                    self.go(Motion::LineEnd);
                    self.insert_mode();
                    self.type_text("\n", now);
                }
                'O' => {
                    self.go(Motion::LineStart);
                    self.insert_mode();
                    self.type_text("\n", now);
                    self.doc.cursor = self.doc.cursor.moved(self.doc.rope(), Motion::Left);
                }
                'B' => {
                    self.panel = true;
                    self.mode = Mode::Backlinks;
                }
                '/' => self.open_picker(PickerKind::Content),
                ':' => {
                    self.command.clear();
                    self.mode = Mode::Command;
                }
                _ => {}
            },
            KeyCode::Enter => self.follow_link(),
            KeyCode::Delete => self.delete_forward(false, now),
            KeyCode::F(5) => self.rescan(),
            _ => {}
        }
    }

    fn insert_mode(&mut self) {
        self.doc.buffer.seal();
        self.say("");
        self.mode = Mode::Insert;
    }

    fn insert_key(&mut self, code: KeyCode, ctrl: bool, now: u64) {
        if let Some(motion) = self.motion(code, ctrl) {
            return self.go(motion);
        }
        match code {
            KeyCode::Char(c) if !ctrl => self.type_text(c.encode_utf8(&mut [0; 4]), now),
            KeyCode::Enter => self.type_text("\n", now),
            KeyCode::Tab => self.type_text(TAB, now),
            KeyCode::Backspace => {
                let at = self.doc.cursor.byte;
                self.edit(self.doc.rope().prev_grapheme(at)..at, "", now);
            }
            KeyCode::Delete => self.delete_forward(true, now),
            _ => {}
        }
    }

    fn command_key(&mut self, code: KeyCode, ctrl: bool, now: u64) {
        match code {
            KeyCode::Char(c) if !ctrl => self.command.push(c),
            // Como no vi: apagar além do começo sai do modo.
            KeyCode::Backspace if self.command.pop().is_none() => self.leave_mode(),
            KeyCode::Enter => {
                self.leave_mode();
                let command = std::mem::take(&mut self.command);
                self.execute(command.trim(), now);
            }
            _ => {}
        }
    }

    // ---- edição -----------------------------------------------------------------

    fn edit(&mut self, range: Range<usize>, text: &str, now: u64) {
        let cursor = self.doc.cursor.byte;
        let state = self.doc.buffer.state();
        match self.doc.buffer.edit(range, text, cursor, now) {
            Ok(change) => self.doc.cursor = Cursor::at(change.new_end),
            Err(e) => self.fail(&format!("edição recusada: {e}")),
        }
        if self.doc.buffer.state() != state {
            self.live_due = Some(now + LIVE_DELAY_MS);
        }
    }

    fn type_text(&mut self, text: &str, now: u64) {
        let at = self.doc.cursor.byte;
        self.edit(at..at, text, now);
    }

    fn line_range(&self) -> Range<usize> {
        let line = self.doc.point().line;
        self.doc.rope().line_range(line).unwrap_or(0..0)
    }

    fn delete_forward(&mut self, join_lines: bool, now: u64) {
        let at = self.doc.cursor.byte;
        if join_lines || at < self.line_range().end {
            self.edit(at..self.doc.rope().next_grapheme(at), "", now);
        }
    }

    fn delete_line(&mut self, now: u64) {
        let rope = self.doc.rope();
        let (Range { start, end }, len) = (self.line_range(), rope.len_bytes());
        // A última linha não tem `\n` depois; leva o anterior.
        let range = if end < len {
            start..end + 1
        } else {
            start.saturating_sub(1)..end
        };
        self.doc.buffer.seal();
        self.edit(range, "", now);
        self.go(Motion::LineStart);
    }

    /// Desfaz ou refaz.
    fn travel(&mut self, forward: bool) {
        let buffer = &mut self.doc.buffer;
        let result = if forward {
            buffer.redo()
        } else {
            buffer.undo()
        };
        match result {
            Ok(Some(byte)) => {
                self.doc.cursor = Cursor::at(byte);
                self.live_due = Some(0);
            }
            Ok(None) if forward => self.say("nada a refazer"),
            Ok(None) => self.say("nada a desfazer"),
            Err(e) => self.fail(&format!("histórico inconsistente: {e}")),
        }
    }

    // ---- comandos ---------------------------------------------------------------

    fn execute(&mut self, command: &str, now: u64) {
        let (name, arg) = command.split_once(' ').unwrap_or((command, ""));
        let arg = arg.trim();
        match (name, arg) {
            ("", _) => {}
            ("w", "") => {
                self.save(false);
            }
            ("w!", "") => {
                self.save(true);
            }
            ("w", _) => self.save_as(arg),
            ("q", "") if self.doc.buffer.is_modified() => {
                self.fail("há alterações não salvas; :w salva, :q! descarta");
            }
            ("q" | "q!", "") => self.quit = true,
            ("wq" | "x", "") => self.quit = self.save(false),
            ("e!", "") => self.reload(now),
            ("e" | "e!", _) if !arg.is_empty() => match self.find_note(arg) {
                Ok(path) => {
                    self.jump(&path, None, name == "e!");
                }
                Err(e) => self.fail(&e.to_string()),
            },
            ("rescan", "") => self.rescan(),
            ("help", "") => self.help = true,
            _ => match command.parse::<usize>() {
                Ok(line) => self.doc.go_to_line(line.saturating_sub(1)),
                Err(_) => self.fail(&format!("comando desconhecido: {command} (veja :help)")),
            },
        }
    }

    fn rescan(&mut self) {
        if self.ws.refresh() {
            self.progress = Some((0, 0));
            self.say("reindexando");
        } else {
            self.fail("a indexação parou; salve e reabra o mdforge");
        }
    }

    /// Nota que o usuário quis dizer: o caminho, se existir; senão, pelo nome; senão, nova.
    fn find_note(&self, typed: &str) -> Result<String, VaultError> {
        let path = self.ws.note_path(typed)?;
        if self.ws.exists(&path) {
            return Ok(path);
        }
        let index = self.ws.index.read();
        let known = index.graph.resolve("", typed);
        Ok(known.map_or(path, |r| r.path.to_owned()))
    }

    fn save(&mut self, force: bool) -> bool {
        let Some(path) = self.doc.path.clone() else {
            self.fail("nota sem nome; use :w nome");
            return false;
        };
        self.write(&path, self.doc.stamp, force)
    }

    fn write(&mut self, path: &str, expected: Option<Stamp>, force: bool) -> bool {
        let doc = &self.doc;
        match self.ws.save(path, doc.rope(), doc.format, expected, force) {
            Ok(saved) => {
                self.doc.path = Some(path.to_owned());
                self.doc.stamp = Some(saved.stamp);
                self.doc.buffer.mark_saved();
                self.publish();
                self.report_saved(path, saved);
                true
            }
            Err(VaultError::Conflict { kind, .. }) => {
                self.fail(&match kind {
                    Conflict::Changed => format!(
                        "{path} mudou no disco; :w! sobrescreve, :e! recarrega, :w nome salva cópia"
                    ),
                    Conflict::Deleted => {
                        format!(
                            "{path} foi apagado do disco; :w! grava de novo, :w nome salva cópia"
                        )
                    }
                    Conflict::Created => {
                        format!("{path} já existe; escolha outro nome")
                    }
                });
                false
            }
            Err(e) => {
                self.fail(&e.to_string());
                false
            }
        }
    }

    fn report_saved(&mut self, path: &str, saved: vault::Saved) {
        match saved.sync_warning {
            None => self.say(format!("{path}: {} bytes gravados", saved.stamp.len)),
            Some(e) => self.fail(&format!(
                "{path} gravado, mas a pasta não foi sincronizada: {e}"
            )),
        }
    }

    /// `:w nome`: dá nome a uma nota nova ou grava uma cópia, sem nunca sobrescrever.
    fn save_as(&mut self, typed: &str) {
        let path = match self.ws.note_path(typed) {
            Ok(path) => path,
            Err(e) => return self.fail(&e.to_string()),
        };
        if self.doc.path.is_none() {
            self.write(&path, None, false);
            return;
        }
        if self.doc.path.as_ref() == Some(&path) {
            self.save(false);
            return;
        }
        let doc = &self.doc;
        match self.ws.save(&path, doc.rope(), doc.format, None, false) {
            Ok(saved) => {
                self.ws.refresh();
                self.report_saved(&path, saved);
            }
            Err(e) => self.fail(&e.to_string()),
        }
    }

    /// `:e!`: volta ao que está no disco. A troca entra no histórico e pode ser desfeita.
    fn reload(&mut self, now: u64) {
        let Some(path) = self.doc.path.clone() else {
            return self.fail("nota sem nome; nada a recarregar");
        };
        let file = match self.ws.load(&path) {
            Ok(file) => file,
            Err(e) => return self.fail(&e.to_string()),
        };
        let cursor = self.doc.cursor.byte;
        match self.doc.buffer.replace_with(&file.rope, cursor, now) {
            Ok(change) => {
                // O cursor fica onde estava, a menos que o trecho dele tenha mudado.
                if let Some(c) = change.filter(|c| cursor > c.start) {
                    let after = cursor.saturating_sub(c.old_end);
                    let moved = if after > 0 {
                        c.new_end + after
                    } else {
                        c.start
                    };
                    self.doc.cursor = Cursor::at(self.doc.rope().grapheme_floor(moved));
                }
                self.doc.format = file.format;
                self.doc.stamp = Some(file.stamp);
                self.doc.buffer.mark_saved();
                self.publish();
                self.say(format!("{path} recarregado do disco"));
            }
            Err(e) => self.fail(&format!("recarga recusada: {e}")),
        }
    }

    // ---- navegação --------------------------------------------------------------

    /// Troca a nota aberta. Recusa se houver alterações pendentes, a menos que `discard`.
    fn open(&mut self, path: &str, discard: bool) -> bool {
        if self.doc.path.as_deref() == Some(path) && !discard {
            return true;
        }
        if self.doc.buffer.is_modified() && !discard {
            self.fail("há alterações não salvas; :w salva, :e! descarta");
            return false;
        }
        match read_document(&self.ws, path) {
            Ok(doc) => {
                let new = doc.stamp.is_none();
                self.doc = doc;
                self.live_due = None;
                self.ws.release_live();
                (self.top, self.left, self.backlink) = (0, 0, 0);
                self.update_backlinks();
                self.say(if new { "nota nova; :w grava" } else { "" });
                true
            }
            Err(e) => {
                self.fail(&e.to_string());
                false
            }
        }
    }

    /// Abre `path` em `line`, guardando a posição atual para `Ctrl-o`.
    fn jump(&mut self, path: &str, line: Option<usize>, discard: bool) -> bool {
        let from = self.doc.path.clone().map(|path| Place {
            path,
            byte: self.doc.cursor.byte,
        });
        if !self.open(path, discard) {
            return false;
        }
        self.history.extend(from);
        if let Some(line) = line {
            self.doc.go_to_line(line);
        }
        true
    }

    fn back(&mut self) {
        let Some(place) = self.history.pop() else {
            return self.say("nenhuma posição anterior");
        };
        if self.open(&place.path, false) {
            // A nota pode ter encolhido desde então.
            self.doc.cursor = Cursor::at(self.doc.rope().grapheme_floor(place.byte));
        } else {
            self.history.push(place);
        }
    }

    fn follow_link(&mut self) {
        let Point { line, .. } = self.doc.point();
        let column = self.doc.cursor.byte - self.line_range().start;
        // Analisa até a linha do cursor, para saber se ela está em um bloco de código.
        let doc = parse(self.doc.rope().lines().take(line + 1));
        let under_cursor =
            |l: &&mdgraph::Link| l.line == line && (l.start..l.end).contains(&column);
        let Some(link) = doc.links.iter().find(under_cursor) else {
            return self.say("nenhum link sob o cursor");
        };
        let source = self.doc.path.clone().unwrap_or_default();
        let target = if link.target.is_empty() {
            Some((source, false))
        } else {
            let index = self.ws.index.read();
            let found = index.graph.resolve(&source, &link.target);
            found.map(|r| (r.path.to_owned(), r.ambiguous))
        };
        let Some((path, ambiguous)) = target else {
            return self.fail(&format!("{0} não existe; :e {0} cria", link.target));
        };
        if !path.is_empty() && !self.jump(&path, None, false) {
            return;
        }
        if ambiguous {
            self.say(format!("há mais de uma nota com esse nome; aberta {path}"));
        }
        if let Some(section) = &link.section {
            let doc = parse(self.doc.rope().lines());
            match doc.find_section(section) {
                Some(heading) => self.doc.go_to_line(heading.line),
                None => self.fail(&format!("seção não encontrada: {section}")),
            }
        }
    }

    fn backlinks_key(&mut self, code: KeyCode, ctrl: bool) {
        let last = self.backlinks.len().saturating_sub(1);
        match code {
            KeyCode::Char('o') if ctrl => {
                self.mode = Mode::Normal;
                self.back();
            }
            KeyCode::Down | KeyCode::Char('j') => self.backlink = (self.backlink + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => self.backlink = self.backlink.saturating_sub(1),
            KeyCode::Char('B') => {
                self.panel = false;
                self.mode = Mode::Normal;
            }
            KeyCode::Enter => {
                if let Some(b) = self.backlinks.get(self.backlink).cloned() {
                    self.mode = Mode::Normal;
                    if self.jump(&b.source, Some(b.link.line), false) {
                        let line = self.line_range();
                        let at = (line.start + b.link.start).min(line.end);
                        self.doc.cursor = Cursor::at(self.doc.rope().grapheme_floor(at));
                    }
                }
            }
            _ => {}
        }
    }

    // ---- busca ------------------------------------------------------------------

    fn open_picker(&mut self, kind: PickerKind) {
        self.mode = Mode::Search;
        self.picker = Picker {
            kind,
            input: String::new(),
            items: Vec::new(),
            selected: 0,
            searching: None,
        };
        self.query_changed();
    }

    fn query_changed(&mut self) {
        self.picker.selected = 0;
        match self.picker.kind {
            PickerKind::Notes => self.filter_notes(),
            PickerKind::Content => {
                self.picker.items.clear();
                self.picker.searching = None;
                match ContentQuery::new(&self.picker.input) {
                    None => self.ws.cancel_search(),
                    Some(query) => {
                        let path = self.doc.path.clone();
                        let live = path.map(|p| (p, self.doc.rope().clone()));
                        self.picker.searching = self.ws.search(query, live);
                        if self.picker.searching.is_none() {
                            self.fail("a busca parou; salve e reabra o mdforge");
                        }
                    }
                }
            }
        }
    }

    fn filter_notes(&mut self) {
        let index = self.ws.index.read();
        let hits = search_notes(&index.graph, &self.picker.input).into_iter();
        self.picker.items = hits
            .map(|(path, _)| Item {
                detail: index.graph.title(&path).to_owned(),
                line: None,
                path,
            })
            .collect();
        let last = self.picker.items.len().saturating_sub(1);
        self.picker.selected = self.picker.selected.min(last);
    }

    fn search_key(&mut self, code: KeyCode, ctrl: bool) {
        let last = self.picker.items.len().saturating_sub(1);
        match code {
            KeyCode::Char('n') if ctrl => {
                self.picker.selected = (self.picker.selected + 1).min(last)
            }
            KeyCode::Char('p') if ctrl => {
                self.picker.selected = self.picker.selected.saturating_sub(1);
            }
            KeyCode::Down => self.picker.selected = (self.picker.selected + 1).min(last),
            KeyCode::Up => self.picker.selected = self.picker.selected.saturating_sub(1),
            KeyCode::Char(c) if !ctrl => {
                self.picker.input.push(c);
                self.query_changed();
            }
            KeyCode::Backspace => {
                if self.picker.input.pop().is_some() {
                    self.query_changed();
                }
            }
            KeyCode::Enter => {
                if let Some(item) = self.picker.items.get(self.picker.selected) {
                    let (path, line) = (item.path.clone(), item.line);
                    self.leave_mode();
                    self.jump(&path, line, false);
                }
            }
            _ => {}
        }
    }
}

/// Lê a nota; se o arquivo não existe, começa uma nota nova com esse nome.
fn read_document(ws: &Workspace, path: &str) -> Result<Document, VaultError> {
    let file = match ws.load(path) {
        Ok(file) => Some(file),
        Err(VaultError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    Ok(Document::new(Some(path.to_owned()), file))
}
