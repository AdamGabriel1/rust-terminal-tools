# niri-status

Linha de status para o [niri](https://github.com/niri-wm/niri): mostra o workspace em foco, o título da janela ativa e a bateria (com indicação de carregamento).

## Uso

```sh
niri-status                                   # no terminal, atualizando a cada 2 s
niri-status --uma-vez                         # uma linha e sai
niri-status --formato "{workspace} · {janela} · {bateria}"
niri-status --json                            # módulo custom do Waybar
niri-status --intervalo 10
```

### Waybar

```jsonc
// config.jsonc do Waybar
"custom/niri": {
  "exec": "niri-status --json",
  "return-type": "json",
  "interval": 2
}
```

A saída JSON tem `text`, `tooltip` e `class`. A classe é `critico` (abaixo de 15%), `aviso` (abaixo de 30%), `carregando` ou `normal`, para você estilizar no CSS.

## Fontes de dados

- `niri msg --json workspaces` e `niri msg --json focused-window`, para workspace e janela.
- `/sys/class/power_supply`, para a bateria (capacidade e estado de carregamento).

Fora do niri, a linha mostra `niri: sem dados` e o módulo continua funcionando.

## Desenvolvimento

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## Licença

MIT. Veja [LICENSE](LICENSE).
