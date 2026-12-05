#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: Rust formatting (rustfmt)
need cargo
cargo fmt --all --check
