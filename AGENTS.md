# Agents.md

## Architecture

Hornbill is a monorepo. The server is the source of truth; every client is a thin client of one API (see `docs/architecture/`).

### `rust/`

Compositor, effects, masks and time crates (inherited from OpenCut) plus WASM bindings. Platform-agnostic: no components, no hooks, no framework imports. The web editor consumes it via WASM; the render worker will consume it natively.

### `server/`, `workers/`, `crates/`

Backend in Rust (axum + sqlx). `crates/` holds code shared by the API and the workers (domain types, timeline model, database, job queue, storage). Logic shared between API and workers lives in `crates/`, never duplicated.

### `web/`

Next.js editor UI. It calls into Rust (WASM) for editor logic and into the server through the generated `@hornbill/sdk`.

## Web

### React

- Read components before using them. They may already apply classes, which affects what you need to pass and how to override them.
