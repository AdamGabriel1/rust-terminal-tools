#!/usr/bin/env bash
# Roda os testes de integração: primeiro com rede, depois os mesmos dados em um container sem rede.
set -euo pipefail
cd "$(dirname "$0")/../.."
image=polyenv-e2e
volume=polyenv-e2e-$$
# Opções extras para quem está atrás de proxy: DOCKER_BUILD_ARGS e DOCKER_RUN_ARGS.
read -ra build_args <<<"${DOCKER_BUILD_ARGS:-}"
read -ra run_args <<<"${DOCKER_RUN_ARGS:-}"
trap 'docker volume rm -f "$volume" >/dev/null' EXIT

docker build "${build_args[@]}" -t "$image" -f tests/container/Dockerfile .
docker run --rm "${run_args[@]}" -v "$volume:/home/dev" "$image" online
docker run --rm --network none -v "$volume:/home/dev" "$image" offline
echo "Todos os testes de integração passaram."
