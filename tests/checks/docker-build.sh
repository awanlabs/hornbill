#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: backend container image builds (deploy/Dockerfile)
need docker
docker info >/dev/null 2>&1 || skip "the Docker daemon is not running"
docker build -f deploy/Dockerfile -t hornbill:test .
docker run --rm -e HORNBILL_ROLE=nope hornbill:test 2>&1 | grep -q "unknown HORNBILL_ROLE"   || fail "entrypoint did not reject an unknown role"
