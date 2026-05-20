#!/usr/bin/env bash
#
# regenerates the cue/mars-schema/generated/ baseline from the current rust
# model. run this after intentional changes to mars-config::model::*; inspect
# the diff, mirror the new shape into the hand-curated cue/mars-schema/*.cue
# files, then commit both sides together.
#
# pairs with scripts/check-cue-schema.sh, which fails ci when the baseline
# disagrees with what the rust types currently emit.

set -euo pipefail

cd "$(dirname "$0")/.."

# pinned alongside cue/mars-schema/cue.mod/module.cue
CUE_VERSION_HINT="v0.16.1"

if ! command -v cue >/dev/null 2>&1; then
    echo "refresh-cue-schema: 'cue' is required on PATH" >&2
    echo "    install: go install cuelang.org/go/cmd/cue@${CUE_VERSION_HINT}" >&2
    exit 2
fi

OUT_DIR="cue/mars-schema/generated"
mkdir -p "$OUT_DIR"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

export MARS_SCHEMA_OUT_DIR="$TMP_DIR"

echo ">> emit json-schema from rust"
cargo run -p mars-config --features schema --bin emit-schema --quiet --locked

# one file per top-level dto; each carries its own `#`-prefixed root so the
# three files coexist in a single `mars_schema_generated` package.
#   <file>            <json>                    <root def>
schemas=(
    "config|config.json|#Config"
    "render_definition|render_definition.json|#RenderDefinition"
    "deployment|deployment.json|#Deployment"
)

changed=()
for entry in "${schemas[@]}"; do
    IFS='|' read -r name json_name root <<<"$entry"
    json="$TMP_DIR/$json_name"
    target="$OUT_DIR/${name}.cue"
    tmp_out="$TMP_DIR/${name}.cue"

    if [[ ! -s "$json" ]]; then
        echo "refresh-cue-schema: missing or empty schema $json" >&2
        exit 1
    fi

    cue import jsonschema \
        -l "${root}:" \
        -p mars_schema_generated \
        -o "$tmp_out" \
        "$json"

    if [[ -f "$target" ]] && cmp -s "$tmp_out" "$target"; then
        continue
    fi
    mv "$tmp_out" "$target"
    changed+=("$target")
done

echo
if (( ${#changed[@]} == 0 )); then
    echo "refresh-cue-schema: baseline already up to date"
else
    echo "refresh-cue-schema: updated ${#changed[@]} file(s):"
    for f in "${changed[@]}"; do
        echo "    $f"
    done
    echo
    echo "next: inspect the diff, update cue/mars-schema/*.cue to reflect the"
    echo "new rust-side shape, run scripts/check-cue-schema.sh, then commit."
fi
