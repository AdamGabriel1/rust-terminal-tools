# Imagem dos testes de integração. As bases podem ser trocadas (ex.: uma com a CA da sua empresa).
ARG RUST_IMAGE=rust:1.97-slim-trixie
ARG BASE_IMAGE=debian:13-slim

FROM ${RUST_IMAGE} AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release --locked

FROM ${BASE_IMAGE}
ARG MISE_VERSION=2026.12.16
ARG UV_VERSION=0.14.0
ARG PNPM_VERSION=12.30.1
# gcc: só o Rust precisa, para ligar o binário. curl e ca-certificates: downloads abaixo.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev && rm -rf /var/lib/apt/lists/*
RUN set -eu; cd /tmp; \
    curl -fsSL -o /usr/local/bin/mise "https://github.com/jdx/mise/releases/download/v${MISE_VERSION}/mise-v${MISE_VERSION}-linux-x64"; \
    curl -fsSL "https://github.com/astral-sh/uv/releases/download/${UV_VERSION}/uv-x86_64-unknown-linux-gnu.tar.gz" | tar xz --strip-components=1 -C /usr/local/bin; \
    curl -fsSL "https://registry.npmjs.org/@pnpm/exe.linux-x64/-/exe.linux-x64-${PNPM_VERSION}.tgz" | tar xz; \
    install -m755 package/pnpm /usr/local/bin/pnpm; rm -rf package; chmod +x /usr/local/bin/mise; \
    mise --version; uv --version; pnpm --version
COPY --from=build /src/target/release/polyenv /usr/local/bin/polyenv
COPY tests/container/e2e.sh /usr/local/bin/e2e
RUN chmod +x /usr/local/bin/e2e && useradd -m dev
USER dev
WORKDIR /home/dev
ENTRYPOINT ["e2e"]
