#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: backend container image builds (deploy/Dockerfile) and its entrypoint works
need docker
docker info >/dev/null 2>&1 || skip "the Docker daemon is not running"

step "building image"
docker build -f deploy/Dockerfile -t hornbill:test .

# The entrypoint exits non-zero on purpose for a bad role, so capture output
# instead of piping (pipefail would report docker's exit code, not grep's).
step "entrypoint rejects an unknown role"
out="$(docker run --rm -e HORNBILL_ROLE=nope hornbill:test 2>&1 || true)"
echo "$out"
echo "$out" | grep -q "unknown HORNBILL_ROLE" || fail "entrypoint did not reject an unknown role"

step "ffmpeg and ffprobe are installed for the media worker"
for tool in ffmpeg ffprobe; do
  docker run --rm --entrypoint "$tool" hornbill:test -version >/dev/null \
    || fail "$tool is missing from the image"
done

step "each role's binary is present and runs"
for role in server media render; do
  out="$(docker run --rm --entrypoint "hornbill-$role" -e HORNBILL_ROLE="$role" hornbill:test 2>&1 || true)"
  # Without DATABASE_URL the binary must start and fail on config, not crash.
  echo "$out" | grep -q "DATABASE_URL is required" \
    || fail "hornbill-$role did not start correctly: $out"
done
