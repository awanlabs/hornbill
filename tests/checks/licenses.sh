#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: Rust dependency licenses and sources (cargo-deny)
need cargo-deny
cargo deny check licenses sources bans
