# Facet

> Editor TUI modular com dashboards especializados por tipo de arquivo.

Facet é um editor de texto para terminal escrito em Rust. Em vez de tratar todo
arquivo como texto puro, o Facet expõe uma "face" estruturada para cada tipo de
arquivo (`.env`, `.json`, ...) na forma de um **dashboard** — uma view que
entende a semântica do arquivo e permite edição estruturada — mantendo o
buffer de texto como fonte de verdade.

Este repositório entrega **M1 + M2** do MVP: esqueleto funcional + contrato
[`Dashboard`](src/dashboard/mod.rs) provado por um dashboard trivial
([`TextViewDashboard`](src/dashboard/text_view.rs)) que renderiza texto cru.

---

## Status do MVP

| Milestone | Descrição | Status |
|-----------|-----------|--------|
| M1 | Esqueleto: ratatui+crossterm, layout, abrir/salvar, vim básico | ✅ Pronto |
| M2 | Trait `Dashboard`, registry, `text_view`, palette `w`/`q` | ✅ Pronto |
| M3 | Dashboard `.env` (parse, render, edição inline, warnings, diff) | 🚧 Futuro |
| M4 | Dashboard `.json` (árvore, folding, edição estruturada) | 🚧 Futuro |
| M5 | Project wizard (`:new`, 3 templates embutidos) | 🚧 Futuro |
| M6 | Polimento: config.toml, README, logging, release build | 🚧 Futuro |

Critérios de aceitação globais do MVP que já estão verdes:

- ✅ `cargo test` — 54 testes passando.
- ✅ `cargo clippy -- -D warnings` — limpo.
- ✅ Binário release em Linux x86_64: **2.25 MB** (limite do MVP: < 10 MB).

---

## Stack

| Crate | Versão | Uso |
|-------|--------|-----|
| `ratatui` | 0.30 | Renderização TUI |
| `crossterm` | 0.29 | Eventos de terminal (raw mode, keys) |
| `ropey` | 1.6 | Buffer de texto (rope) |
| `serde_json` | 1 (com `preserve_order`) | Parse de JSON preservando ordem (M4) |
| `toml` | 0.8 | Config do Facet |
| `nucleo-matcher` | 0.3 | Fuzzy matching na command palette |
| `clap` | 4 (derive) | Parsing de args CLI |
| `anyhow` + `thiserror` | — | Erros: anyhow na borda, thiserror em libs |
| `tracing` + `tracing-appender` | — | Logs em arquivo (nunca em stderr) |
| `directories` | 5 | Paths de config/state por plataforma |

Nenhum runtime de scripting (sem Lua, JS, WASM). Plugins são traits Rust.

---

## Build

Requer Rust 1.74+ (testado com 1.100 stable).

```bash
cargo build              # dev
cargo build --release    # release otimizado (lto, strip, panic=abort)
cargo test               # 54 testes
cargo clippy -- -D warnings   # clippy limpo
```

O binário release fica em `target/release/facet`.

---

## Uso

```bash
facet path/to/file.txt       # abre arquivo (texto cru)
facet .env                   # abre .env (M3: dashboard .env; M2: text_view)
facet package.json           # abre JSON (M4: dashboard .json; M2: text_view)
facet                        # scratch buffer + file tree do CWD
facet --filetype json foo.txt   # força tipo de arquivo
```

### Atalhos (M1 + M2)

#### Modo Normal

| Tecla | Ação |
|-------|------|
| `h` `j` `k` `l` ou setas | mover cursor |
| `0` | início da linha |
| `$` | fim da linha |
| `gg` | topo do arquivo |
| `G` | final do arquivo |
| `i` | entrar em modo Insert |
| `a` | insert após cursor |
| `A` | insert no fim da linha |
| `I` | insert no início da linha |
| `o` | abrir linha abaixo e entrar em Insert |
| `O` | abrir linha acima e entrar em Insert |
| `x` | deletar caractere sob o cursor |
| `dd` | deletar linha atual |
| `u` | undo |
| `Ctrl+r` | redo (também aceita `Ctrl+z` para undo) |
| `/` | entrar em modo Search |
| `n` | próxima ocorrência da busca |
| `:` | abrir command palette |
| `q` | sair |
| `Esc` | limpar pending / voltar ao Normal |

#### Modo Insert

| Tecla | Ação |
|-------|------|
| caracteres | inserir no cursor |
| `Enter` | quebra de linha |
| `Backspace` | deletar anterior (funde linhas se no início) |
| `Tab` | inserir 4 espaços |
| `Esc` | voltar ao Normal |

#### Modo Command (palette aberta)

| Tecla | Ação |
|-------|------|
| caracteres | filtrar comandos (fuzzy via nucleo) |
| `↑` `↓` | navegar matches |
| `Enter` | executar comando selecionado |
| `Backspace` | apagar último char (ou fechar palette se vazia) |
| `Esc` ou `Ctrl+c` | cancelar |

Comandos built-in: `w` (salvar), `q` (sair), `wq` (salvar e sair). Comandos de
dashboard aparecem com prefixo (`env.`, `json.`) a partir do M3.

#### Modo Search

| Tecla | Ação |
|-------|------|
| caracteres | append ao query |
| `Enter` | pular para próxima ocorrência |
| `Backspace` | apagar (ou sair se vazio) |
| `Esc` | cancelar |

### Saída de emergência

`Ctrl+C` encerra o programa a partir de qualquer modo. O terminal é sempre
restaurado pelo `Drop` do `TerminalGuard`, mesmo em pânico.

---

## Configuração

Path: `~/.config/facet/config.toml` (Linux/macOS). Formato TOML:

