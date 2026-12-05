#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: committed OpenAPI spec and TS SDK match the server code
need cargo
need bun
need_node_modules
export SQLX_OFFLINE=true
open-api/bin/generate.sh
if ! git diff --quiet -- open-api/ || [ -n "$(git ls-files --others --exclude-standard open-api/)" ]; then
  git --no-pager diff --stat -- open-api/
  fail "open-api/ is out of date; run open-api/bin/generate.sh and commit the result"
fi
