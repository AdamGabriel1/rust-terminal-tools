# rsh

Um shell para Linux escrito em Rust, como projeto de estudo. Tem lexer, parser e execução próprios: nenhum comando é repassado ao `sh` ou ao `bash`.

```sh
cargo run --release                        # interativo
cargo run --release -- script.sh arg1      # arquivo
cargo run --release -- -c 'echo oi | wc'   # texto
cargo test                                 # todos os testes
```

As decisões e as chamadas de sistema de cada etapa estão em [docs/etapas.md](docs/etapas.md).

## Implementado

- **Comandos** externos pelo `PATH`, com status 126 e 127 como em POSIX
- **Sintaxe**: aspas simples e duplas, `\`, comentários, continuação de linha, erros com linha e coluna
- **Builtins**: `bg`, `break`, `cd`, `continue`, `exit`, `export`, `fg`, `jobs`, `pwd`, `unset`
- **Redirecionamentos**: `<`, `>`, `>>`, `2>`, `2>&1`, com qualquer descritor de 0 a 9
- **Pipes** com qualquer número de comandos
- **Expansões**: `$VAR`, `${VAR}`, `$?`, `$$`, `$!`, `$0`, `$1`…, `$#`, `$@`, `$*`, `~`, `~usuario`, `*`, `?`, `[a-z]`, `[!a-z]`
- **Atribuições**: `X=1` e `X=1 comando`
- **Operadores**: `&&`, `||`, `;`, `!`
- **Jobs**: `&`, Ctrl+C, Ctrl+Z, um grupo de processos por job, devolução do terminal
- **Interativo**: histórico em `~/.rsh_history` (ou `$HISTFILE`), edição de linha, Ctrl+R, Tab para comandos e arquivos
- **Scripts**: `if`/`elif`/`else`, `for`, `while`, aninhados, com pipes e redirecionamentos

## Falta

Estes casos geram erro de sintaxe claro:

- `$(comando)`, crases e `$((conta))`
- `${VAR:-padrão}` e os outros operadores de `${ }`
- heredoc (`<<`), `<>`, `>|`
- `( )`, `{ }`, funções, `case`, `until`

Estes ainda não existem como comando: `:`, `read`, `wait`, `kill %n`, `set`, `shift`, `trap`, `exec`, `eval`, `.`, `alias`.
O `kill` externo funciona com PID.

## Diferenças em relação a POSIX

- `$IFS` é ignorado: a separação em campos usa sempre espaço, tab e nova linha.
- `[[:alpha:]]` e as outras classes de caracteres não são reconhecidas no globbing.
- Nomes de arquivo que não são UTF-8 não aparecem no globbing.
- `cd` não aceita `-P` nem usa `CDPATH`.
- Erro de redirecionamento em builtin não encerra um script.
- `jobs` e os avisos usam texto em português.
- Scripts têm limite de 100 níveis de aninhamento.

Um dos testes roda mais de 30 trechos no rsh, no `dash` e no `bash` e exige saída e status iguais.

## Organização

| Arquivo | Papel |
|---|---|
| `lexer.rs` | texto → tokens, marcando o que veio entre aspas |
| `parser.rs` | tokens → AST |
| `expand.rs` | `~`, variáveis, campos e globbing |
| `exec.rs` | percorre a AST, cria processos e pipes |
| `redirect.rs` | abre arquivos, troca e restaura descritores |
| `jobs.rs` | tabela de jobs, `waitpid`, terminal |
| `builtins.rs` | comandos internos |
| `shell.rs` | variáveis e estado |
| `input.rs` | laço de leitura, comum a terminal, arquivo e `-c` |
| `repl.rs` | rustyline |
| `sys.rs` | todo o `unsafe` |

`main.rs` declara `#![deny(unsafe_code)]`. Só `sys.rs` tem permissão, e cada bloco traz um comentário `SAFETY` com a justificativa.

## O que aprendi

- **`cd` precisa ser interno.** O diretório atual pertence ao processo; um filho mudaria só o dele.
- **A ordem dos redirecionamentos importa.** `2>&1` copia o destino que o descritor 1 tem naquele instante. Por isso `>f 2>&1` e `2>&1 >f` são diferentes.
- **Um pipe só termina quando todas as cópias da ponta de escrita fecham.** Se o shell esquece uma aberta, o leitor espera para sempre.
- **`dup2(n, n)` não faz nada**, nem limpa o `CLOEXEC`. É um caso especial de verdade.
- **Rust ignora SIGPIPE por padrão**, e isso passa pelo `execve`. Sem restaurar o sinal, `yes | head` não para como deveria. O mesmo problema aparecia no próprio shell, com `rsh script | head`.
- **`setpgid` precisa ser chamado no pai e no filho**, porque não dá para saber quem roda primeiro.
- **Ctrl+C é o terminal que envia**, para o grupo em primeiro plano. O shell sobrevive porque está em outro grupo.
- **Zumbi é só um status não lido.** Para não deixar nenhum com o prompt parado, é preciso tratar SIGCHLD.
- **Biblioteca também tem bug.** A `dup2_raw` do nix 0.31 entra em pânico quando `dup2` falha. Um teste de `2>&7` revelou isso.
- **Buffer de saída e troca de descritor não combinam.** Bytes de uma escrita que falhou podem sair depois, em outro arquivo.
- **Corrida só aparece com insistência.** Os testes passavam, mas repetidos com a máquina ocupada mostraram que um Ctrl+C dado logo após o Enter podia se perder.
