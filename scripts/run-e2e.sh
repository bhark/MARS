#!/usr/bin/env bash
set -euo pipefail

# MARS kind-based e2e harness. lifecycle is owned here; the rust test driver
# (tests/e2e/) only drives in-cluster state once everything is wired up.
#
# - builds both `mars` and `mars-operator` images locally
# - creates a kind cluster (`mars-e2e`) and loads the images into it
# - helm-installs the operator chart into `mars-operator-system`
# - runs `cargo test --release` against tests/e2e
# - on failure: dumps logs + descriptions of all pods in test namespaces +
#   the operator namespace into target/e2e-output/<run-id>/
# - on exit: deletes the cluster unless MARS_E2E_KEEP=1
#
# usage: scripts/run-e2e.sh [--skip-image-build] [--no-fetch] [--test FILTER]

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CLUSTER="${MARS_E2E_CLUSTER:-mars-e2e}"
OPERATOR_NS="${MARS_E2E_OPERATOR_NS:-mars-operator-system}"
RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)-$$"
OUT_DIR="${ROOT}/target/e2e-output/${RUN_ID}"

SKIP_BUILD=0
NO_FETCH=0
TEST_FILTER=""

usage() {
  cat <<EOF
usage: scripts/run-e2e.sh [--skip-image-build] [--no-fetch] [--test FILTER]

env knobs:
  MARS_E2E_KEEP=1            leave the kind cluster + test namespaces alive
  MARS_E2E_FIXTURE_URL=URL   fetch the public test dataset from URL
  MARS_E2E_FIXTURE_PATH=P    bypass fetch + use existing dump at P
  MARS_E2E_CLUSTER=name      kind cluster name (default: mars-e2e)
  MARS_E2E_BUILD_LOCAL=1     build binaries on the host instead of inside a
                             matched-glibc container. only safe when host
                             glibc <= runtime image glibc (e.g. CI).
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-image-build) SKIP_BUILD=1; shift ;;
    --no-fetch) NO_FETCH=1; shift ;;
    --test) TEST_FILTER="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown arg: $1" >&2; usage >&2; exit 2 ;;
  esac
done

log() { printf '[%s] %s\n' "$(date -u +%H:%M:%S)" "$*"; }
need() { command -v "$1" >/dev/null 2>&1 || { echo "missing required command: $1" >&2; exit 2; }; }

need docker
need kind
need helm
need kubectl
need cargo

mkdir -p "${OUT_DIR}"

# tee everything into run.log so the artifact has something useful even when
# we bail before a kind cluster exists (missing fixture, missing tool, etc).
exec > >(tee -a "${OUT_DIR}/run.log") 2>&1

dump_diagnostics() {
  log "diagnostics -> ${OUT_DIR}"
  kubectl get ns -o name 2>/dev/null | while read -r ns_ref; do
    ns="${ns_ref#namespace/}"
    case "${ns}" in
      mars-e2e-*|${OPERATOR_NS})
        mkdir -p "${OUT_DIR}/${ns}"
        kubectl -n "${ns}" get all -o wide > "${OUT_DIR}/${ns}/get-all.txt" 2>&1 || true
        kubectl -n "${ns}" describe pods > "${OUT_DIR}/${ns}/describe-pods.txt" 2>&1 || true
        kubectl -n "${ns}" get events --sort-by=.lastTimestamp > "${OUT_DIR}/${ns}/events.txt" 2>&1 || true
        kubectl -n "${ns}" get pods -o name 2>/dev/null | while read -r pod_ref; do
          pod="${pod_ref#pod/}"
          kubectl -n "${ns}" logs --all-containers "${pod}" > "${OUT_DIR}/${ns}/${pod}.log" 2>&1 || true
        done
        ;;
    esac
  done
}

cleanup() {
  local status=$?
  if [[ ${status} -ne 0 ]]; then
    dump_diagnostics || true
  fi
  if [[ "${MARS_E2E_KEEP:-0}" != "1" ]]; then
    log "tearing down kind cluster ${CLUSTER}"
    kind delete cluster --name "${CLUSTER}" >/dev/null 2>&1 || true
  else
    log "MARS_E2E_KEEP=1 set; leaving kind cluster ${CLUSTER} up"
  fi
  printf 'exit_status=%d\nrun_id=%s\n' "${status}" "${RUN_ID}" > "${OUT_DIR}/status.txt"
  exit "${status}"
}
trap cleanup EXIT

if [[ "${NO_FETCH}" != "1" ]]; then
  log "ensuring fixture dump is present"
  "${ROOT}/tests/e2e/scripts/fetch-fixture.sh"
fi

# operator vX.Y.Z runs mars vX.Y.Z (chart appVersion == operator
# CARGO_PKG_VERSION). pin the e2e image tag to the workspace version so
# kind-loaded images resolve under the same name the chart picks.
WORKSPACE_VERSION="$(awk -F'"' '/^version[[:space:]]*=/ { print $2; exit }' "${ROOT}/Cargo.toml")"
[[ -n "${WORKSPACE_VERSION}" ]] || { echo "could not read workspace version from Cargo.toml" >&2; exit 2; }
MARS_TAG="${WORKSPACE_VERSION}"
MARS_IMAGE="localhost/mars:${MARS_TAG}"
OPERATOR_IMAGE="localhost/mars-operator:${MARS_TAG}"

