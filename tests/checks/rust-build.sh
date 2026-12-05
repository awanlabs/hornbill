#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: Rust workspace builds without a database (committed .sqlx cache)
need cargo
export SQLX_OFFLINE=true
unset DATABASE_URL
cargo build --workspace --all-targets --locked
