# polyenv

Linguagens, versões e dependências por projeto, com downloads compartilhados entre projetos.

O polyenv não resolve dependências nem instala pacotes por conta própria. Ele coordena ferramentas que já fazem isso: [mise](https://mise.jdx.dev) para as versões, [uv](https://docs.astral.sh/uv/) para Python e [pnpm](https://pnpm.io) para Node. Go e Rust usam `go` e `cargo`.

Funciona em Linux x86_64.

## Instalação

1. Instale as três ferramentas e deixe-as no `PATH`:

   | Ferramenta | Versão mínima | Como instalar |
   |---|---|---|
   | mise | 2026.12.16 | <https://mise.jdx.dev/installing-mise.html> |
   | uv | 0.11.32 | <https://docs.astral.sh/uv/getting-started/installation/> |
   | pnpm | 12.30.1 | <https://pnpm.io/installation> |

   Não é preciso ativar o mise no shell.

2. Com Rust 1.89 ou mais novo, na pasta deste repositório:

   ```sh
   cargo install --path . --locked
   ```

3. Confira:

   ```sh
   polyenv doctor
   ```

## Uso

```sh
cd meu-projeto
polyenv init                                # cria o polyenv.toml a partir dos manifestos existentes
polyenv sync                                # instala tudo e grava o polyenv.lock
polyenv add python "requests>=2.32"
polyenv add node left-pad@^1.3.0
polyenv run python app.py
polyenv run node app.mjs
```

Versione `polyenv.toml` e `polyenv.lock`. No `.gitignore`, escreva `node_modules` **sem barra no final**: aqui ele é um link, e `node_modules/` só ignora pastas.

### polyenv.toml

```toml
[python]
version = "3.12"            # ou exata: "3.12.11"

[python.dependencies]
requests = ">=2.32"
"uvicorn[standard]" = "*"

[node]
version = "22"
allow_scripts = ["esbuild"] # pacotes que podem rodar script de instalação

[node.dependencies]
esbuild = "^0.25.0"

[go]
version = "1.26"            # dependências ficam no go.mod

[rust]
version = "1.97"            # dependências ficam no Cargo.toml
```

### Comandos

| Comando | O que faz |
|---|---|
| `init` | Cria o `polyenv.toml`, lendo `pyproject.toml`, `package.json`, `go.mod` e `Cargo.toml` |
| `add <linguagem> <pacote>...` | Adiciona e instala. Se falhar, os arquivos voltam ao que eram |
| `remove <linguagem> <pacote>...` | Remove |
| `sync` | Instala o que falta e atualiza o lock |
| `sync --offline` | Usa só o cache |
| `sync --locked` | Falha se o lock estiver ausente ou desatualizado. Use em CI |
| `run <comando>` | Executa no ambiente do projeto e devolve o código de saída do comando |
| `doctor` | Aponta ferramentas ausentes ou antigas, conflitos e problemas no lock |
| `du` | Espaço usado e economizado |
| `gc` | Remove o que nenhum projeto usa. `--dry-run` só mostra; `--yes` não pergunta |

Para atualizar as versões travadas, apague o `polyenv.lock` e rode `polyenv sync`.

## Segurança

Trate um projeto de terceiros como código desconhecido: `polyenv run` executa o que você mandar, com as suas permissões. O que o polyenv garante é que o `sync` não roda código do projeto sem você saber.

- **Scripts de instalação** ficam bloqueados. Isso vale para `postinstall` do npm e para pacotes Python que precisam ser compilados. Para liberar, o pacote precisa estar em `allow_scripts` **e** você precisa aprovar. A aprovação é por nome de pacote e fica fora do repositório.
- **Origem:** o lock só é aceito se tudo vier dos endereços oficiais (nodejs.org, python-build-standalone, dl.google.com, PyPI, npm) e tiver hash. O Rust é verificado pelo rustup.
- **Ambientes** ficam em `~/.local/share/polyenv`, com permissão só para você.

No Rust, `build.rs` e macros rodam quando você compila (`polyenv run cargo build`), não no `sync`.

## Onde ficam os dados

Tudo fica em `~/.local/share/polyenv`; mude com `POLYENV_HOME`. Para desinstalar, apague essa pasta e os links `node_modules` dos projetos. O polyenv não altera arquivos do shell nem as linguagens do sistema.

Mantenha essa pasta em um sistema de arquivos com suporte a hardlinks (ext4, btrfs, xfs). Não edite arquivos dentro de `site-packages` ou `node_modules`: eles são compartilhados com outros projetos.

## Limitações

- Só Linux x86_64. O lock não guarda outras plataformas.
- Só PyPI e npm públicos. Registro privado, URL, git e caminho local não são aceitos nas dependências de Python e Node.
- Sem grupos de dependência (dev, opcionais) nem workspaces. O `init` junta `dependencies` e `devDependencies` do `package.json` e avisa sobre o que não importou.
- O `polyenv.toml` não altera `package.json` nem `pyproject.toml`. Se divergirem, o `doctor` avisa.
- Versões só numéricas: nada de `lts`, `latest` ou pré-lançamentos.
- Um pacote Python em `allow_scripts` é sempre compilado do código-fonte, mesmo que exista versão pronta.
- Python: o `gc` limpa o cache por pacote, não por versão. Go e Rust: o cache de módulos só sai quando nenhum projeto usa a linguagem.
- Pacotes Node: o pnpm não informa o que vai remover, então o `gc --dry-run` não lista esses itens.
- Mover a pasta do projeto exige novo `polyenv sync`.
- O Go grava telemetria local em `~/.config/go`, que é o comportamento padrão dele.
- A saída de mise, uv e pnpm aparece em inglês; o polyenv explica em português ao final.

## Testes

```sh
cargo test                  # unidade, sem rede
tests/container/run.sh      # integração com Docker: uma fase com rede e outra sem
```

A arquitetura e as decisões estão em [docs/ARQUITETURA.md](docs/ARQUITETURA.md).
