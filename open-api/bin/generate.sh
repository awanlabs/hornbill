#!/usr/bin/env bash
# Regenerate the OpenAPI spec from the server code, then the SDKs from the spec.
# CI runs this and fails if the result differs from what is committed.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

echo "→ open-api/hornbill-openapi.json (from hornbill-server)"
cargo run --quiet --package hornbill-server --bin openapi > open-api/hornbill-openapi.json.tmp
mv open-api/hornbill-openapi.json.tmp open-api/hornbill-openapi.json

echo "→ open-api/typescript-sdk/src/schema.d.ts"
(cd open-api/typescript-sdk && bun run generate)

# Dart SDK: added when mobile development starts (openapi-generator, dart-dio).
