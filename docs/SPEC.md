# mdforge: especificação e arquitetura

Editor e organizador de notas Markdown no terminal. Este documento descreve o
comportamento implementado.

## 1. Estrutura de texto: Rope

Escolha: **rope persistente** (árvore AVL de folhas de até 1024 bytes, nós em `Arc`).
Inserir, apagar e converter posições custam O(log n) em qualquer ponto do arquivo, sem o
custo O(distância) que o gap buffer paga quando o cursor salta (backlinks e busca saltam o
tempo todo). Clonar custa O(1), então a thread de indexação recebe um instantâneo do texto
sem copiar o arquivo e sem travar a edição.

Cada nó guarda quatro métricas da subárvore: bytes, caracteres (escalares Unicode),
unidades UTF-16 e quebras de linha.

Invariantes, conferidos por `Rope::check_invariants` durante os testes de propriedade:

1. toda folha é UTF-8 válido, com 1 a 1024 bytes (só a rope vazia tem folha vazia);
2. alturas de irmãos diferem em no máximo 1;
3. métricas de um ramo são a soma das métricas dos filhos;
4. duas folhas vizinhas somam mais de 1024 bytes, logo há no máximo ~2n/1024 folhas e a
   memória não se fragmenta com a edição.

Digitar cabe no caminho rápido: a folha é alterada no lugar se couber. O caminho geral é
`split` + `concat`. Nenhuma operação reconstrói o texto inteiro.

## 2. Documento e posições

| Unidade | Definição | Uso |
|---|---|---|
| byte | offset UTF-8, base 0; é a posição canônica | cursor, edição, histórico |
| caractere | escalar Unicode (`char`), base 0 | colunas, saída JSON |
| UTF-16 | unidades de código, base 0 | integração futura com LSP |
| `Point { line, col }` | base 0; `col` em caracteres desde o início da linha | navegação |
| célula | largura visual no terminal; TAB vai ao próximo múltiplo de 4 | renderização, subir/descer |

- Conversões são funções explícitas da `Rope` e devolvem `Result`. Offset fora do texto dá
  `OutOfBounds`; offset no meio de um codepoint (ou de um par substituto UTF-16) dá
  `NotCharBoundary`. Nada é arredondado em silêncio.
- `point_to_byte` recusa coluna além do fim da linha.
- A última linha existe mesmo vazia: `"a\n"` tem 2 linhas.
- O cursor anda por **grafema**: `é` decomposto, emoji com modificador e sequência ZWJ são um
  passo só, tanto ao mover quanto ao apagar.

Quebras de linha e BOM:

- Se **toda** quebra do arquivo é `\r\n`, a leitura normaliza para `\n` e a gravação repõe `\r\n`.
- Se o arquivo é misto, nada é normalizado: o `\r` fica no texto (exibido como `␍`).
- O BOM UTF-8 inicial é retirado na leitura e reposto na gravação.
- Consequência: abrir e salvar sem editar produz sempre um arquivo idêntico byte a byte.
- Texto colado tem `\r\n` e `\r` convertidos em `\n`.

Histórico: cada grupo de undo é uma única edição `{ posição, removido, inserido }`. Uma edição
se funde ao grupo anterior quando é do mesmo tipo (digitar, backspace ou delete), contígua e
ocorre até 1000 ms depois da última. Mover o cursor, trocar de modo ou salvar fecha o grupo. O
relógio é passado pelo chamador, portanto os testes são determinísticos. Desfazer até o estado
salvo volta a marcar o documento como não modificado.

## 3. Gramática de Markdown

O parser recebe linhas (não exige texto contíguo) e processa um documento por vez.

```text
documento   = { cerca | título | linha }
cerca       = abertura { linha } ( fechamento | fim da citação | fim do arquivo )
abertura    = prefixo ( "```" {"`"} info-sem-crase | "~~~" {"~"} info )
fechamento  = prefixo mesmo-caractere, quantidade >= abertura, só espaços depois
prefixo     = { espaço | tab | ">" }
título      = 0-3 espaços, 1-6 "#", ( espaço texto | fim da linha )
link        = "[[" alvo [ "#" seção ] [ "|" alias ] "]]"     (em uma única linha)
tag         = "#" { letra | dígito | "_" | "-" | "/" }        (ao menos um não dígito)
```

- Dentro de cerca, e dentro de código inline entre crases, `[[x]]` e `#x` são texto.
- Cerca sem fechamento vai até o fim do arquivo. Cerca aberta dentro de citação (`>`) termina
  quando a citação termina.
- Cerca aceita qualquer recuo, para funcionar dentro de listas. Bloco de código por recuo de 4
  espaços **não** é reconhecido como código.
