#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: backend images build (server and render targets), entrypoint works, Chromium decodes H.264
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

step "render image (with Chromium) builds"
docker build -f deploy/Dockerfile --target render -t hornbill-render:test .

step "Chromium runs and decodes H.264 through WebCodecs (or exported video would be black)"
docker run --rm --entrypoint chromium hornbill-render:test --version
html='<script>VideoDecoder.isConfigSupported({codec:"avc1.42E01E",codedWidth:640,codedHeight:360}).then(r=>{document.title="h264:"+r.supported}).catch(e=>{document.title="h264:error"})</script>'
out="$(docker run --rm --entrypoint chromium hornbill-render:test \
  --headless=new --no-sandbox --disable-gpu --disable-dev-shm-usage \
  --virtual-time-budget=5000 --dump-dom "data:text/html,$html" 2>/dev/null || true)"
echo "$out" | grep -o "h264:[a-z]*" || true
echo "$out" | grep -q "h264:true" || fail "Chromium in the render image can't decode H.264 with WebCodecs"
