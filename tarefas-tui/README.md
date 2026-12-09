# tarefas-tui

Gerenciador de tarefas no terminal, com interface de teclado. Feito com [ratatui](https://ratatui.rs) e Rust.

## Como rodar

```sh
cargo run -- tarefas.txt      # ou só `cargo run` para usar tarefas.txt no diretório atual
cargo run -- tarefas.txt --manual   # não salva sozinho
```

Por padrão, cada mudança é gravada no arquivo na hora. Com `--manual`, use `s` para salvar; se sair com alterações não salvas, o programa avisa e pede um segundo `q`.

## Teclas

| Tecla | Ação |
|---|---|
| `a` | Nova tarefa (Enter confirma, Esc cancela) |
| `e` | Editar o texto da tarefa selecionada |
| `espaço` ou `Enter` | Marca ou desmarca como feita |
| `d` ou `Delete` | Remove a tarefa selecionada (`u` desfaz) |
| `u` | Desfaz a última alteração (até 100 passos) |
| `/` | Busca por texto (Enter aplica; campo vazio limpa) |
| `f` | Alterna o filtro: todas, pendentes, feitas |
| `o` | Ordena por prioridade e prazo |
| `j` / `k` ou setas | Move a seleção |
| `s` | Salva (no modo `--manual`) |
| `q` | Sai |

## Prioridade e prazo

Ficam no próprio texto da tarefa, sem mudar o formato do arquivo:

```
[ ] pagar conta de luz !! @2026-12-10
[ ] enviar relatório !!!
[ ] comprar guaraná
```

- `!`, `!!` ou `!!!`: prioridade (aparece em vermelho na lista).
- `@AAAA-MM-DD`: prazo. Datas inválidas são ignoradas.
- `o` ordena: prioridade maior primeiro, depois prazo mais próximo, pendentes antes de feitas.

## Formato do arquivo

```
[x] comprar guaraná
[ ] estudar Rust
```

Linhas que não começam com `[x] ` ou `[ ] ` são ignoradas ao carregar.

## Desenvolvimento

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## Licença

MIT. Veja [LICENSE](LICENSE).
