#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: @hornbill/sdk typechecks against the generated schema
need bun
need_node_modules
cd open-api/typescript-sdk
bun run typecheck
