# Releasing

Hornbill is **pre-alpha**. Versions follow [SemVer 2.0](https://semver.org):

- `0.y.z` until the first stable release. Before 1.0, a breaking change bumps
  the minor version (0.1 → 0.2).
- Pre-releases carry a suffix: `0.1.0-alpha.1` → `-alpha.2` → `-beta.1` →
  `-rc.1` → `0.1.0`. Tools sort these correctly, so moving from alpha to beta
  never looks like a downgrade.
- One version for the whole product: the Rust workspace (server, workers),
  the API spec, the web app, the SDK and the Helm chart's `appVersion`. The
  OpenCut compositor crates in `rust/` keep their own versions.

## Images

| Tag | Moves? | Published for |
|---|---|---|
| `0.1.0-alpha.1` | no | that release |
| `alpha` / `beta` / `rc` | yes | the newest release on that channel |
| `latest`, `0.1` | yes | stable releases only |
| `main` | yes | every merge to main |
| `sha-<short>` | no | every build |

Images:

| Image | Contents |
|---|---|
| `ghcr.io/awanlabs/hornbill-server` | API server and the media and ml workers |
| `ghcr.io/awanlabs/hornbill-render` | render worker (server image plus Chromium) |
| `ghcr.io/awanlabs/hornbill-machine-learning` | ML service, CPU (`<version>`) and CUDA (`<version>-cuda`, channel tags too, e.g. `alpha-cuda`) |
| `ghcr.io/awanlabs/hornbill-web` | web editor |

The ML image's version lives in `machine-learning/pyproject.toml`;
`script/bump-version.sh` sets it with the rest, and the Release workflow
checks it against the tag.

## Cutting a release

1. On a branch from main, set the version:
   ```bash
   script/bump-version.sh 0.1.0-alpha.2
   ```
   It updates Cargo, the package.json files and the chart's `appVersion`,
   refreshes `Cargo.lock`, and regenerates the OpenAPI spec and SDK. Also bump
   the chart's own `version` if the chart changed.
2. Open a PR titled `chore: release v0.1.0-alpha.2`. CI runs as usual.
3. After it merges, tag the merge commit on main:
   ```bash
   git checkout main && git pull
   git tag v0.1.0-alpha.2 && git push origin v0.1.0-alpha.2
   ```
4. The Release workflow:
   - checks that the tag matches the version in the code
   - pushes both images with the version, channel and sha tags
   - creates the GitHub release: a pre-release for `-alpha/-beta/-rc`, with
     notes generated from the merged PRs
5. Edit the release notes: lead with breaking changes and upgrade steps.

## Labels for release notes

Generated notes group PRs by label (`.github/release.yml`):

| Label | Section |
|---|---|
| `breaking-change` | Breaking changes |
| `core`, `epic`, `enhancement` | Features |
| `bug` | Fixes |
| `tech-debt`, `dependencies`, `ci` | Maintenance |
| `skip-changelog` | left out |

Anything unlabelled lands under "Other changes".
