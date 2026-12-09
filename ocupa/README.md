# ocupa

Mostra o que mais ocupa espaço em uma pasta, em texto ou JSON. Um `du` com barras proporcionais, pensado para a pergunta "por que meu disco está cheio?".

```sh
cargo install --path .
ocupa ~ -n 20
ocupa ~/projetos -p 2 --ignorar node_modules,target,.git
ocupa -x / -n 10              # sem entrar em outros discos ou montagens
ocupa --json ~/Downloads | jq '.itens[] | select(.bytes > 1e9)'
```

## O que ele mede

- **Espaço alocado no disco** por padrão, como `du`: o que realmente ocupa, não o tamanho lógico. Use `-a` para o tamanho aparente.
- **Hardlinks contam uma vez**, então um arquivo com cópia por link não infla o total.
- **Links simbólicos não são seguidos.**
- **Itens sem permissão de leitura são pulados** sem interromper o relatório.

## Opções

| Opção | Descrição |
|---|---|
| `-n N` | Quantos itens mostrar (padrão 15) |
| `-p N` | Profundidade da árvore. `-p 2` mostra também os filhos de cada pasta listada |
| `-a`, `--aparente` | Tamanho aparente em vez do espaço alocado |
| `-x`, `--um-fs` | Não entra em outros sistemas de arquivos |
| `--ignorar a,b` | Nomes a pular, em qualquer nível |
| `--json` | Saída em JSON: `{"raiz", "itens": [{"nome", "bytes", "pasta", "filhos"}]}` |
| `-V`, `-h` | Versão e ajuda |

A saída é ordenada do maior para o menor em cada nível.

## Desenvolvimento

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

Sem dependências externas: só a biblioteca padrão do Rust. Requer Linux ou outro Unix para medir com precisão; em outros sistemas, cai no tamanho aparente.

## Licença

MIT. Veja [LICENSE](LICENSE).
