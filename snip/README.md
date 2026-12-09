# snip

Guarda comandos que você usa com frequência, com busca, placeholders e confirmação antes de executar. Um arquivo de texto simples, sem banco de dados.

## Instalação

```sh
cargo install --path .
```

## Uso

```sh
snip add logs "journalctl -u {{servico}} -f"
snip add enviar "scp {{arquivo}} {{usuario}}@{{host}}:/tmp"
snip list
snip find journal
snip show logs
snip run enviar        # pede arquivo, usuario e host; mostra o comando; pede confirmação
snip copy logs         # pede os valores e copia para a área de transferência
snip edit              # abre o arquivo no seu $EDITOR
snip rm logs
```

## Placeholders

`{{nome}}` vira uma pergunta na hora de rodar ou copiar. O mesmo nome aparecendo várias vezes pergunta uma vez só. Valores vazios não são aceitos.

## Confirmação

`run` sempre mostra o comando final e só executa com `s`. `copy` nunca executa nada: só coloca o texto na área de transferência, usando `wl-copy` (Wayland), `xclip` ou `xsel`.

## Arquivo

`~/.config/snip/snippets.tsv` (ou `$SNIP_FILE`, ou `-f caminho` em qualquer comando), uma linha por snippet no formato `nome<TAB>comando`. Edite à vontade com `snip edit`.

## Desenvolvimento

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## Licença

MIT. Veja [LICENSE](LICENSE).
