#!/usr/bin/env bash
#
# check-prepush.sh - run the deterministic CI gates that don't require docker
# or a full test suite. invoked by .githooks/pre-push (opt-in via
# scripts/install-git-hooks.sh) and safe to run by hand.
#
# covers, mirroring .github/workflows/ci.yml:
#   - cargo fmt --check
#   - hexagonal architecture
#   - no production mars_config::load callers
#   - CRD drift (operator)
#   - ClusterRole drift (operator)
#   - cue schema lockstep (mars-config <-> mars-schema)
#   - rustdoc broken-intra-doc-links (cold: ~2m, warm: subsecond)
#   - cargo clippy --workspace -D warnings (cold: minutes, warm: ~10s)
#   - cargo clippy on tests/parity (warm: ~2s)
#
# cargo-deny / tests / parity / e2e are deliberately omitted: they are
# either too slow to gate every push (tests) or covered by the dedicated
# `scripts/check-deps.sh` gate (cargo-deny). run those before pushing
# dep / lockfile / cross-crate changes.
#
# generator-style gates (CRD, ClusterRole, cue baseline) regenerate into the
# working tree. to avoid clobbering an in-progress edit, we snapshot the
# touched files first and restore them on exit. the gate fails on any diff
# vs HEAD; fix-up is the user's responsibility (re-run the generator, then
# `git add` and commit).

set -uo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${repo_root}"

# colour helpers
if [[ -t 1 ]]; then
    RED=$'\033[31m'; GREEN=$'\033[32m'; YELLOW=$'\033[33m'; BOLD=$'\033[1m'; RESET=$'\033[0m'
else
    RED=""; GREEN=""; YELLOW=""; BOLD=""; RESET=""
fi

failed=0
declare -a failures=()

# snapshot/restore generated files so a failing regen doesn't trash WIP
declare -a tracked_paths=(
    "charts/mars-operator/templates/crd.yaml"
    "charts/mars-operator/templates/crd-preserve.yaml"
    "charts/mars-operator/templates/clusterrole.yaml"
    "cue/mars-schema/generated/config.cue"
    "cue/mars-schema/generated/render_definition.cue"
    "cue/mars-schema/generated/deployment.cue"
)
snapshot_dir="$(mktemp -d)"
trap 'restore_snapshots; rm -rf "${snapshot_dir}"' EXIT

snapshot_paths() {
    for p in "${tracked_paths[@]}"; do
        if [[ -f "${p}" ]]; then
            mkdir -p "${snapshot_dir}/$(dirname "${p}")"
            cp -p "${p}" "${snapshot_dir}/${p}"
        fi
    done
}

restore_snapshots() {
    for p in "${tracked_paths[@]}"; do
        if [[ -f "${snapshot_dir}/${p}" ]]; then
            cp -p "${snapshot_dir}/${p}" "${p}"
        fi
    done
}

run_gate() {
    local name="$1"; shift
    echo
    echo "${BOLD}>> ${name}${RESET}"
    if "$@"; then
        echo "${GREEN}   ok${RESET}"
    else
        echo "${RED}   FAIL${RESET}"
        failures+=("${name}")
        failed=1
    fi
}

drift_check() {
    # $1 = friendly name printed on drift
    # $2.. = generator command
    local what="$1"; shift
    "$@" >/dev/null
    if ! git diff --exit-code -- "${tracked_paths[@]}" >/dev/null 2>&1; then
        echo "${RED}   drift detected in ${what}:${RESET}"
        git --no-pager diff --stat -- "${tracked_paths[@]}"
        echo "   ${YELLOW}fix: re-run the generator and commit the result${RESET}"
        return 1
    fi
    return 0
}

snapshot_paths

run_gate "cargo fmt --check"                  cargo fmt --all -- --check
run_gate "hexagonal architecture"             ./scripts/check-hexagonal-architecture.sh
run_gate "no mars_config::load callers"       ./scripts/check-no-yaml-load.sh
run_gate "CRD drift"                          drift_check "operator CRDs"        ./scripts/generate-crd.sh
run_gate "ClusterRole drift"                  drift_check "operator ClusterRole" ./scripts/generate-clusterrole.sh
run_gate "cue schema lockstep"                ./scripts/check-cue-schema.sh
run_gate "rustdoc broken-intra-doc-links" \
    env RUSTDOCFLAGS="-D rustdoc::broken-intra-doc-links" \
    cargo doc --no-deps --document-private-items --workspace --locked
run_gate "cargo clippy (workspace)" \
    cargo clippy --workspace --all-targets --features integration --locked -- -D warnings
run_gate "cargo clippy (tests/parity)" \
    cargo clippy --manifest-path tests/parity/Cargo.toml --all-targets --locked -- -D warnings

echo
if (( failed != 0 )); then
    echo "${RED}${BOLD}pre-push: ${#failures[@]} gate(s) failed:${RESET}"
    for f in "${failures[@]}"; do
        echo "  - ${f}"
    done
    echo
    echo "${YELLOW}fix the failures above, commit, and re-push.${RESET}"
    echo "${YELLOW}to bypass in an emergency: git push --no-verify${RESET}"
    exit 1
fi

echo "${GREEN}${BOLD}pre-push: all gates passed${RESET}"
