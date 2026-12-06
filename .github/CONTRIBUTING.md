# Contributing to Hornbill

Thanks for helping! Hornbill is early (bootstrap stage), so for anything bigger
than a bug fix, **open an issue first** so we can agree on the approach before
you write code.

- New to the codebase? Look for `good first issue`. Most are in `web/` (TypeScript).
- Read [`docs/architecture/00_system_overview.md`](../docs/architecture/00_system_overview.md)
  for the big picture.

## Setup

### Prerequisites

| Tool | For |
|---|---|
| [Rust](https://rustup.rs) (version pinned by `rust-toolchain.toml`) | everything; the editor uses Rust via WASM |
| [wasm-pack](https://rustwasm.github.io/wasm-pack/) | building `rust/wasm` for the editor |
| [Bun](https://bun.sh) 1.4.5 (pinned in `package.json`) | `web/` and the TS SDK |
| [Docker](https://docs.docker.com/get-docker/) | Postgres (and Redis for the web app) |
| [sqlx-cli](https://crates.io/crates/sqlx-cli) (optional) | only when you change SQL |

### First run

```bash
git clone <your fork> && cd hornbill

# Postgres (database "hornbill") and the Redis used by sound search
docker compose -f deploy/docker-compose.yml up -d db redis serverless-redis-http

# Editor
cp web/.env.example web/.env.local
bun run build:wasm      # builds rust/wasm → the hornbill-wasm package
bun install
bun dev:web             # http://localhost:3000, talks to the API below
                        # (no server: NEXT_PUBLIC_HORNBILL_BROWSER_ONLY=true bun dev:web)

# API server and media worker
export DATABASE_URL=postgres://hornbill:hornbill@localhost:5432/hornbill
HORNBILL_AUTH_MODE=dev cargo run -p hornbill-server   # http://localhost:3283/api/docs (dev: no sign-in)
cargo run -p hornbill-media
```

Rebuild the WASM package (`bun run build:wasm`, or `bun dev:wasm` to watch)
after editing anything under `rust/`.

## Before you push

| Changed | Run |
|---|---|
| Rust | `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` |
| SQL (queries or migrations) | `cargo sqlx prepare --workspace -- --all-targets`, then commit `.sqlx/` |
| An API route or DTO | `open-api/bin/generate.sh`, then commit `open-api/` |
| Web | `cd web && bunx tsc --noEmit -p . && bun run lint` |

`cargo test` needs `DATABASE_URL` pointing at a Postgres server. Each database
test gets its own fresh database.

CI runs the same checks via `tests/run.sh` (see `tests/README.md`); run `tests/run.sh all` locally first. If CI says
`open-api/ is out of date`, run the generator and commit.

## Adding an API endpoint

1. **DTOs** in `server/src/routes/<area>.rs`: `#[derive(Serialize|Deserialize, ToSchema)]`,
   `#[serde(rename_all = "camelCase")]`.
2. **Handler** annotated with `#[utoipa::path(...)]` (method, path, tag,
   `operation_id`, every response including errors as `body = Problem`).
   Take `CurrentUser` for authenticated routes (`AdminUser` for admin-only ones). Use `crate::extract::{Json, Path}`
   so bad input returns problem+json.
3. **Data access** as a function in `crates/hornbill-db` (`sqlx::query!`, scoped
   by `owner_id`, takes `impl PgExecutor`). If a worker needs the same logic,
   it belongs in `crates/`.
4. **Errors:** return `ApiError` (`not_found`, `unprocessable`,
   `version_conflict`, ...). Bad input is 4xx, server faults are 5xx.
5. **Register** the handler in the area's `router()` with `routes!(...)`.
6. **Test** in `server/tests/` with `#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]`:
   the happy path and every error status you documented.
7. **Regenerate** with `open-api/bin/generate.sh`, and commit the spec and SDK.

## Adding a background job

1. Payload struct in `crates/hornbill-core/src/payloads.rs` implementing
   `JobPayload` (add a `JobKind` if new).
2. `JobHandler` impl in the worker (`workers/<role>/src/lib.rs`), registered in
   `worker()`. Return `JobError::Permanent` for bad input and
   `JobError::Retryable` for transient failures.
3. Enqueue with `hornbill_queue::enqueue_payload(&mut tx, ...)` in the same
   transaction as the row it refers to.

## Guidelines

- Follow [`docs/guardrails`](../docs/guardrails/): no `unwrap` outside tests, SQL
  only via binds, thin handlers, never edit generated files.
- Check a dependency's license before adding it (GPL/AGPL is not accepted).
- Big or hard-to-reverse decisions get an ADR in `docs/decisions/`.
- Keep PRs focused, and describe *why* as well as what.

## Reporting bugs and ideas

Use the issue templates. For security issues, see [SECURITY.md](SECURITY.md);
please don't open public issues for those.

## Releases

Maintainers cut releases with `script/bump-version.sh` and a `v*` tag; see
[docs/releasing.md](../docs/releasing.md). Label your PR (`bug`,
`enhancement`, `breaking-change`, ...) so it lands in the right section of the
generated release notes.
