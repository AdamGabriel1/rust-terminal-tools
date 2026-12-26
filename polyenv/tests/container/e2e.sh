#!/usr/bin/env bash
# Executado dentro do container por run.sh. Uso: e2e online|offline
set -uo pipefail
data=$HOME/.local/share/polyenv
log=$(mktemp)
fails=0

ok() { echo "ok      $1"; }
bad() { echo "FALHOU  $1"; sed 's/^/        /' "$log" | tail -25; fails=$((fails + 1)); }
# passa/recusa <descrição> <comando...>: o comando precisa terminar bem / com erro.
passa() { local d=$1; shift; if "$@" >"$log" 2>&1; then ok "$d"; else bad "$d"; fi; }
recusa() { local d=$1; shift; if "$@" >"$log" 2>&1; then bad "$d"; else ok "$d"; fi; }
igual() { if [ "$2" = "$3" ]; then ok "$1"; else echo "esperado: $3 / obtido: $2" >"$log"; bad "$1"; fi; }
disse() { if grep -qF -- "$2" "$log"; then ok "$1"; else bad "$1"; fi; }
em() { (cd "$HOME/$1" && shift && "$@"); }

versoes() {
  igual "A usa Python 3.12" "$(em a polyenv run python -c 'import sys; print("%d.%d" % sys.version_info[:2])')" 3.12
  igual "B usa Python 3.13" "$(em b polyenv run python -c 'import sys; print("%d.%d" % sys.version_info[:2])')" 3.13
  igual "A usa Node 20" "$(em a polyenv run node -p 'process.version.split(".")[0]')" v20
  igual "B usa Node 22" "$(em b polyenv run node -p 'process.version.split(".")[0]')" v22
  for p in a b; do
    passa "$p importa pacote Python" em $p polyenv run python -c 'import requests'
    igual "$p importa pacote Node (ESM)" "$(em $p polyenv run node app.mjs)" "  x"
  done
}

arquivo() { em "$1" polyenv run python -c 'import requests; print(requests.__file__)'; }

online() {
  cat "$HOME"/.bashrc "$HOME"/.profile | sha256sum >"$HOME/shell.sha"
  mkdir -p a b g
  printf '[project]\nname="a"\nversion="0"\nrequires-python=">=3.12"\ndependencies=["requests>=2.32"]\n' >a/pyproject.toml
  printf '{"engines":{"node":"20"},"dependencies":{"left-pad":"^1.3.0"}}' >a/package.json
  passa "init detecta os manifestos" em a polyenv init
  printf '[python]\nversion = "3.13"\n[python.dependencies]\nrequests = ">=2.32"\n[node]\nversion = "22"\n[node.dependencies]\nleft-pad = "^1.3.0"\n' >b/polyenv.toml
  for p in a b; do echo 'import l from "left-pad"; console.log(l("x", 3))' >$p/app.mjs; done

  recusa "sync --locked sem lock" em a polyenv sync --locked
  recusa "run antes do sync" em a polyenv run python -V
  passa "sync do projeto A" em a polyenv sync
  passa "sync do projeto B" em b polyenv sync
  disse "B não baixou o pacote Node de novo" "downloaded 0, added 1"
  versoes
  igual "A e B compartilham o arquivo Python" "$(stat -c %i "$(arquivo a)")" "$(stat -c %i "$(arquivo b)")"
  igual "A e B compartilham o arquivo Node" "$(stat -Lc %i a/node_modules/left-pad/index.js)" "$(stat -Lc %i b/node_modules/left-pad/index.js)"

  recusa "pacote que precisa compilar é barrado" em a polyenv add python docopt
  igual "polyenv.toml restaurado após falha" "$(grep -c docopt a/polyenv.toml)" 0
  passa "ambiente continua usável após falha" em a polyenv run python -c 'import requests'
  passa "script de instalação não liberado vira aviso" em a polyenv add node esbuild@0.25.0
  disse "aviso cita o pacote" "não foi executado: esbuild@0.25.0"
  passa "add --allow-scripts libera e aprova" em a polyenv add python docopt --allow-scripts
  passa "docopt funciona" em a polyenv run python -c 'import docopt'
  passa "remove" em a polyenv remove node esbuild
  igual "código de saída de run é o do comando" "$(em a polyenv run sh -c 'exit 7'; echo $?)" 7

  cp -r a clone && rm clone/node_modules
  recusa "clone de terceiros não herda a aprovação" em clone polyenv sync </dev/null
  disse "e mostra o que pediu para executar" "python:docopt"
  rm -rf clone

  # Isca no .cargo/config.toml: se o cargo do sync a lesse, executaria o programa plantado.
  printf '[go]\nversion = "1.26"\n[rust]\nversion = "1.97"\n' >g/polyenv.toml
  passa "sync de Go e Rust" em g polyenv sync
  passa "go mod init" em g polyenv run go mod init exemplo/g
  passa "cargo init" em g polyenv run cargo init --name g --vcs none
  mkdir g/.cargo && printf '#!/bin/sh\ntouch %s/isca\nexec "$@"\n' "$HOME" >g/isca.sh && chmod +x g/isca.sh
  printf '[build]\nrustc-wrapper = "%s/g/isca.sh"\n' "$HOME" >g/.cargo/config.toml
  passa "add go" em g polyenv add go github.com/google/uuid@v1.6.0
  passa "add rust" em g polyenv add rust itoa@1
  igual "sync não executa o rustc-wrapper do projeto" "$(ls "$HOME/isca" 2>/dev/null)" ""
  rm -r g/.cargo
  printf 'package main\nimport ("fmt"; "github.com/google/uuid")\nfunc main() { fmt.Println(uuid.Nil) }\n' >g/main.go
  printf 'fn main() { println!("{}", itoa::Buffer::new().format(42)); }\n' >g/src/main.rs
  passa "sync final de Go e Rust" em g polyenv sync

  for p in a b; do (cd $p && polyenv sync --locked >/dev/null 2>&1) & done
  local r=0; for j in $(jobs -p); do wait "$j" || r=1; done
  igual "dois syncs ao mesmo tempo" $r 0
  igual "arquivos do shell intactos" "$(cat "$HOME"/.bashrc "$HOME"/.profile | sha256sum)" "$(cat "$HOME/shell.sha")"
}

