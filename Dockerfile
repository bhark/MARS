# syntax=docker/dockerfile:1.7

# slim runtime image. the binary is built ahead of time on the CI runner
# (see .github/workflows/release.yml :: build-binaries) and dropped into
# the build context. no rust toolchain, no cargo-chef, no compile here.
#
# BIN selects which workspace binary this image ships. defaults to the
# `mars` service binary; override with `--build-arg BIN=mars-operator`
# to produce the operator image.

ARG BIN=mars

# pull libsqlite3 / libz from a debian:bookworm-slim stage so the final
# distroless layer stays minimal. proj-sys links sqlite dynamically;
# distroless/cc doesn't ship it. vendored libgit2 in the operator image
# still links libz dynamically.
FROM debian:bookworm-slim AS libs
RUN apt-get update \
 && apt-get install -y --no-install-recommends libsqlite3-0 \
 && rm -rf /var/lib/apt/lists/*

FROM gcr.io/distroless/cc-debian12:nonroot

COPY --from=libs /usr/lib/*-linux-gnu/libsqlite3.so.0 /usr/lib/
COPY --from=libs /lib/*-linux-gnu/libz.so.1           /lib/

ARG BIN
COPY ${BIN} /usr/local/bin/app

USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/app"]

# no image-level HEALTHCHECK: only runtime binds 8080, and orchestrators
# (compose, k8s) configure their own probes against /readyz or /healthz.
# the `mars healthcheck` subcommand stays available for those consumers.
