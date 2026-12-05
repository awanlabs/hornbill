#!/bin/sh
# Hornbill image entrypoint: HORNBILL_ROLE selects the binary.
set -eu

role="${HORNBILL_ROLE:-}"
case "$role" in
  server|media|render)
    exec "/usr/local/bin/hornbill-$role" "$@"
    ;;
  ml)
    echo "HORNBILL_ROLE=ml runs in the separate hornbill-ml (Python) image" >&2
    exit 64
    ;;
  "")
    echo "HORNBILL_ROLE is not set (expected server, media or render)" >&2
    exit 64
    ;;
  *)
    echo "unknown HORNBILL_ROLE=$role (expected server, media or render)" >&2
    exit 64
    ;;
esac
