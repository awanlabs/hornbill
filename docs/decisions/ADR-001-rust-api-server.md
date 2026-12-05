# ADR-001: API server in Rust (axum + sqlx)

- **Status:** Accepted (2026-12-05)

## Context

The media and render workers are Rust (CPU-heavy work, and the compositor
crates under `rust/` are Rust). The API itself is not CPU-bound, so the choice
is about where shared logic lives and who can contribute. The candidates were
TypeScript (Immich-style, shares types with web), Go (approachable; useful for
learning the Kubernetes ecosystem), and Rust.

## Decision

Write the API in Rust with **axum** (HTTP) and **sqlx** (compile-time checked
SQL, no ORM).

## Consequences

- Queue logic, storage paths, job payloads and the timeline model are written
  once in `crates/` and used by the API and the workers. With a TS or Go API,
  each would exist twice.
- The backend is one language instead of two, so the repo has four languages
  (Rust, TypeScript, Python for ML, Dart later), not five.
- The native render path (roadmap step 5) can call the same compositor and
  timeline code as the API.
- Contributor pool is smaller than for TS or Go. We offset this with strict
  layering, an endpoint recipe in CONTRIBUTING, CI that explains failures, and
  most first issues being in `web/` (TypeScript).
- Web gets API types from the generated SDK. Mobile needs an SDK anyway, so TS
  type sharing was a small advantage.

## Alternatives considered

- **TypeScript (NestJS/Hono):** fastest to ship and familiar, but it duplicates
  queue and storage rules with the Rust workers.
- **Go:** easy drive-by PRs. It is a fifth language, and every shared rule exists
  in Go and Rust. Go is better learned where it is native: a future Hornbill
  Kubernetes operator or infra tooling.
- **Rust core behind a TS API (napi-rs/WASM, Comet-style fallback):** two
  implementations of the same logic to keep identical, and no existing engine
  to fall back to. Rejected. The useful version of that idea is the client's
  server-vs-browser fallback, decided up front by a capability check
  (`docs/architecture/06_client_fallback.md`).