- `\` escapa o caractere seguinte: `\[[x]]` e `\#x` são texto.
- `[[#seção]]` aponta para a própria nota. `[[a\|b]]` (forma usada em tabelas) equivale a `[[a|b]]`.
- `![[x]]` conta como link.
- `#` só inicia tag no começo da linha ou depois de espaço ou de um destes: `( [ { , ; : " '`.
- Título da nota: primeiro `#` de nível 1; sem ele, o nome do arquivo sem extensão.

## 4. Grafo de backlinks

**Identidade.** Uma nota é o caminho relativo ao vault, com `/`, incluindo a extensão
(`.md` ou `.markdown`). O título não participa da resolução.

**Normalização do alvo.** Tira espaços das pontas, troca `\` por `/`, tira `.md`/`.markdown`,
aplica Unicode NFC e, por padrão, converte para minúsculas (`--case-sensitive` desliga).

**Resolução**, a partir da nota de origem:

1. alvo com `./` ou `../`: relativo à pasta da origem, caminho exato; sair do vault não resolve;
2. alvo com `/` inicial: exato a partir da raiz;
3. alvo com pasta (`proj/nota`): caminho exato a partir da raiz ou sufixo de caminho em limite
   de pasta;
4. só o nome: toda nota com aquele nome, em qualquer pasta.

Com vários candidatos vence o menor, comparando nesta ordem: grafia idêntica ao alvo; caminho
completo igual ao alvo; mesma pasta da origem; menor profundidade; ordem alfabética do caminho.
O link é marcado `ambiguous`.

**Atualização incremental.** O índice invertido é `nome normalizado -> origens que citam esse
nome`. O destino é resolvido na consulta, então criar, apagar ou mover um arquivo muda o
resultado sem reprocessar as outras notas. Atualizar uma nota custa O(links dela).

- Links de uma nota para si mesma não aparecem como backlink.
- **Órfã**: nota sem backlink vindo de outra nota.
- Renomear equivale a remover + inserir. Links para o nome antigo passam a não resolvidos; o
  mdforge não reescreve outras notas.
- Só há coleções ordenadas (`BTreeMap`/`BTreeSet`/`Vec`) nos dados exportados.

**Busca de notas** (fuzzy): subsequência sobre caminho e título, sem distinguir maiúsculas nem
acentos; pontua início de palavra e sequências contíguas e pune lacunas. **Busca de conteúdo**:
todos os termos precisam ocorrer; pontos = 100 por termo no título + 20 por termo em cabeçalho +
ocorrências (máx. 50). Empates se resolvem pelo caminho.

## 5. Vault e arquivos

- Varredura recursiva em ordem. Ignora ocultos (`.git`, `.obsidian`), e não segue links simbólicos.
- Recusa limpa, sem abrir: arquivo acima do limite (16 MiB; `--max-bytes`), com byte nulo, que
  não é UTF-8 ou que não é arquivo regular. Na varredura, o item vira uma entrada em `skipped`
  e os demais seguem.
- **Cache incremental**: em memória, por `(tamanho, FNV-1a de 128 bits)`. Conteúdo igual não é
  reanalisado. Não é gravado em disco: conferir o hash já exige ler o arquivo, e analisar custa
  pouco além disso.
- **Conflito externo**: a base é o par tamanho + hash lido ao abrir. O `mtime` não é usado porque
  muda sem o conteúdo mudar e pode não mudar quando ele muda.
- **Gravação**: temporário na mesma pasta, `fsync`, permissões do original, conferência de
  conflito, `rename`, `fsync` da pasta. Qualquer falha antes do `rename` remove o temporário e
  deixa o original intacto. Link simbólico aberto diretamente é seguido: o alvo é gravado, o link
  permanece. Arquivo somente leitura é recusado.
- Entre a conferência e o `rename` resta uma janela de microssegundos, que os sistemas de
  arquivos comuns não permitem fechar.

**Concorrência.** Três threads em `vault::Workspace`: varredura, documento aberto e busca de
conteúdo. O grafo fica atrás de `RwLock`, travado para escrita apenas enquanto uma nota já
analisada é inserida; leitura de disco e parsing ocorrem fora do lock. Um contador de sequência
impede que a varredura sobrescreva com texto antigo uma nota alterada durante a leitura. Cada
tarefa consulta um `CancelToken` entre arquivos e a cada 1024 linhas; nova busca cancela a
anterior e sair cancela tudo. Cada busca tem um identificador, e a interface descarta resultados
que não sejam da consulta atual.

## 6. Contrato da TUI

Backend: `crossterm`. Modo raw, tamanho e eventos variam entre Unix e Windows, e fazer isso à mão
exigiria FFI `unsafe`. O desenho em si é próprio: um `Frame` de células comparado ao anterior, que
emite só o que mudou.

| Modo | Teclas |
|---|---|
| Normal | `h j k l`/setas, `w b`, `0 $`/Home End, `gg G`, `Ctrl-d Ctrl-u`/PgDn PgUp; `i a I A o O`; `x`, `dd`; `u`, `Ctrl-r`; `Enter` segue o link; `Ctrl-o` volta; `B` backlinks; `Ctrl-p` notas; `/` conteúdo; `:` comando; `F5` reindexa |
| Insert | texto, Enter, Tab (4 espaços), Backspace, Delete, setas, `Ctrl-setas` por palavra, `Esc` |
| Command | `:w [nota]`, `:w!`, `:q`, `:q!`, `:wq`, `:e nota`, `:e!`, `:N` (linha), `:rescan`, `:help` |
| Search | digitar filtra; `↑ ↓`/`Ctrl-p Ctrl-n` escolhem; Enter abre; Esc fecha |
| Backlinks | `j k`/setas; Enter pula para a origem; `Ctrl-o` volta; `B` fecha; Esc devolve o foco |

- `Ctrl-s` salva em qualquer modo. **Nada é salvo automaticamente.**
- Sair ou trocar de nota com alterações pendentes é recusado; `:q!` e `:e!` descartam.
- Em conflito externo, `:w` não grava e oferece `:w!` (sobrescreve), `:e!` (recarrega; `u`
  desfaz a recarga) e `:w outro-nome` (cópia).
- Barra de status: modo, nota, `[+]` se modificada, linha:coluna, fim de linha, nº de backlinks e
  progresso da indexação. Abaixo, a linha de mensagem ou comando.
- Backlinks da nota aberta acompanham a digitação (150 ms após a última tecla), antes de salvar.
- Redimensionar (`SIGWINCH`, entregue pelo crossterm como evento) recalcula tudo e redesenha.
- Painel à direita com 80 colunas ou mais; abaixo do texto se houver ao menos 12 linhas; senão
  ocupa a área toda quando em foco. Numeração some com menos de 40 colunas. Com 2 linhas somem
  os detalhes de status; com 1, resta a linha do texto (ou do comando). 0x0 não desenha nada.
- Caracteres de controle e de direção (bidi) do arquivo nunca chegam crus ao terminal.

## 7. Erros e logs

- Enums próprios, só com a stdlib: `TextError` e `VaultError` implementam `Display` e `Error`.
  `VaultError::code()` dá o identificador estável usado no JSON.
- O binário não usa `unwrap()` em I/O nem em parsing. Códigos de saída: 0 sucesso, 1 falha, 2 uso
  incorreto. Erros da CLI vão para `stderr`; `stdout` tem apenas o resultado.
- A TUI registra em `$XDG_STATE_HOME/mdforge/mdforge.log` (ou `~/.local/state/...`, ou
  `%LOCALAPPDATA%`; `--log` muda). Conteúdo de notas não é registrado.
- Se a TUI cair por pânico ou erro do terminal com texto não salvo, ele é gravado na pasta do log
  e o caminho é informado depois que o terminal é restaurado. Isso não cobre morte por sinal
  (`SIGKILL`, `SIGHUP` ao fechar a janela): não há arquivo de swap.

## 8. JSON (`version: 1`)

Caminhos relativos ao vault, ordem fixa de chaves, listas ordenadas, sem timestamps nem
caminhos absolutos. Linhas e colunas em base 1, coluna em caracteres.

- `index`: `version`, `notes[] {path, title, tags[], headings[] {level, text, line}, links[]
  {target, section, alias, line, column, resolved, ambiguous}, backlinks}`, `orphans[]`,
  `unresolved[] {source, target, line, column}`, `skipped[] {path, reason}`.
- `backlinks`: `version`, `note`, `ambiguous`, `backlinks[] {source, title, line, column, section,
  alias, context}`.

## 9. Limitações conhecidas

- Uma nota aberta por vez; trocar de nota descarta o histórico de undo dela.
- Sem busca dentro da nota aberta (só `/`, no vault todo), seleção de texto ou área de cópia própria.
- Renomear um arquivo não reescreve os links das outras notas.
- Mudanças externas são notadas ao salvar, com `F5` ou ao reabrir; não há monitor de arquivos.
- Realce apenas de títulos, links, tags e cercas; frontmatter YAML, código por recuo e links
  Markdown comuns `[a](b.md)` não são interpretados.
- Linha única muito longa é redesenhada a partir do início: com 8 MB em uma linha, cada tecla leva
  de 50 a 400 ms.
- Gravar por `rename` desfaz hard links e pode mudar o dono, se quem edita não for o dono.
- O limite de tamanho vale ao abrir: uma nota que cresça além dele no editor é salva, mas exigirá
  `--max-bytes` para reabrir.
