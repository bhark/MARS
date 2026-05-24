#!/usr/bin/env bash
# generate-clusterrole.sh - regenerate the operator RBAC role chart templates
# from the operator code (single source of truth at
# bin/mars-operator/src/clusterrole.rs) and write them to
# charts/mars-operator/templates/{clusterrole.yaml,role.yaml}. CI compares the
# regenerated output against the committed file to catch drift, mirroring
# generate-crd.sh.

set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cluster_out="${repo_root}/charts/mars-operator/templates/clusterrole.yaml"
role_out="${repo_root}/charts/mars-operator/templates/role.yaml"

cd "${repo_root}"
cargo run --quiet -p mars-operator -- print-clusterrole > "${cluster_out}"
cargo run --quiet -p mars-operator -- print-role > "${role_out}"

echo "wrote ${cluster_out}"
echo "wrote ${role_out}"
