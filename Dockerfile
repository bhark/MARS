# syntax=docker/dockerfile:1.7

# slim runtime image. the binary is built ahead of time on the CI runner
# (see .github/workflows/release.yml :: build-binaries) and dropped into
# the build context. no rust toolchain, no cargo-chef, no compile here.
#
# BIN selects which workspace binary this image ships. defaults to the
# `mars` service binary; override with `--build-arg BIN=mars-operator`
# to produce the operator image.

ARG BIN=mars
ARG CUE_VERSION=v0.16.1

# pull libsqlite3 / libz from a debian:bookworm-slim stage so the final
# distroless layer stays minimal. proj-sys links sqlite dynamically;
# distroless/cc doesn't ship it. vendored libgit2 in the operator image
# still links libz dynamically.
FROM debian:bookworm-slim AS libs
RUN apt-get update \
 && apt-get install -y --no-install-recommends libsqlite3-0 \
 && rm -rf /var/lib/apt/lists/*

# fetch the official cue cli release tarball. needed by both binaries:
# the operator shells out to evaluate CUE modules into Config; `mars validate`
# accepts .cue inputs via the same path.
FROM debian:bookworm-slim AS cue
ARG CUE_VERSION
ARG CUE_SHA256=5d644c1305a2b86504c8dcd2ec829cf5b4999efc2cf51ee375624e0455f774ae
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && curl -fsSL -o /tmp/cue.tgz \
      "https://github.com/cue-lang/cue/releases/download/${CUE_VERSION}/cue_${CUE_VERSION}_linux_amd64.tar.gz" \
 && echo "${CUE_SHA256}  /tmp/cue.tgz" | sha256sum -c - \
 && tar -xzf /tmp/cue.tgz -C /tmp cue \
 && install -m 0755 /tmp/cue /usr/local/bin/cue \
 && rm /tmp/cue.tgz /tmp/cue

FROM gcr.io/distroless/cc-debian12:nonroot

COPY --from=libs /usr/lib/*-linux-gnu/libsqlite3.so.0 /usr/lib/
COPY --from=libs /lib/*-linux-gnu/libz.so.1           /lib/
COPY --from=cue  /usr/local/bin/cue                   /usr/local/bin/cue

ARG BIN
COPY ${BIN} /usr/local/bin/app

USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/app"]

# no image-level HEALTHCHECK: only runtime binds 8080, and orchestrators
# (compose, k8s) configure their own probes against /readyz or /healthz.
# the `mars healthcheck` subcommand stays available for those consumers.
