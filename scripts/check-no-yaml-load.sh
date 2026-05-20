#!/usr/bin/env bash
# check-no-yaml-load.sh - assert no production caller of `mars_config::load(`
# remains outside the deprecation shim and test fixtures. The legacy YAML
# loader is kept alive only for:
#   - its own definition in `crates/support/mars-config/src/**`
#   - the dispatcher's `.yaml` branch in `bin/mars-bin-shared/src/load.rs`
#   - test code (`**/tests/**`, including bin-level integration tests under
#     `bin/*/tests/`) which retains YAML fixtures until Phase E removes them.
# Any other reference is a production caller and fails CI.

set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${repo_root}"

# allowlist: definition site, routing helper, and any tests/ path.
# everything else is a production caller.
mapfile -t hits < <(
  grep -rn --include='*.rs' 'mars_config::load(' . \
    | grep -v '^\./\.claude/' \
    | grep -v '^\./target/' \
    | grep -v '^\./crates/support/mars-config/src/' \
    | grep -v '^\./bin/mars-bin-shared/src/load\.rs:' \
    | grep -v '/tests/' \
  || true
)

if [[ ${#hits[@]} -gt 0 ]]; then
  echo "::error::found production caller(s) of mars_config::load("
  echo "after Phase C the only allowed callers are:"
  echo "  - crates/support/mars-config/src/** (definition)"
  echo "  - bin/mars-bin-shared/src/load.rs (yaml branch in router)"
  echo "  - **/tests/** (integration/parity tests; YAML fixtures live until Phase E)"
  echo
  echo "offending lines:"
  printf '  %s\n' "${hits[@]}"
  exit 1
fi

echo "ok: no production mars_config::load( callers outside the allowlist"
