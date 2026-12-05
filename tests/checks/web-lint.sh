#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: web ESLint, ratcheted: fails if errors/warnings exceed tests/baselines/web-lint.json
need bun
need_node_modules

report="$ROOT/tests/.logs/web-lint.eslint.json"
mkdir -p "$(dirname "$report")"
# eslint exits 1 when it finds problems; the ratchet below decides pass/fail.
bunx eslint web/src --ext .ts,.tsx -f json -o "$report" || true
[ -s "$report" ] || fail "eslint produced no report (configuration error?)"

counts="$(bun -e "
const r = JSON.parse(require('fs').readFileSync('$report', 'utf8'));
const e = r.reduce((n, f) => n + f.errorCount, 0);
const w = r.reduce((n, f) => n + f.warningCount, 0);
console.log(e + ' ' + w);
")"
errors="${counts% *}"
warnings="${counts#* }"
max_errors="$(baseline web-lint errors)"
max_warnings="$(baseline web-lint warnings)"
echo "eslint: $errors errors (baseline $max_errors), $warnings warnings (baseline $max_warnings)"

if [ "${UPDATE_BASELINES:-0}" = 1 ]; then
  write_baseline web-lint "{ \"errors\": $errors, \"warnings\": $warnings }"
  exit 0
fi
if [ "$errors" -gt "$max_errors" ] || [ "$warnings" -gt "$max_warnings" ]; then
  echo "New lint problems were introduced. Details:"
  bunx eslint web/src --ext .ts,.tsx || true
  fail "lint got worse than the baseline; fix the new problems above"
fi
if [ "$errors" -lt "$max_errors" ] || [ "$warnings" -lt "$max_warnings" ]; then
  echo "Lint improved. Lock it in: UPDATE_BASELINES=1 tests/run.sh web-lint"
fi
