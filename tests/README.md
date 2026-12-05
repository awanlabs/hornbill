# tests/ — CI checks

Every check GitHub Actions runs lives here as a script in `checks/`.
`.github/workflows/ci.yml` calls them through `run.sh`, so you can run exactly
what CI runs before pushing.

```bash
tests/run.sh               # quick: rust-fmt, web-typecheck, sdk-typecheck, brand
tests/run.sh lint build    # groups and/or single checks
tests/run.sh all           # everything (rust-test/sqlx-cache need DATABASE_URL)
tests/run.sh --list        # all checks and groups
```

## CI jobs → checks

| Job | Checks |
|---|---|
| Lint | `rust-fmt`, `rust-clippy`, `web-lint`, `brand` |
| Build | `rust-build`, `web-typecheck`, `sdk-typecheck`, `web-build` |
| Test | `rust-test`, `sqlx-cache`, `web-test`, `openapi-fresh` (with a Postgres service) |
| Licenses | `licenses` (cargo-deny) |
| Docker image | `docker-build` |
| CI passed | succeeds only if every job above succeeded; use it as the required status check |

## What each check guards

| Check | Fails when |
|---|---|
| `rust-fmt` | Rust code is not rustfmt-formatted |
| `rust-clippy` | any clippy warning (backend crates also deny `unwrap`, `expect`, `panic`) |
| `rust-build` | the workspace does not build without a database (stale `.sqlx/`) |
| `rust-test` | a Rust unit or integration test fails |
| `sqlx-cache` | `.sqlx/` does not match the SQL in the code |
| `wasm-build` | `rust/wasm` does not build as `hornbill-wasm` |
| `web-typecheck` | `tsc` fails in `web/`, including the server document contract |
| `sdk-typecheck` | `@hornbill/sdk` does not typecheck against the generated schema |
| `web-build` | `next build` fails |
| `web-lint` | ESLint errors or warnings exceed `baselines/web-lint.json` |
| `web-test` | `bun test` failures exceed, or passes drop below, `baselines/web-test.json` |
| `openapi-fresh` | the committed spec or SDK differ from what the server code generates |
| `brand` | OpenCut names or domains reach the product, or the license credit is removed |
| `licenses` | a dependency's license or source is not allowed by `deny.toml` |
| `docker-build` | the backend image fails to build, or the entrypoint accepts a bad role |

## Baselines (ratchets)

The web app inherited lint errors and a few failing tests from upstream.
Rather than ignoring those checks, `web-lint` and `web-test` compare against
`baselines/*.json`: CI fails if things get **worse** and passes otherwise.
When you fix some, lock the improvement in:

```bash
UPDATE_BASELINES=1 tests/run.sh web-lint web-test
git add tests/baselines
```

## Adding a check

1. Create `checks/<name>.sh`, starting with
   `source "$(dirname "$0")/../lib.sh"` and a `# check: <description>` line.
2. Exit `0` to pass, non-zero to fail, or call `skip "<reason>"` when a
   prerequisite is missing. `--strict` (used in CI) turns skips into failures.
3. Add it to a group in `run.sh` and to a job in `.github/workflows/ci.yml`.

Logs of the last run are in `tests/.logs/` (git-ignored).
