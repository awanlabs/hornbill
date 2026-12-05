# Shared helpers for tests/checks/*.sh. Source this file; do not run it.
#
# Exit codes understood by tests/run.sh:
#   0 = pass, 1 = fail, 3 = skip (a prerequisite is missing)

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export ROOT
cd "$ROOT" || exit 1

skip() {
  echo "SKIP: $*"
  exit 3
}

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

step() {
  echo "→ $*"
}

# Skip unless a command is installed.
need() {
  command -v "$1" >/dev/null 2>&1 || skip "$1 is not installed"
}

# Fail (not skip): JS checks are meaningless without dependencies.
need_node_modules() {
  [ -d "$ROOT/node_modules" ] || fail "node_modules is missing; run: bun run build:wasm && bun install"
  [ -e "$ROOT/rust/wasm/pkg/package.json" ] || fail "rust/wasm/pkg is missing; run: bun run build:wasm"
}

# Skip unless a Postgres server is configured.
need_db() {
  [ -n "${DATABASE_URL:-}" ] || skip "DATABASE_URL is not set (point it at a Postgres server)"
}

# Read a numeric field from a JSON baseline file using bun (available
# wherever the JS checks run, including Windows CI runners).
baseline() {
  bun -e "console.log(JSON.parse(require('fs').readFileSync('$ROOT/tests/baselines/$1.json','utf8'))['$2'])"
}

# Rewrite a baseline file: write_baseline <name> '<json>'
write_baseline() {
  printf '%s\n' "$2" >"$ROOT/tests/baselines/$1.json"
  echo "updated tests/baselines/$1.json"
}
