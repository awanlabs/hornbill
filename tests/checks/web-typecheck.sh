#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: web TypeScript typecheck (includes the server document contract)
need bun
need_node_modules
cd web
bunx tsc --noEmit -p .
