#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: Rust lints (clippy, warnings are errors)
need cargo
export SQLX_OFFLINE=true
cargo clippy --workspace --all-targets --locked -- -D warnings
