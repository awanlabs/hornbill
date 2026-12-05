#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: web unit tests (bun test), ratcheted: fails if failures exceed tests/baselines/web-test.json
need bun
need_node_modules
cd web

output="$(bun test 2>&1 || true)"
echo "$output"
pass="$(echo "$output" | sed -n 's/^ *\([0-9][0-9]*\) pass$/\1/p' | tail -1)"
failures="$(echo "$output" | sed -n 's/^ *\([0-9][0-9]*\) fail$/\1/p' | tail -1)"
[ -n "$pass" ] || fail "could not read the bun test summary"
failures="${failures:-0}"
max_fail="$(baseline web-test fail)"
min_pass="$(baseline web-test pass)"
echo "bun test: $pass pass (baseline >= $min_pass), $failures fail (baseline <= $max_fail)"

if [ "${UPDATE_BASELINES:-0}" = 1 ]; then
  write_baseline web-test "{ \"pass\": $pass, \"fail\": $failures }"
  exit 0
fi
[ "$failures" -le "$max_fail" ] || fail "more failing tests than the baseline"
[ "$pass" -ge "$min_pass" ] || fail "fewer passing tests than the baseline (tests deleted or broken?)"
