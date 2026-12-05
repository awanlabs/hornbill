#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: rust/wasm builds as the hornbill-wasm package (used by web)
need wasm-pack
wasm-pack build rust/wasm --target bundler --out-dir pkg
[ -f rust/wasm/pkg/hornbill_wasm.d.ts ] || fail "wasm-pack did not produce hornbill_wasm.d.ts"
