# pomo

Temporizador Pomodoro para o terminal. Por padrão: 25 minutos de foco, 5 de pausa curta e, a cada 4 focos, 15 de pausa longa. Cada foco concluído é registrado, opcionalmente com o nome da tarefa, e você consulta o total do dia ou da semana.

## Instalação

```sh
cargo install --path .
```

## Uso

```sh
pomo                                  # ciclo padrão
pomo -t "estudar índices SQL"         # registra cada foco com a tarefa
pomo --foco 50 --pausa 10 --pausa-longa 20 --ciclos 3
pomo --teste                          # 5s de foco, para testar o fluxo
pomo hoje                             # minutos de foco de hoje
pomo semana 7                         # minutos por dia nos últimos 7 dias
pomo estatisticas 30                  # idem, e as tarefas mais trabalhadas
```

Notificações do desktop usam `notify-send`, se estiver instalado. Sem ele, o aviso aparece só no terminal.

## Opções

| Opção | Padrão | Descrição |
|---|---|---|
| `--foco MIN` | 25 | Duração do foco (1 a 600 minutos) |
| `--pausa MIN` | 5 | Pausa curta |
| `--pausa-longa MIN` | 15 | Pausa longa |
| `--ciclos N` | 4 | Focos até a pausa longa |
| `-t`, `--tarefa TEXTO` | | Rótulo registrado em cada foco concluído |
| `--silencioso` | | Não emite o sinal sonoro do terminal |
| `--teste` | | 5s de foco, 2s e 3s de pausa |

## Registro

Arquivo `~/.local/share/pomo/sessoes.tsv` (ou `$POMO_FILE`), um foco por linha:

```
2026-06-01	25	estudar índices SQL
2026-06-01	25
```

O formato antigo, sem a coluna de tarefa, continua válido. Só focos **completos** são registrados: parar no meio não conta.

## Desenvolvimento

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## Licença

MIT. Veja [LICENSE](LICENSE).
