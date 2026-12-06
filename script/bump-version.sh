#!/usr/bin/env bash
# Set the Hornbill release version everywhere it lives, then regenerate what
# depends on it. Usage:
#
#   script/bump-version.sh 0.1.0-alpha.2
#
# Versions follow SemVer 2.0: 0.y.z while unstable (a breaking change bumps
# y), with pre-release suffixes -alpha.N, -beta.N, -rc.N. See docs/releasing.md.
set -euo pipefail
cd "$(dirname "$0")/.."

version="${1:-}"
semver='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-(alpha|beta|rc)\.(0|[1-9][0-9]*))?$'
if ! [[ "$version" =~ $semver ]]; then
  echo "usage: $0 <version>   e.g. 0.1.0-alpha.2, 0.1.0-rc.1, 0.1.0" >&2
  echo "(SemVer, optional -alpha.N / -beta.N / -rc.N suffix, no leading v)" >&2
  exit 64
fi

current="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
echo "→ $current → $version"

# Rust workspace (server, workers, crates): one shared version.
perl -0pi -e "s/(\[workspace\.package\][^\[]*?\nversion = )\"[^\"]*\"/\${1}\"$version\"/" Cargo.toml
# JS packages.
for pkg in web/package.json open-api/typescript-sdk/package.json; do
  perl -pi -e "s/^(  \"version\": )\"[^\"]*\"/\${1}\"$version\"/" "$pkg"
done
# Python ML service.
perl -pi -e "s/^version = \".*\"/version = \"$version\"/" machine-learning/pyproject.toml
perl -pi -e "s/^__version__ = \".*\"/__version__ = \"$version\"/" machine-learning/src/hornbill_ml/__init__.py
(cd machine-learning && uv lock --quiet)
# Helm chart: the images it installs by default.
perl -pi -e "s/^appVersion: .*/appVersion: \"$version\"/" deploy/helm/hornbill/Chart.yaml

# Cargo.lock, then the OpenAPI spec and SDK (info.version comes from Cargo).
cargo update --workspace --quiet
open-api/bin/generate.sh

echo
echo "Now:"
echo "  1. Bump 'version' in deploy/helm/hornbill/Chart.yaml if the chart changed"
echo "  2. Open a PR 'chore: release v$version' and merge it"
echo "  3. Tag the merge commit:  git tag v$version && git push origin v$version"
