# syntax=docker/dockerfile:1.7

# local-dev image. compiles the workspace inside docker via cargo-chef so
# the host doesn't need a rust toolchain or proj build deps. paired with
# dev/compose.yml (context = repo root).
#
# the release path uses /Dockerfile, which takes a prebuilt binary from the
# CI runner and only does a `COPY` into distroless. keep these two files
# in sync re: runtime libs (libsqlite3, libz) and the final base image.
#
# BIN selects which workspace binary this image ships. Defaults to the
# `mars` service binary; override with `--build-arg BIN=mars-operator` to
# produce the operator image.

ARG BIN=mars

FROM rust:1.95.0-bookworm AS chef

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    cargo install cargo-chef --locked

WORKDIR /src

FROM chef AS planner

COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY bin ./bin
COPY crates ./crates

RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
ARG BIN

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
      build-essential \
      ca-certificates \
      clang \
      cmake \
      libsqlite3-dev \
      pkg-config \
      sqlite3 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=planner /src/recipe.json recipe.json

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo chef cook --release --recipe-path recipe.json

COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY bin ./bin
COPY crates ./crates

# cargo's output dir is a cache mount and not part of the layer; copy the
# binary out before the RUN exits so the next stage can COPY --from=builder.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --locked -p "${BIN}" \
    && cp "target/release/${BIN}" /usr/local/bin/app

FROM gcr.io/distroless/cc-debian12:nonroot

# proj-sys links sqlite dynamically; distroless/cc doesn't ship it.
# vendored libgit2 in the operator image still links libz dynamically.
# wildcard resolves under both x86_64-linux-gnu and aarch64-linux-gnu on
# multi-arch buildx.
COPY --from=builder /usr/lib/*-linux-gnu/libsqlite3.so.0 \
                    /usr/lib/
COPY --from=builder /lib/*-linux-gnu/libz.so.1 \
                    /lib/
COPY --from=builder /usr/local/bin/app /usr/local/bin/app

USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/app"]
