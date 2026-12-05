# ADR-006: Timeline document modelled once, in Rust

- **Status:** Accepted (2026-12-05)

## Context

The project document is read by the editor (TS), validated and stored by the
server, rendered by the render worker, and later edited on mobile (Dart).
Hand-writing it in several languages guarantees drift.

## Decision

- `crates/hornbill-timeline` is the single model. TS and Dart types are
  generated from it through the OpenAPI spec.
- It mirrors the editor's existing `SerializedProject` (v31) rather than
  inventing a new shape, and reuses `MediaTime`/`FrameRate` from
  `rust/crates/time`, the crate the editor already runs as WASM.
- **Lossless:** unknown keys are kept in `extra`; deep editor internals
  (animations, masks) stay opaque JSON until the server needs them.
- **Guarded:** `web/src/services/storage/server-document-contract.ts` fails `tsc`
  if the editor's type stops being assignable to the generated one. A v31
  fixture is tested for byte-equivalent round trips in Rust.

## Consequences

- For now the web keeps its own hand-written types, checked against the
  generated ones. Switching web to the generated types comes with the
  save-to-server work.
- Editor document version bumps need a matching crate change and a bump of
  `SUPPORTED_DOCUMENT_VERSION`. Newer documents are rejected (422), not
  truncated.
