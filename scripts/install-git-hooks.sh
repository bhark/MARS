#!/usr/bin/env bash
#
# install-git-hooks.sh - point this clone at the in-repo .githooks/ directory
# so the MARS pre-push gate runs automatically. one-time, per-clone setup.

set -euo pipefail

cd "$(dirname "$0")/.."

git config core.hooksPath .githooks
echo "core.hooksPath -> .githooks"
echo "active hooks:"
ls -1 .githooks/ | sed 's/^/    /'
echo
echo "bypass in an emergency with: git push --no-verify"
