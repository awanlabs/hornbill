# ADR-002: Code-first OpenAPI with utoipa

- **Status:** Accepted (2026-12-05)

## Context

The OpenAPI spec is the contract for every client (web now, mobile later), and
SDKs are generated from it. Either the spec is written by hand and the server
generated from it (spec-first), or the server code produces the spec
(code-first).

## Decision

Code-first. Handlers carry `#[utoipa::path]`, DTOs derive `ToSchema`, and routes
are registered through `utoipa_axum::OpenApiRouter`, so the spec cannot list a
route that does not exist. `cargo run -p hornbill-server --bin openapi` writes
`open-api/hornbill-openapi.json`, which is committed. `open-api/bin/generate.sh`
also regenerates the TS SDK (`openapi-typescript` + `openapi-fetch`, both MIT).
CI fails if the committed files are stale.

## Consequences

- One source of truth (Rust types), the same model as Immich (NestJS
  decorators → spec → SDKs).
- Spec diffs show up in PRs, so API changes get reviewed.
- Rust server-stub generators for spec-first are weak; code-first avoids that
  glue.
- Rich types need occasional `#[schema(value_type = ...)]` hints (e.g.
  `MediaTime` → `i64`).
