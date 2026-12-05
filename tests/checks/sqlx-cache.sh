#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: .sqlx offline query cache matches the SQL in the code
need cargo
need_db
cargo sqlx --version >/dev/null 2>&1 || skip "sqlx-cli is not installed (cargo install sqlx-cli --no-default-features --features postgres,rustls)"
step "applying migrations to \$DATABASE_URL"
cargo sqlx migrate run --source crates/hornbill-db/migrations
step "checking .sqlx"
SQLX_OFFLINE=false cargo sqlx prepare --workspace --check -- --all-targets \
  || fail ".sqlx is stale; run: cargo sqlx prepare --workspace -- --all-targets"
