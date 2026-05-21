#!/usr/bin/env bash
set -euo pipefail

# MARS Stage 1 perf-attribution driver.
#
# brings up the OSM parity stack (testcontainer postgres + auto-fetched
# fixture), compiles a snapshot, drives the runtime in-process, and dumps
# per-stage histograms to .local/bench/stage1/.
#
# requires: docker.
#
# usage:
#   scripts/bench-getmap.sh [--samples N] [--warmup N] [--out DIR] [--no-fetch]
#
# env knobs (forwarded to the parity fixture-fetch path):
#   MARS_PARITY_FIXTURE_URL=URL   override the manifest's source url
#   MARS_PARITY_FIXTURE_PATH=P    skip fetch + use existing dump at P

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

NO_FETCH=0
ARGS=()

usage() {
  cat <<EOF
usage: scripts/bench-getmap.sh [--samples N] [--warmup N] [--out DIR] [--no-fetch]

env knobs:
  MARS_PARITY_FIXTURE_URL=URL   override the manifest's source url
  MARS_PARITY_FIXTURE_PATH=P    skip fetch + use existing dump at P
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-fetch) NO_FETCH=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) ARGS+=("$1"); shift ;;
  esac
done

# stage the user-pointed dump into the path the bench expects, mirroring
# scripts/run-parity.sh so MARS_PARITY_FIXTURE_PATH works the same way.
if [[ -n "${MARS_PARITY_FIXTURE_PATH:-}" ]]; then
  dest="${ROOT}/target/parity-fixtures/osm-parity.sql.gz"
  mkdir -p "$(dirname "${dest}")"
  if [[ ! -e "${dest}" ]]; then
    ln -s "${MARS_PARITY_FIXTURE_PATH}" "${dest}"
  fi
  NO_FETCH=1
fi

if [[ "${NO_FETCH}" != "1" ]]; then
  "${ROOT}/tests/parity/scripts/fetch-fixture.sh"
fi

cargo run --release --manifest-path "${ROOT}/tests/bench/Cargo.toml" --bin mars-bench -- "${ARGS[@]}"
