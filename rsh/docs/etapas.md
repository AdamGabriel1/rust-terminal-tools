# Decisões e chamadas de sistema por etapa

Cada etapa é um commit. Use `git log --oneline` e `git show` para acompanhar a evolução.

## 1. Laço e comandos externos

**Chamadas:** `fork`, `execve`, `waitpid`, `access`, `_exit`

- `fork` + `execve` direto, sem `std::process::Command`. Fica visível a janela entre os dois, onde depois entram pipes, redirecionamentos e grupos.
- `fork` só é seguro para rodar código comum no filho se houver uma única thread. Um teste confere `Threads: 1` em `/proc/$$/status`.
- O filho sai com `_exit`, para não rodar os destrutores do pai.
- 127 significa não encontrado; 126, encontrado mas não executável.

## 2. Lexer e parser

**Chamadas:** nenhuma

- Uma palavra é uma lista de pedaços, com ou sem aspas. `a"*"b` precisa lembrar que só o `*` é literal, e uma `String` simples perderia isso.
- O erro separa "está errado" de "está incompleto". O segundo faz o shell pedir outra linha.

## 3. Builtins

**Chamadas:** `chdir`, `getcwd`

- `exit` não chama `std::process::exit`: devolve `Err(Unwind::Exit)`. O mesmo caminho serve depois para Ctrl+C, `break` e `continue`.
- `cd` é lógico, como o padrão POSIX: `cd link; cd ..` volta para onde o link está.
- Variáveis ficam numa tabela do shell. O ambiente do processo não é alterado; ele é montado na hora do `execve`.

## 4. Redirecionamentos

**Chamadas:** `openat`, `dup2`, `fcntl` (`F_DUPFD_CLOEXEC`, `F_SETFD`), `close`

- Tudo é aberto com `O_CLOEXEC`. Só o que passa por `dup2` chega ao programa.
- Num builtin, o shell copia os descritores originais para números a partir de 10 e os devolve no `Drop`, mesmo se houver erro no meio.

## 5. Pipes

**Chamadas:** `pipe2`

- Todos os processos são criados antes de qualquer espera. Esperar um por um travaria assim que um pipe (64 KB) enchesse.
- O pai fecha suas pontas a cada volta; o `OwnedFd` faz isso no fim do escopo.
- Cada elemento roda num processo próprio, inclusive builtins. Por isso `cd / | cat` não muda o diretório, igual ao dash.

## 6. Expansões

**Chamadas:** `openat`, `getdents64`, `statx` (por meio de `std::fs`)

- Ordem POSIX: til, variáveis, separação em campos, globbing.
- Cada caractere leva a marca "pode ser curinga". Assim `"$A"` com `A='*'` continua literal.
- O casador de padrões guarda só o último `*`, sem retrocesso exponencial.
- Padrão sem correspondência fica como foi escrito.

## 7. Operadores

**Chamadas:** nenhuma nova

- `&&` e `||` têm a mesma precedência, da esquerda para a direita. `a || b && c` é `(a || b) && c`.
- Um erro de sintaxe impede a linha inteira, porque a análise vem antes da execução.

## 8. Jobs

**Chamadas:** `setpgid`, `tcsetpgrp`, `tcgetpgrp`, `tcgetattr`, `tcsetattr`, `kill`, `sigaction`, `waitpid` com `WUNTRACED`, `WCONTINUED` e `WNOHANG`

- Cada pipeline é um grupo de processos. O terminal envia Ctrl+C e Ctrl+Z ao grupo que está na frente.
- O shell ignora SIGTTOU. Sem isso, ele próprio pararia ao retomar o terminal.
- Os filhos voltam esses sinais ao padrão antes do `execve`, porque "ignorado" é herdado.
- `waitpid(-1)` recolhe qualquer filho, inclusive os do fundo.
- Durante o prompt, um handler de SIGCHLD recolhe os filhos na hora. Ele só usa `waitpid` e atômicos, que são seguros dentro de um handler. Fora do prompt fica desligado, o que evita disputa com a espera normal.
- Sem terminal não há grupos. Comandos com `&` ignoram SIGINT e leem de `/dev/null`, como manda o POSIX.
- Os testes usam um pseudoterminal real (`openpty`, `setsid`, `TIOCSCTTY`).

## 9. Interativo

**Chamadas:** `tcsetattr`, `poll` e `read`, feitas pelo rustyline

- O histórico é gravado a cada comando, com permissão 0600. Linhas iniciadas por espaço não entram.
- O Tab usa o `PATH` do shell, não o do processo.
- O terminal volta ao modo normal antes de cada comando.

## 10. Scripts

**Chamadas:** nenhuma nova; `execve` de `/proc/self/exe` para textos sem `#!`

- Terminal, arquivo e `-c` usam o mesmo laço. Cada comando roda assim que está completo.
- Num arquivo ou em `-c`, o primeiro erro de sintaxe para tudo com status 2. Pela entrada padrão, o shell avisa e continua.
- A entrada padrão é lida byte a byte. Um buffer engoliria dados destinados aos comandos do script.
- O aninhamento é limitado a 100, porque estourar a pilha derrubaria o shell.
- `break` e `continue` entraram por serem parte do uso normal de laços.

## Defeitos achados pela revisão

- `rsh -c 'while true; do pwd; done' | head -1` nunca terminava: SIGPIPE estava ignorado. Agora só o modo interativo ignora.
- O buffer de stdout podia guardar bytes de uma escrita que falhou. Os builtins passaram a usar `write` direto.
- `2>&7` com o 7 fechado causava pânico dentro da `dup2_raw` do nix. O rsh chama `libc::dup2`.
- Um Ctrl+C dado logo depois do Enter podia se perder, e o comando seguia rodando. Havia duas janelas:
  - no filho, entre assumir o terminal e restaurar o SIGINT. Agora o sinal é restaurado antes;
  - no shell, entre o Enter e o filho assumir o terminal. Agora o shell repassa o sinal ao job.

  O teste `ctrl_c_durante_a_criacao_do_processo` faz 150 tentativas em instantes diferentes.
