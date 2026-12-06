#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: machine-learning image (CPU) builds and serves /ping and /info
need docker
docker info >/dev/null 2>&1 || skip "the Docker daemon is not running"
step "building image"
docker build -t hornbill-machine-learning:test machine-learning
container="$(docker run -d -p 127.0.0.1::3003 hornbill-machine-learning:test)"
trap 'docker logs "$container" 2>&1 | tail -20; docker rm -f "$container" >/dev/null' EXIT
port="$(docker port "$container" 3003/tcp | head -1 | sed 's/.*://')"
for _ in $(seq 1 30); do
  if curl -fsS "http://127.0.0.1:$port/ping" >/dev/null 2>&1; then break; fi
  sleep 1
done
step "service answers and reports both backends"
info="$(curl -fsS "http://127.0.0.1:$port/info")" || fail "/info did not answer"
echo "$info"
echo "$info" | grep -q '"faster-whisper","available":true' || fail "faster-whisper backend missing"
echo "$info" | grep -q '"onnx","available":true' || fail "onnx backend missing"