```toml
[core]
leader = "space"   # ou "\\" ou um único caractere

[ui]
theme = "default"  # MVP: apenas "default" é honrado; outros valores
                   # emitem warning no log e são ignorados
```

No MVP M2 apenas `core.leader` é parseado; o resto é aceito mas não efetivo
(com warning no log).

### Logs

Logs vão para `~/.local/state/facet/facet.log` (Linux) — nunca para stderr
(pois stderr faz parte da TUI). Variável `RUST_LOG` controla o nível
(`info` default).

---

## Arquitetura

```
src/
  main.rs              # entrypoint, clap, setup do terminal, tracing
  app.rs               # App: estado global, loop de eventos, roteamento
  buffer.rs            # Buffer: rope + path + dirty + undo/redo
  filetype.rs          # detecção de tipo (filename + ext + content sniff)
  config.rs            # ~/.config/facet/config.toml
  keymap.rs            # leader key (resolvido da config)
  dashboard/
    mod.rs             # trait Dashboard, DashboardRegistry, FacetKey,
                       # FacetFrame, FacetRect, FacetStyle, Command,
                       # Diagnostic, Ctx — o contrato central
    text_view.rs       # TextViewDashboard: fallback que prova o trait
  ui/
    layout.rs          # sidebar + editor + statusbar
    statusbar.rs       # modo, path, dirty, filetype, L:C, E:n W:n
    filetree.rs        # árvore de arquivos no diretório do buffer
    command_palette.rs # palette com fuzzy matching (nucleo)
```

### Contrato central: `trait Dashboard`

O coração do Facet é o trait [`Dashboard`](src/dashboard/mod.rs). Cada tipo de
arquivo tem um dashboard que:

1. Declara via `probe(path, head)` se trata o arquivo.
2. Renderiza a "face" estruturada via `render(buf, area, frame)`.
3. Trata teclas via `on_key(key, buf)`, retornando `Consumed` ou `Ignored`.
4. Emite `Diagnostic`s para a status bar via `diagnostics(buf)`.
5. Expõe `Command`s à palette via `commands()` / `run_command()`.

#### Encapsulamento obrigatório

A assinatura do trait **não referencia nenhum tipo de `ratatui` ou
`crossterm`**. Tipos próprios do Facet encapsulam as dependências:

| Tipo Facet | Encapsula |
|-----------|-----------|
| `FacetKey`, `FacetCode`, `FacetModifiers` | `crossterm::event::KeyEvent` |
| `FacetFrame` | `ratatui::Frame` |
| `FacetRect` | `ratatui::layout::Rect` |
| `FacetStyle`, `FacetColor` | `ratatui::style::Style`, `Color` |
| `FacetLine`, `FacetSpan` | `ratatui::text::Line`, `Span` |

A única exceção é `FacetKey::from_crossterm`, que é o ponto único de
conversão e mora no módulo `dashboard`. Esse isolamento é o que permitirá,
no futuro, rodar dashboards em runtimes alternativos (WASM/Lua) sem quebrar
o contrato.

#### `text_view` prova o contrato

[`TextViewDashboard`](src/dashboard/text_view.rs) é o dashboard trivial:
- `probe` retorna sempre `None` (é o fallback, nunca ativamente matcheia).
- `on_key` retorna sempre `Ignored` (todo input vai para o editor genérico).
- `diagnostics` retorna `Vec::new()` (texto cru não tem diagnósticos).
- `render` desenha as linhas visíveis e posiciona o cursor usando o estado
  do editor genérico recebido via `sync_editor_state` (método default no-op
  no trait, sobrescrito por `text_view`).

Se `text_view` cabe no trait sem gambiarras, o trait está bom para os
dashboards estruturados de M3+ (env, json).

### `DashboardRegistry`

```
DashboardRegistry::default()  // sem dashboards registrados no M2
  .probe(path, head)           // tenta cada probe; fallback → TextViewDashboard
```

A partir do M3, dashboards `.env` e `.json` serão registrados via
`register::<EnvDashboard>()` e `register::<JsonDashboard>()`. A ordem de
registro é a ordem de probe; o primeiro match vence; `text_view` é sempre o
fallback.

---

## Testes

```bash
cargo test
```

54 testes unitários cobrem:

- `buffer.rs` — insert/remove, char_idx_of, pos_of round-trip, undo/redo,
  save/reload roundtrip
- `filetype.rs` — detecção por filename, extensão (case-insensitive),
  content sniff, fallback
- `dashboard/mod.rs` — `FacetKey::from_crossterm`, `FacetRect` round-trip,
  registry fallback para text_view, Stub dashboard (probe returns None)
- `dashboard/text_view.rs` — id, probe, on_key, diagnostics
- `ui/layout.rs` — layout com e sem sidebar
- `ui/statusbar.rs` — contagem de severidades
- `ui/filetree.rs` — move_up/down com clamp
- `ui/command_palette.rs` — fuzzy match, navegação, execução, dashboard cmds
- `app.rs` — modo inicial, anexação do text_view, clamp de cursor por modo,
  scroll, search wrap-around, `gg` pending

---

## Não-objetivos (MVP)

- LSP, autocompletar, goto-definition
- Debugger, breakpoints
- Refactoring, rename simbólico
- Suporte a YAML, TOML, INI, HCL, XML (só .env e .json)
- Plugins externos (Lua/WASM/JS) — trait Rust apenas
- Execução de comandos externos em wizards
- Multi-buffer (MVP abre 1 arquivo por vez)
- Temas customizáveis (só default)
- Mouse
- Windows (target: Linux + macOS)

---

## Licença

MIT OR Apache-2.0.
