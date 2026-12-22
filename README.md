# mdforge

Editor e organizador de notas Markdown no terminal, com backlinks que acompanham a digitação.
Requer Rust 1.85 ou mais novo.

```sh
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

target/release/mdforge ~/notas                        # abre o vault; :help mostra as teclas
target/release/mdforge index ~/notas --json
target/release/mdforge backlinks ~/notas agua --json
target/release/mdforge search ~/notas "regar tomates"   # requer o gosearch (gosearch-fts) no PATH ou em MDFORGE_GOSEARCH
```

Os JSON esperados dos testes ficam em `tests/golden/`. Depois de uma mudança intencional no
formato, regrave com `MDFORGE_UPDATE=1 cargo test --test cli` e revise o diff.

Arquitetura, gramática, regras de resolução, formato JSON e limitações: [docs/SPEC.md](docs/SPEC.md).
