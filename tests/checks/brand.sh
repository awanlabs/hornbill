#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: no OpenCut branding in the product (UI, metadata, package names, domains)
#
# MIT covers OpenCut's code, not its brand. Provenance notes for developers
# ("forked from OpenCut") are fine; anything a user or package manager sees is not.

failed=0

report() {
  echo "$2"
  echo "  ↳ $1"
  echo
  failed=1
}

# 1. Anywhere: OpenCut domains and package/crate names.
hits="$(git grep -I -n -i -E 'opencut\.app|@opencut/|opencut-wasm|opencut_wasm|"name": *"opencut|^name = "opencut' \
  -- . ':!NOTICE' ':!LICENSES/' ':!*.lock' ':!bun.lock' ':!tests/checks/brand.sh' || true)"
[ -z "$hits" ] || report "OpenCut domain or package name" "$hits"

# 2. The web app (UI text, metadata, assets): no OpenCut name except the credit.
hits="$(git grep -I -n -i 'opencut' -- web/src web/public ':!web/src/site/social.ts' || true)"
[ -z "$hits" ] || report "OpenCut name in the web app (credit belongs in web/src/site/social.ts)" "$hits"

# 3. Logo files named after OpenCut.
hits="$(git ls-files | grep -i 'opencut' | grep -v '^LICENSES/MIT-OpenCut.txt$' || true)"
[ -z "$hits" ] || report "file named after OpenCut" "$hits"

# 4. The credit itself must stay (license requirement).
grep -q "OpenCut" NOTICE || report "NOTICE must credit OpenCut (MIT requirement)" "NOTICE"
[ -f LICENSES/MIT-OpenCut.txt ] || report "LICENSES/MIT-OpenCut.txt must exist" "LICENSES/"

[ "$failed" = 0 ] || fail "branding check failed"
echo "no OpenCut branding in the product; license credit present"
