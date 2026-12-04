# syntax=docker/dockerfile:1.29.0@sha256:572cebbc2b15e6f84c077742952674889cb63cd5e9b80abdffcbe587b6f19183
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later

FROM rust:1.100.1-slim-bookworm@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc AS build
WORKDIR /work
COPY Cargo.toml Cargo.lock ./
RUN cargo fetch --locked
COPY src ./src
RUN cargo build --release --locked --offline \
    && strip target/release/tokenusage2

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
ARG VERSION
ARG REVISION
LABEL org.opencontainers.image.title="tokenRustage" \
      org.opencontainers.image.description="Local token usage dashboard for Claude Code, Codex CLI and OpenCode" \
      org.opencontainers.image.source="https://github.com/marcelpetrick/tokenRustage" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}"
RUN install -d -m 0755 /home/usage \
    && install -d -o 65532 -g 65532 -m 0700 /home/usage/.local/share/tokenusage2 /home/usage/.local/state/tokenusage2
COPY --from=build /work/target/release/tokenusage2 /usr/local/bin/tokenusage2
COPY LICENSE Cargo.lock /usr/share/doc/tokenrustage/
ENV HOME=/home/usage TERM=xterm-256color
USER 65532:65532
WORKDIR /home/usage
ENTRYPOINT ["/usr/local/bin/tokenusage2"]
