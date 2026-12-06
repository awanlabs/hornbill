#!/usr/bin/env bash
# Hornbill quality gate: linters, builds and tests in one place.
# CI runs the same checks through this script, so a green local run means a
# green CI run.
#
#   tests/run.sh                 # the "quick" group
#   tests/run.sh all             # everything
#   tests/run.sh lint build      # groups and/or individual checks
#   tests/run.sh --list          # show checks and groups
#   tests/run.sh --strict all    # treat skips as failures (CI)
#   UPDATE_BASELINES=1 tests/run.sh web-lint web-test   # ratchet baselines down
#
# Works with the macOS system bash (3.2): no associative arrays.

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHECKS_DIR="$ROOT/tests/checks"
LOG_DIR="$ROOT/tests/.logs"

group_members() {
  case "$1" in
    quick) echo "rust-fmt web-typecheck sdk-typecheck brand" ;;
    lint) echo "rust-fmt rust-clippy web-lint brand licenses helm ml" ;;
    build) echo "rust-build wasm-build web-build docker-build docker-build-web docker-build-ml" ;;
    test) echo "rust-test sqlx-cache web-test openapi-fresh" ;;
    all) echo "rust-fmt rust-clippy web-lint brand licenses rust-build wasm-build web-typecheck sdk-typecheck web-build rust-test sqlx-cache web-test openapi-fresh helm ml docker-build docker-build-web docker-build-ml" ;;
    *) return 1 ;;
  esac
}

describe() {
  sed -n 's/^# check: //p' "$CHECKS_DIR/$1.sh" | head -1
}

list() {
  echo "Checks:"
  for file in "$CHECKS_DIR"/*.sh; do
    name="$(basename "$file" .sh)"
    printf '  %-14s %s\n' "$name" "$(describe "$name")"
  done
  echo
  echo "Groups:"
  for group in quick lint build test all; do
    printf '  %-6s %s\n' "$group" "$(group_members "$group")"
  done
}

usage() {
  sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
}

strict=0
verbose=0
selected=""
while [ $# -gt 0 ]; do
  case "$1" in
    --strict) strict=1 ;;
    -v | --verbose) verbose=1 ;;
    --list) list; exit 0 ;;
    -h | --help) usage; exit 0 ;;
    -*) echo "unknown option: $1" >&2; exit 2 ;;
    *)
      if members="$(group_members "$1")"; then
        selected="$selected $members"
      elif [ -f "$CHECKS_DIR/$1.sh" ]; then
        selected="$selected $1"
      else
        echo "unknown check or group: $1 (see --list)" >&2
        exit 2
      fi
      ;;
  esac
  shift
done
[ -n "$selected" ] || selected="$(group_members quick)"

# De-duplicate while keeping order.
ordered=""
for name in $selected; do
  case " $ordered " in *" $name "*) ;; *) ordered="$ordered $name" ;; esac
done

mkdir -p "$LOG_DIR"
passed=0 failed=0 skipped=0
failed_names="" skipped_names=""

for name in $ordered; do
  log="$LOG_DIR/$name.log"
  printf '%-14s ' "$name"
  start=$(date +%s)
  if [ "$verbose" = 1 ]; then
    echo
    bash "$CHECKS_DIR/$name.sh" 2>&1 | tee "$log"
    code=${PIPESTATUS[0]}
  else
    bash "$CHECKS_DIR/$name.sh" >"$log" 2>&1
    code=$?
  fi
  elapsed=$(( $(date +%s) - start ))
  case "$code" in
    0)
      passed=$((passed + 1))
      printf 'PASS  (%ss)\n' "$elapsed"
      ;;
    3)
      skipped=$((skipped + 1))
      skipped_names="$skipped_names $name"
      printf 'SKIP  %s\n' "$(sed -n 's/^SKIP: //p' "$log" | tail -1)"
      ;;
    *)
      failed=$((failed + 1))
      failed_names="$failed_names $name"
      printf 'FAIL  (%ss) log: tests/.logs/%s.log\n' "$elapsed" "$name"
      if [ "$verbose" = 0 ]; then
        tail -n 25 "$log" | sed 's/^/    │ /'
      fi
      ;;
  esac
done

echo
echo "passed: $passed  failed: $failed  skipped: $skipped"
[ -n "$failed_names" ] && echo "failed:$failed_names"
[ -n "$skipped_names" ] && echo "skipped:$skipped_names"

if [ "$failed" -gt 0 ]; then
  exit 1
fi
if [ "$strict" = 1 ] && [ "$skipped" -gt 0 ]; then
  echo "--strict: skipped checks count as failures"
  exit 1
fi
exit 0
