#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: OpenAPI spec and TS SDK on disk match what the server code generates
need cargo
need bun
need_node_modules
export SQLX_OFFLINE=true

files="open-api/hornbill-openapi.json open-api/typescript-sdk/src/schema.d.ts"
snapshot() {
  for f in $files; do
    if [ -f "$f" ]; then git hash-object "$f"; else echo "missing $f"; fi
  done
}

# Compare contents before and after regenerating, so this works with
# uncommitted changes locally and on a clean checkout in CI.
before="$(snapshot)"
open-api/bin/generate.sh
after="$(snapshot)"
if [ "$before" != "$after" ]; then
  git --no-pager diff --stat -- open-api/ || true
  fail "open-api/ was out of date and has been regenerated; review and commit open-api/"
fi
echo "open-api/ is up to date"
