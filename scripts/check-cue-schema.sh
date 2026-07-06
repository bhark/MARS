#!/usr/bin/env bash
#
# lockstep gate between mars-config rust types and cue/mars-schema/.
#
# checks:
#   1. byte-level baseline diff against cue/mars-schema/generated/*.cue.
#      regenerated from the rust json-schema emitter on every run; any drift
#      fails the gate. fix by running scripts/refresh-cue-schema.sh, mirroring
#      the new shape into the hand-curated cue/mars-schema/*.cue, and
#      committing both.
#   2. cue vet over the whole mars-schema module. exercises the assertion
#      file in cue/mars-schema/generated/assert.cue, which cross-checks the
#      hand-curated and generated definitions: minimal top-level instances
#      plus per-leaf drift probes that fail when the hand-curated schema omits
#      an authorable field or contradicts a discriminant the engine requires.

set -euo pipefail

cd "$(dirname "$0")/.."

# pinned alongside cue/mars-schema/cue.mod/module.cue
CUE_VERSION_HINT="v0.16.1"

if ! command -v cue >/dev/null 2>&1; then
    echo "check-cue-schema: 'cue' is required on PATH" >&2
    echo "    install: go install cuelang.org/go/cmd/cue@${CUE_VERSION_HINT}" >&2
    exit 2
fi

BASELINE_DIR="cue/mars-schema/generated"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

export MARS_SCHEMA_OUT_DIR="$TMP_DIR"

echo ">> emit json-schema from rust"
cargo run -p mars-config --features schema --bin emit-schema --quiet --locked

# <file>            <json>                    <root def>
schemas=(
    "config|config.json|#Config"
    "render_definition|render_definition.json|#RenderDefinition"
    "deployment|deployment.json|#Deployment"
)

failed=0

echo ">> diff generated cue against committed baseline"
for entry in "${schemas[@]}"; do
    IFS='|' read -r name json_name root <<<"$entry"
    json="$TMP_DIR/$json_name"
    baseline="$BASELINE_DIR/${name}.cue"
    tmp_out="$TMP_DIR/${name}.cue"

    if [[ ! -s "$json" ]]; then
        echo "check-cue-schema: missing or empty schema $json" >&2
        exit 1
    fi
    if [[ ! -f "$baseline" ]]; then
        echo "check-cue-schema: missing committed baseline $baseline" >&2
        echo "    bootstrap with: scripts/refresh-cue-schema.sh" >&2
        failed=1
        continue
    fi

    cue import jsonschema \
        -l "${root}:" \
        -p mars_schema_generated \
        -o "$tmp_out" \
        "$json"

    if ! diff -u "$baseline" "$tmp_out"; then
        echo
        echo "check-cue-schema: rust types diverge from committed baseline ($baseline)." >&2
        echo "    1. run scripts/refresh-cue-schema.sh" >&2
        echo "    2. review the diff above and update cue/mars-schema/*.cue to reflect the new shape" >&2
        echo "    3. ensure cue vet ./cue/mars-schema/... still passes" >&2
        failed=1
    fi
done

echo
echo ">> cue vet ./cue/mars-schema/..."
# cue resolves imports relative to the nearest cue.mod, so vet must run from
# inside the module directory. assert.cue cross-checks the hand-curated schema
# against the generated baseline; a failure here is hand-curated drift.
if ! (cd cue/mars-schema && cue vet ./...); then
    echo
    echo "check-cue-schema: hand-curated schema drifts from the generated baseline." >&2
    echo "    mirror the missing field / corrected discriminant into cue/mars-schema/*.cue" >&2
    echo "    (the failing probe in cue/mars-schema/generated/assert.cue names the def)." >&2
    failed=1
fi

echo
echo ">> cue vet ./cue/mars-style-lib/..."
# style lib is a sibling module; its _check.cue file unifies every #StyleName
# against mars.#StyleEntry to catch schema/library drift on each vet.
(cd cue/mars-style-lib && cue vet ./...) || failed=1

if (( failed != 0 )); then
    exit 1
fi

echo
echo "schema lockstep: ok"