if [[ "${SKIP_BUILD}" != "1" ]]; then
  HOST_ARCH="$(docker version -f '{{.Server.Arch}}')"
  # build inside a debian:bookworm-based rust image so the produced binaries
  # link against the same glibc (2.36) as the distroless cc-debian12 runtime
  # stage. building natively on hosts with newer glibc (>= 2.39: arch, fedora
  # rawhide, ubuntu 24.04+) yields binaries that crashloop in the runtime
  # image with GLIBC_2.xx-not-found. opt out with MARS_E2E_BUILD_LOCAL=1 when
  # the host glibc is already <= the runtime's (e.g. CI on ubuntu-22.04).
  if [[ "${MARS_E2E_BUILD_LOCAL:-0}" == "1" ]]; then
    log "building mars + mars-operator release binaries (host-native; MARS_E2E_BUILD_LOCAL=1)"
    PKG_CONFIG_LIBDIR= PKG_CONFIG_PATH= cargo build --release --locked \
      -p mars -p mars-operator
    BIN_DIR="${ROOT}/target/release"
  else
    # pinned to the workspace rust toolchain; bookworm gives glibc 2.36 which
    # matches gcr.io/distroless/cc-debian12. dedicated target dir so the
    # in-container build does not stomp the host's target/ (different sysroot,
    # different fingerprints, would invalidate every artefact on each switch).
    RUST_VERSION="$(awk -F'"' '/^channel[[:space:]]*=/ { print $2; exit }' "${ROOT}/rust-toolchain.toml")"
    [[ -n "${RUST_VERSION}" ]] || { echo "could not read rust version from rust-toolchain.toml" >&2; exit 2; }
    BUILDER_IMAGE="rust:${RUST_VERSION}-slim-bookworm"
    BUILDER_TARGET="${ROOT}/target/e2e-builder"
    CARGO_CACHE="${ROOT}/target/e2e-cargo-cache"
    mkdir -p "${BUILDER_TARGET}" "${CARGO_CACHE}/registry" "${CARGO_CACHE}/git"
    log "building mars + mars-operator release binaries in ${BUILDER_IMAGE}"
    docker run --rm \
      -v "${ROOT}:/work" \
      -v "${BUILDER_TARGET}:/work/target" \
      -v "${CARGO_CACHE}/registry:/usr/local/cargo/registry" \
      -v "${CARGO_CACHE}/git:/usr/local/cargo/git" \
      -w /work \
      -e CARGO_TERM_COLOR=always \
      "${BUILDER_IMAGE}" \
      bash -ec '
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends \
          build-essential clang cmake pkg-config libsqlite3-dev sqlite3 ca-certificates >/dev/null
        # force proj-sys to compile proj from source instead of probing for a
        # system libproj. mirrors CI and keeps the runtime distroless image
        # free of a dynamic libproj dependency it does not ship.
        PKG_CONFIG_LIBDIR= PKG_CONFIG_PATH= cargo build --release --locked \
          -p mars -p mars-operator
      '
    BIN_DIR="${BUILDER_TARGET}/release"
  fi
  # slim Dockerfile expects the binary at linux/${TARGETARCH}/${BIN} so the
  # same image build works under buildx multi-platform (release.yml). repo's
  # bin/ already holds crate sources, so stage into target/e2e-ctx to avoid
  # path collisions. e2e only runs on the host arch (kind nodes inherit it),
  # so we stage a single platform subdir matching `docker version`'s arch.
  CTX="${ROOT}/target/e2e-ctx"
  rm -rf "${CTX}"
  mkdir -p "${CTX}/linux/${HOST_ARCH}"
  cp "${BIN_DIR}/mars" "${BIN_DIR}/mars-operator" "${CTX}/linux/${HOST_ARCH}/"
  cp "${ROOT}/Dockerfile" "${CTX}/Dockerfile"
  log "building mars + mars-operator images at ${MARS_TAG}"
  docker build --build-arg BIN=mars          --build-arg TARGETARCH="${HOST_ARCH}" -t "${MARS_IMAGE}"     "${CTX}"
  docker build --build-arg BIN=mars-operator --build-arg TARGETARCH="${HOST_ARCH}" -t "${OPERATOR_IMAGE}" "${CTX}"
fi

if ! kind get clusters | grep -qx "${CLUSTER}"; then
  log "creating kind cluster ${CLUSTER}"
  # render kind.yaml.tmpl with an absolute hostPath; kind resolves relative
  # extraMounts against the invoker's cwd, so the template lets the script be
  # run from anywhere without misplacing the fixture mount.
  KIND_CFG="$(mktemp -t mars-e2e-kind.XXXXXX.yaml)"
  sed "s|{{REPO_ROOT}}|${ROOT}|g" "${ROOT}/tests/e2e/kind.yaml.tmpl" > "${KIND_CFG}"
  kind create cluster --name "${CLUSTER}" --config "${KIND_CFG}"
  rm -f "${KIND_CFG}"
else
  log "kind cluster ${CLUSTER} already exists; reusing"
fi

log "loading images into kind"
kind load docker-image --name "${CLUSTER}" "${MARS_IMAGE}" "${OPERATOR_IMAGE}"

# pin chart appVersion to the workspace version so the chart-rendered
# operator-image tag matches what kind has loaded.
log "installing mars-operator chart into ${OPERATOR_NS} (appVersion=${MARS_TAG})"
helm upgrade --install mars-operator "${ROOT}/charts/mars-operator" \
  --namespace "${OPERATOR_NS}" --create-namespace \
  --values "${ROOT}/tests/e2e/manifests/operator-values.yaml" \
  --set-string image.tag="${MARS_TAG}" \
  --wait --timeout 5m

log "running rust e2e suite (tests/e2e)"
(
  cd "${ROOT}/tests/e2e"
  export MARS_E2E_OPERATOR_NS="${OPERATOR_NS}"
  if [[ -n "${TEST_FILTER}" ]]; then
    cargo test --release --test e2e_suite -- --nocapture --test-threads=1 "${TEST_FILTER}"
  else
    cargo test --release --test e2e_suite -- --nocapture --test-threads=1
  fi
)

log "ok: e2e passed"
