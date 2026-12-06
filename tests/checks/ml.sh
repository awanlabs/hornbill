#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: machine-learning service: ruff, tests (fakes), no GPL dependencies
need uv
cd machine-learning
step "install (CPU extra, locked)"
uv sync --frozen --extra cpu --quiet
step "ruff"
uv run ruff check src tests
uv run ruff format --check src tests
step "pytest"
uv run pytest -q
step "licenses (no GPL/AGPL/LGPL)"
uv run pip-licenses --partial-match --fail-on "GPL" >/dev/null
