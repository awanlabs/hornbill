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
for role in server media render ml; do
  out="$(docker run --rm --entrypoint "hornbill-$role" -e HORNBILL_ROLE="$role" hornbill:test 2>&1 || true)"
  # Without DATABASE_URL the binary must start and fail on config, not crash.
  echo "$out" | grep -q "DATABASE_URL is required" \
    || fail "hornbill-$role did not start correctly: $out"
done

step "render image (with Chromium) builds"
docker build -f deploy/Dockerfile --target render -t hornbill-render:test .

step "Chromium runs and decodes H.264 through WebCodecs (or exported video would be black)"
docker run --rm --entrypoint chromium hornbill-render:test --version
# WebCodecs only exists in secure contexts: a file:// page is one (data: isn't).
check_dir="$(mktemp -d)"
trap 'rm -rf "$check_dir"' EXIT
cat > "$check_dir/check.html" <<'HTML'
<script>
document.title = "secure:" + isSecureContext + " decoder:" + typeof VideoDecoder;
VideoDecoder.isConfigSupported({ codec: "avc1.42E01E", codedWidth: 640, codedHeight: 360 })
  .then((r) => { document.title += " h264:" + r.supported; })
  .catch((e) => { document.title += " h264:error(" + e.name + ": " + e.message + ")"; });
</script>
HTML
chmod 755 "$check_dir"
chmod 644 "$check_dir/check.html"
out="$(docker run --rm -v "$check_dir:/check:ro" --entrypoint chromium hornbill-render:test \
  --headless=new --no-sandbox --disable-gpu --disable-dev-shm-usage --user-data-dir=/tmp/chrome-check \
  --virtual-time-budget=5000 --dump-dom file:///check/check.html 2>/dev/null || true)"
title="$(echo "$out" | grep -o '<title>[^<]*' | sed 's/<title>//' || true)"
echo "result: $title"
echo "$title" | grep -q "h264:true" || fail "Chromium in the render image can't decode H.264 with WebCodecs ($title)"
