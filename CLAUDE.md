# CLAUDE.md

Context for AI agents working in this repo. Humans: see README.md and
`.github/CONTRIBUTING.md`.

## What this is

Hornbill: self-hosted video editor. Immich-style monorepo. The server is the
source of truth; clients use the generated SDK. Forked from OpenCut (MIT); our
code is Apache-2.0. Keep `NOTICE` and `LICENSES/MIT-OpenCut.txt`, and never
reintroduce OpenCut branding.

## Layout

| Path | Lang | Notes |
|---|---|---|
| `server/` | Rust | axum API, `routes/*` + `error.rs` + `auth/` (sessions, API keys, CSRF); bin `openapi` prints the spec |
| `workers/media`, `workers/render` | Rust | `JobHandler` impls run by `hornbill_queue::Worker` |
| `machine-learning/` | Python | ML inference service (FastAPI, uv): faster-whisper (default) or ONNX backends; stateless (ADR-014) |
| `workers/ml` | Rust | `hornbill-ml`: claims `ml.transcribe`, holds the GPU slot, streams audio to `machine-learning/` (sidecar in the ML pod) |
| `crates/hornbill-core` | Rust | ids, `JobKind`, `WorkerRole`, job payloads (pure) |
| `crates/hornbill-timeline` | Rust | project document model (= web `SerializedProject` v31), validation (pure) |
| `crates/hornbill-db` | Rust | pool, `migrations/`, repositories (`impl PgExecutor`) |
| `crates/hornbill-queue` | Rust | Postgres queue + worker runtime |
| `crates/hornbill-storage` | Rust | `RelPath`, `content_path`, `Storage`/`LocalFs` |
| `crates/hornbill-config` | Rust | env config, tracing, shutdown signal |
| `rust/` | Rust | OpenCut compositor crates (`hornbill-*` packages, short dep keys) + `rust/wasm` |
| `web/` | TS | Next.js editor; uses `hornbill-wasm` (local) and `@hornbill/sdk` |
| `open-api/` | | generated spec + `typescript-sdk`; `bin/generate.sh` |
| `deploy/` | | `Dockerfile` (all Rust bins), `entrypoint.sh`, `docker-compose.yml`, `helm/hornbill` chart, `argocd/` example |
| `docs/` | | architecture, ADRs, guardrails |

## Commands

```bash
# Postgres for tests/dev (database "hornbill")
docker compose -f deploy/docker-compose.yml up -d db
export DATABASE_URL=postgres://hornbill:hornbill@localhost:5432/hornbill

cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                        # sqlx::test makes a DB per test
cargo sqlx prepare --workspace -- --all-targets   # after any SQL change; commit .sqlx/
open-api/bin/generate.sh                      # after any route/DTO change; commit open-api/

HORNBILL_AUTH_MODE=dev cargo run -p hornbill-server   # :3283, docs at /api/docs
(cd machine-learning && uv sync --extra cpu && uv run pytest && uv run hornbill-ml)   # ML on :3003
cargo run -p hornbill-media

bun run build:wasm && bun install && bun dev:web       # editor on :3000 (needs the server; or NEXT_PUBLIC_HORNBILL_BROWSER_ONLY=true)
(cd web && bunx tsc --noEmit -p .)
```

## Rules

Read `docs/guardrails/NEVER_DO.md` and `ALWAYS_DO.md`. The essentials:

- No `unwrap`/`expect`/`panic` outside tests (lint-enforced). No `unsafe`.
- SQL only through `sqlx::query!` with binds; scope by `owner_id`.
- Errors: 4xx for bad input, 5xx for server faults; problem+json via `ApiError`.
  The client fallback policy depends on this split.
- Shared logic goes in `crates/`; workers never depend on `server`.
- The web app reaches the API only through `/hornbill-api` (route handler in
  `web/src/app/hornbill-api`, target `HORNBILL_API_URL` at runtime, default
  `http://localhost:3283`). Never bake an API address into the web build.
  Server mode is the default; `NEXT_PUBLIC_HORNBILL_BROWSER_ONLY=true` builds
  the browser-only editor.
- Change `deploy/helm/hornbill` → bump `version` in its `Chart.yaml` and run
  `tests/run.sh helm`.
- Server export's chrome engine runs `web/src/services/server-render/run.ts`
  in headless Chromium. If you add an editor boot step (a registry, the GPU
  renderer, fonts), mirror it in `prepareRenderer` there (ADR-013).
- The release version lives in `[workspace.package]` and changes only through
  `script/bump-version.sh` (see `docs/releasing.md`).
- The timeline document lives only in `hornbill-timeline`. Keep it lossless
  (`extra`), and keep `web/src/services/storage/server-document-contract.ts`
  compiling.
- Never edit generated files (`open-api/hornbill-openapi.json`, `schema.d.ts`,
  `.sqlx/`), and never edit applied migrations.
- Check the license before adding a dependency (`cargo deny check`).

## Known gaps

- `bun test` in `web/`: 4 tests fail to load the wasm module under bun (this
  was already the case upstream).
- `bun run lint` in `web/` reports about 128 upstream lint issues (also
  inherited).
- `HORNBILL_AUTH_MODE` is `local` (accounts, default) or `dev`. OIDC is not
  built yet. Login rate limiting is per email only (no per-IP limit until a
  trusted-proxy setting exists).
