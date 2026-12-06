#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: web container image builds (web/Dockerfile), serves, and proxies /hornbill-api at runtime
need docker
docker info >/dev/null 2>&1 || skip "the Docker daemon is not running"

step "building image"
docker build -f web/Dockerfile -t hornbill-web:test .

step "starting it with an API address that is down"
container="$(docker run -d -p 127.0.0.1::3000 -e HORNBILL_API_URL=http://127.0.0.1:9 hornbill-web:test)"
trap 'docker logs "$container" 2>&1 | tail -20; docker rm -f "$container" >/dev/null' EXIT
port="$(docker port "$container" 3000/tcp | head -1 | sed 's/.*://')"

ready=0
for _ in $(seq 1 30); do
  if curl -fsS "http://127.0.0.1:$port/api/health" >/dev/null 2>&1; then ready=1; break; fi
  sleep 1
done
[ "$ready" = 1 ] || fail "the web server did not become healthy"

step "the proxy reads HORNBILL_API_URL at runtime (502 problem when the API is down)"
status="$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/hornbill-api/api/health")"
[ "$status" = 502 ] || fail "expected 502 from /hornbill-api with the API down, got $status"

step "pages render"
status="$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/login")"
[ "$status" = 200 ] || fail "/login returned $status"
