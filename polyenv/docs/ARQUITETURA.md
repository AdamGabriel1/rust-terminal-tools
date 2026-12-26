# Arquitetura do polyenv

Verificado em 23/12/2026 com mise 2026.12.16, uv 0.14.0 e pnpm 12.30.1, lendo a documentação e executando as ferramentas.

## Visão geral

```
polyenv.toml ──► validação ──► mise ──► uv / pnpm / go / cargo ──► ambiente do projeto
                                 │              │
                                 └── polyenv.lock (versões + locks nativos com hashes)
```

| Módulo | Responsabilidade |
|---|---|
| `config.rs` | Lê, valida e edita o `polyenv.toml` |
| `init.rs` | Detecta os manifestos existentes |
| `home.rs` | Pasta de dados, ambiente limpo e execução de processos |
| `mise.rs` | Versões exatas, `mise.lock` e instalação das linguagens |
| `adapter.rs` | Interface comum das linguagens |
| `python.rs`, `node.rs`, `go.rs`, `rust.rs` | Uma implementação por linguagem |
| `lock.rs` | Formato e checagem do `polyenv.lock` |
| `project.rs` | `sync`, aprovação de scripts e `run` |
| `maintenance.rs` | `doctor`, `du` e `gc` |

Pasta de dados (`~/.local/share/polyenv`):

```
mise/installs/<linguagem>/<versão>   linguagens, compartilhadas
rustup/  cargo/  go-mod/  go-build/  Rust e Go, compartilhados
uv-cache/  pnpm-store/               pacotes, ligados aos projetos por hardlink
projects/<id>/                       ambiente de cada projeto; id = hash do caminho
```

## O que as ferramentas permitem

| Necessidade | Resposta |
|---|---|
| Versão exata a partir de "3.12" | `mise latest python@3.12` |
| URL e sha256 das linguagens | `mise lock --platform linux-x64`. Rust não recebe hash: o rustup faz a verificação |
| Isolar do mise do usuário | `MISE_DATA_DIR`, `MISE_CONFIG_DIR`, `MISE_CEILING_PATHS` e `HOME` próprios |
| Bloquear compilação no uv, com exceções | `--no-build` com `--no-binary-package <nome>` |
| Bloquear scripts no pnpm, com exceções | `allowBuilds` no `pnpm-workspace.yaml` |
| Recriar sem rede | `mise install --locked`, `uv sync --locked --offline`, `pnpm install --frozen-lockfile --offline` |
| pnpm independente do Node do projeto | O pnpm 12 é um binário nativo |

## Decisões

**1. Ambientes fora do repositório.** Se ficassem em `.polyenv/`, um repositório poderia trazer essa pasta pronta com `.npmrc`, `.pnpmfile.cjs` ou links simbólicos. Fora dele isso não acontece, e o cache fica no mesmo sistema de arquivos, o que garante hardlinks. Custo: mover o projeto exige novo `sync`, e o Node precisa de um link `node_modules`.

**2. Locks nativos embutidos no `polyenv.lock`.** Um arquivo só para versionar. Traduzir os formatos exigiria reimplementar parte do uv e do pnpm. Custo: o arquivo é maior.

**3. O lock não é confiável.** O interpretador que ele aponta é executado durante o `sync`. Por isso, só entram endereços oficiais com hash, e campos desconhecidos são recusados. Custo: registros privados não funcionam, e uma mudança de formato nas ferramentas pode exigir uma atualização do polyenv.

**4. Aprovação de scripts em dois passos.** `allow_scripts` vem do repositório e só pede; quem aprova é o usuário, e a resposta fica na pasta de dados.

**5. Go e Rust mantêm as dependências no `go.mod` e no `Cargo.toml`.** As duas ferramentas exigem esses arquivos na raiz. Repetir a lista no `polyenv.toml` criaria duas fontes. O `polyenv.lock` guarda o sha256 de `go.mod`, `go.sum` e `Cargo.lock`, para o `--locked` perceber mudanças.

**6. O cargo do `sync` roda fora da pasta do projeto.** Dentro dela, ele leria `.cargo/config.toml`, que pode trocar o compilador por qualquer programa.

**7. `gc` usa os comandos das próprias ferramentas.** A documentação do uv diz que alterar o cache diretamente não é seguro. `sync` e `gc` não rodam ao mesmo tempo (trava em `home.flock`).

## Riscos em aberto

- mise, uv e pnpm mudam rápido. O teste em container fixa as versões; rode-o antes de subir os mínimos do `doctor`.
- A exceção `--no-build` com `--no-binary-package` foi confirmada por teste, não pela documentação do uv.
- O `gc` lê nomes de pasta dentro do cache do uv. Se o formato mudar, ele deixa de listar pacotes Python, sem apagar nada errado.
- Um projeto em disco desmontado parece apagado. O `gc` mostra o caminho antes de confirmar, e o ambiente pode ser refeito com `sync`.
