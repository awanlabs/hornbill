#!/bin/sh
# Hornbill image entrypoint: HORNBILL_ROLE selects the binary.
set -eu

role="${HORNBILL_ROLE:-}"
case "$role" in
  server|media|render|ml)
    exec "/usr/local/bin/hornbill-$role" "$@"
    ;;
  "")
    echo "HORNBILL_ROLE is not set (expected server, media, render or ml)" >&2
    exit 64
    ;;
  *)
    echo "unknown HORNBILL_ROLE=$role (expected server, media, render or ml)" >&2
    exit 64
    ;;
esac
