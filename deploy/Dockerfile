# syntax=docker/dockerfile:1.7

FROM rust:1.100-bookworm AS protocol-builder
WORKDIR /workspace
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY web/src/generated ./web/src/generated
RUN cargo run --locked -p clarity-xtask -- export-protocol

FROM node:24-bookworm-slim AS web-builder
ENV PNPM_HOME=/pnpm
ENV PATH=$PNPM_HOME:$PATH
WORKDIR /workspace/web
RUN corepack enable && corepack prepare pnpm@11.9.0 --activate
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN --mount=type=cache,id=pnpm,target=/pnpm/store pnpm install --frozen-lockfile
COPY web ./
COPY crates/clarity-desktop/assets/fonts /workspace/crates/clarity-desktop/assets/fonts
COPY crates/clarity-desktop/assets/icons /workspace/crates/clarity-desktop/assets/icons
COPY crates/clarity-desktop/assets/coast.svg /workspace/crates/clarity-desktop/assets/coast.svg
COPY --from=protocol-builder /workspace/web/src/generated ./src/generated
ARG VITE_PLAYBACK_METRICS=false
RUN pnpm lint && pnpm typecheck && pnpm test && pnpm build

FROM rust:1.100-alpine AS rust-builder
RUN apk add --no-cache build-base
RUN cargo install cargo-auditable --locked --version 0.7.8
WORKDIR /workspace
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY --from=web-builder /workspace/web/dist ./web/dist
RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=cargo-target,target=/workspace/target \
    target="$(rustc -vV | sed -n 's/^host: //p')" && \
    RUSTFLAGS="-C target-feature=+crt-static" cargo auditable build --locked --release --target "$target" -p clarity-server && \
    cp "/workspace/target/$target/release/clarity-server" /tmp/clarity-server && \
    readelf -l -S /tmp/clarity-server > /tmp/elf-info && \
    grep -Fq '.dep-v0' /tmp/elf-info && \
    ! grep -q INTERP /tmp/elf-info

RUN mkdir -m 0700 /data
FROM scratch AS runtime
COPY --from=rust-builder --chown=10001:10001 /data /data
# The server needs these to ask for GIFs over HTTPS.
COPY --from=rust-builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=rust-builder /tmp/clarity-server /usr/local/bin/clarity-server
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/clarity-server"]