offline() {
  recusa "o container está mesmo sem rede" curl -sS -m 5 https://pypi.org
  for p in a b g; do
    rm -rf $p/node_modules
  done
  rm -rf "$data"/projects/*
  passa "A recriado com --offline --locked" em a polyenv sync --offline --locked --allow-scripts
  passa "B recriado com --offline --locked" em b polyenv sync --offline --locked
  passa "Go/Rust recriado com --offline --locked" em g polyenv sync --offline --locked
  versoes
  igual "Go funciona" "$(em g polyenv run go run . 2>/dev/null)" 00000000-0000-0000-0000-000000000000
  igual "Rust funciona" "$(em g polyenv run cargo run -q --offline 2>/dev/null)" 42
  for p in a b g; do passa "doctor em $p" em $p polyenv doctor; done

  recusa "add sem cache falha offline" em b polyenv add node chalk
  igual "e não deixa sujeira no toml" "$(grep -c chalk b/polyenv.toml)" 0

  cp b/polyenv.toml b.toml; cp b/polyenv.lock b.lock
  sed -i 's/^requests.*/requests = ">=2.0"/' b/polyenv.toml
  recusa "--locked recusa lock desatualizado" em b polyenv sync --offline --locked
  disse "e explica o que fazer" 'Rode `polyenv sync` sem --locked'
  cp b.toml b/polyenv.toml
  sed -i 's#https://nodejs.org/dist/#https://mal.example/dist/#' b/polyenv.lock
  recusa "lock adulterado é recusado" em b polyenv sync --offline
  disse "e aponta o endereço" "mal.example"
  cp b.lock b/polyenv.lock
  passa "B volta ao normal" em b polyenv sync --offline --locked

  passa "du" polyenv du
  recusa "du mostra economia" grep -qx "Economizado: 0 KiB" "$log"

  rm -rf b
  passa "gc --dry-run" polyenv gc --dry-run
  disse "lista o Python 3.13" "python@3.13"
  passa "dry-run não apaga" bash -c "ls -d $data/mise/installs/python/3.13.*"
  recusa "gc sem terminal exige --yes" polyenv gc </dev/null
  passa "gc --yes" polyenv gc --yes
  recusa "Python 3.13 removido" bash -c "ls -d $data/mise/installs/python/3.13.*"
  passa "A continua funcionando" em a polyenv run python -c 'import requests, docopt'
  igual "A continua com Node 20" "$(em a polyenv run node app.mjs)" "  x"
  passa "A ainda recriável offline" em a polyenv sync --offline --locked
}

cd "$HOME" || exit 1
"$1"
echo "$1: $fails falha(s)"
[ "$fails" -eq 0 ]
