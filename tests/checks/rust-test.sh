#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: Rust unit + integration tests (needs Postgres via DATABASE_URL)
need cargo
need_db
export SQLX_OFFLINE=true
cargo test --workspace --locked
