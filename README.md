# rust-terminal-tools

Ferramentas de terminal e de desenvolvimento em Rust. Cada pasta é um projeto independente, com o histórico de commits preservado.

## Projetos

| Pasta | O que faz | Como rodar (dentro da pasta) |
|---|---|---|
| [`facet`](./facet) | Editor TUI modular, com painéis por tipo de arquivo | `cargo run -- arquivo.txt` |
| [`Forge`](./Forge) | Linter, formatter e adoção incremental para Python, sobre tree-sitter | `cargo install --path crates/forge-cli`<br>`forge check src/` |
| [`gitx`](./gitx) | Atalhos de Git com ações destrutivas seguras por padrão | `cargo install --path .`<br>`gitx status` |
| [`mdforge`](./mdforge) | Notas Markdown no terminal, com backlinks ao vivo. A busca usa o `gosearch`, de [go-devtools](https://github.com/AdamGabriel1/go-devtools/tree/main/gosearch-fts) | `cargo run --release -- ~/notas` |
| [`minisql`](./minisql) | `SELECT` sobre arquivos CSV, sem dependências externas | `cargo run -- dados` |
| [`niri-status`](./niri-status) | Linha de status para o niri e módulo do Waybar | `cargo run -- --uma-vez` |
| [`ocupa`](./ocupa) | Mostra o que mais ocupa espaço em uma pasta | `cargo run -- ~ -n 20` |
| [`polyenv`](./polyenv) | Linguagens, versões e dependências por projeto, usando mise, uv e pnpm | `cargo install --path . --locked`<br>`polyenv doctor` |
| [`pomo`](./pomo) | Temporizador Pomodoro com notificações e registro de focos | `cargo run` |
| [`rsh`](./rsh) | Shell para Linux com lexer, parser e execução próprios | `cargo run --release` |
| [`snip`](./snip) | Guarda comandos frequentes, com busca e confirmação antes de executar | `cargo install --path .`<br>`snip list` |
| [`tarefas-tui`](./tarefas-tui) | Lista de tarefas com interface de teclado | `cargo run -- tarefas.txt` |

O README de cada pasta traz os detalhes de instalação, uso e testes.

## Baixar só um projeto

```bash
git clone --filter=blob:none --sparse https://github.com/AdamGabriel1/rust-terminal-tools
cd rust-terminal-tools
git sparse-checkout set facet
```

Troque `facet` pela pasta que você quer.

## Licença

MIT. Veja [LICENSE](LICENSE).
