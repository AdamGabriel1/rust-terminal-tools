# rust-terminal-tools

Coleção de ferramentas de terminal escritas em Rust. Cada pasta é um projeto independente, com seu próprio `Cargo.toml`, e o histórico de cada um foi preservado neste repositório.

## Projetos

| Pasta | O que faz |
|---|---|
| [`facet`](./facet) | Editor TUI modular, com dashboards especializados por tipo de arquivo |
| [`gitx`](./gitx) | Atalhos de Git para o terminal, com ações que apagam ou reescrevem histórico seguras por padrão |
| [`minisql`](./minisql) | Motor SQL minimalista (`SELECT`) sobre arquivos CSV, sem dependências externas |
| [`niri-status`](./niri-status) | Linha de status para o [niri](https://github.com/niri-wm/niri): workspace, janela ativa e bateria |
| [`ocupa`](./ocupa) | Mostra o que mais ocupa espaço em uma pasta, em texto ou JSON |
| [`pomo`](./pomo) | Temporizador Pomodoro com notificações do sistema e registro de focos |
| [`snip`](./snip) | Guarda comandos frequentes, com busca, placeholders e confirmação antes de executar |
| [`tarefas-tui`](./tarefas-tui) | Gerenciador de tarefas com interface de teclado, feito com [ratatui](https://ratatui.rs) |

## Como usar

Entre na pasta do projeto e siga o README dele, que descreve a instalação e o uso.

## Testes

```bash
cd <projeto>
cargo test
```

Alguns testes de integração do `gitx` criam repositórios temporários e exigem identidade configurada no Git (`git config --global user.name` e `user.email`).

## Licença

Nem todos os projetos declaram licença. Veja o arquivo `LICENSE` de cada pasta, quando existir.
