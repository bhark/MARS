#!/usr/bin/env bash
set -euo pipefail

# on-demand renderer-only perf check.
#
# runs mars-bench in renderer-only mode against the OSM parity fixture and
# emits target/perf-bench/summary.json. with --baseline <path> also diffs
# against a previously-captured summary via `mars-bench compare` and fails
# on render_total p95 regression beyond --threshold (default 10%).
#
# meant for local "did my change make rendering slower" checks. not a CI
# gate: shared-runner noise (10-30% on ubuntu-latest) drowns the signal at
# the only threshold tight enough to be useful.
#
# typical use:
#
#   # capture a baseline from a clean main:
#   scripts/run-perf-check.sh --out-dir target/perf-main
#
#   # check a branch:
#   scripts/run-perf-check.sh \
#       --baseline target/perf-main/summary.json \
#       --threshold 0.10
#
# env / flags:
#   --samples N           timed iterations per case (default 50)
#   --concurrency N       in-flight requests during sampling (default 16)
#   --out-dir DIR         output dir (default target/perf-bench)
#   --baseline PATH       summary.json to diff against; omit to skip diff
#   --threshold FRACTION  max allowed regression (default 0.10 = 10%)
#   --bench-mode MODE     full | renderer-only (default renderer-only)
#
# the OSM dump is auto-fetched on first run; see tests/parity/README.md.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

SAMPLES=50
CONCURRENCY=16
OUT_DIR="${ROOT}/target/perf-bench"
BASELINE=""
THRESHOLD=0.10
BENCH_MODE=renderer-only

while [[ $# -gt 0 ]]; do
  case "$1" in
    --samples)     SAMPLES="$2"; shift 2 ;;
    --concurrency) CONCURRENCY="$2"; shift 2 ;;
    --out-dir)     OUT_DIR="$2"; shift 2 ;;
    --baseline)    BASELINE="$2"; shift 2 ;;
    --threshold)   THRESHOLD="$2"; shift 2 ;;
    --bench-mode)  BENCH_MODE="$2"; shift 2 ;;
    -h|--help)
      sed -n '3,33p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) echo "run-perf-check: unknown arg: $1" >&2; exit 2 ;;
  esac
done

mkdir -p "${OUT_DIR}"

# auto-fetch the OSM dump used by both parity and bench. cheap no-op when
# the manifest sha already matches the on-disk file.
"${ROOT}/tests/parity/scripts/fetch-fixture.sh"

# tests/bench is excluded from the workspace; build via its own manifest.
( cd "${ROOT}/tests/bench" && cargo build --release )

SUMMARY="${OUT_DIR}/summary.json"
MARS_BENCH="${ROOT}/tests/bench/target/release/mars-bench"
"${MARS_BENCH}" bench \
  --bench-mode "${BENCH_MODE}" \
  --samples "${SAMPLES}" \
  --concurrency "${CONCURRENCY}" \
  --out-dir "${OUT_DIR}" \
  --summary-json "${SUMMARY}"

echo
echo "run-perf-check: wrote ${SUMMARY}"

if [[ -n "${BASELINE}" ]]; then
  echo "run-perf-check: comparing against ${BASELINE} (threshold ${THRESHOLD})"
  "${MARS_BENCH}" compare \
    --baseline "${BASELINE}" \
    --current "${SUMMARY}" \
    --threshold "${THRESHOLD}"
fi
