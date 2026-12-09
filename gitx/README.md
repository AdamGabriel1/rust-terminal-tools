# gitx

Atalhos de Git para o terminal. Chama o `git` por baixo e mostra o resultado de forma mais legível. Ações que apagam ou reescrevem histórico são seguras por padrão.

## Instalação

```sh
cargo install --path .
```

Requer `git` no PATH.

## Comandos

```sh
gitx status                      # branch, staged, modificados, não rastreados
gitx log 20                      # últimos 20 commits
gitx log --autor "Adam"          # só de um autor
gitx branches                    # branches com data do último commit
gitx limpar                      # lista branches já mescladas (não remove nada)
gitx limpar --aplicar            # remove as mescladas (git branch -d, recusa se não estiver mesclada)
gitx commit "mensagem"           # commita o que já está em stage
gitx desfazer                    # desfaz o último commit, mantendo as alterações
gitx sync                        # fetch + pull somente fast-forward
```

## Segurança

- `limpar` não remove nada sem `--aplicar`, e usa `git branch -d`, que recusa branches não mescladas.
- `desfazer` recusa quando o último commit já está no remoto, porque reescreveria histórico público.
- `commit` não adiciona arquivos: só commita o que você já colocou em stage com `git add`.
- `sync` nunca faz merge nem rebase automático: só avança se for fast-forward.

## Desenvolvimento

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

Os testes de integração criam repositórios Git temporários, inclusive um remoto local.

## Licença

MIT. Veja [LICENSE](LICENSE).
