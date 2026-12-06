# Architecture Decision Records

Short records of decisions that shape the codebase. Add a new ADR rather than
editing an accepted one; mark the old one *Superseded by ADR-NNN*.

| ADR | Decision | Status |
|---|---|---|
| [001](ADR-001-rust-api-server.md) | API server in Rust (axum + sqlx) | Accepted |
| [002](ADR-002-code-first-openapi.md) | Code-first OpenAPI with utoipa | Accepted |
| [003](ADR-003-postgres-job-queue.md) | Own job queue on Postgres (SKIP LOCKED) | Accepted |
| [004](ADR-004-one-image-binary-per-role.md) | One image, one binary per role; ml separate | Accepted |
| [005](ADR-005-relative-content-addressed-storage.md) | Relative, content-addressed storage paths | Accepted |
| [006](ADR-006-timeline-single-source.md) | Timeline document modelled once, in Rust | Accepted |
| [007](ADR-007-separate-web-database.md) | Web legacy auth in a separate database | Superseded by 010 |
| [008](ADR-008-tus-uploads.md) | Resumable uploads with our own minimal tus server | Accepted |
| [009](ADR-009-ffmpeg-subprocess.md) | Media processing with the ffmpeg CLI as a subprocess | Accepted |
| [010](ADR-010-local-accounts.md) | Local accounts with server-side sessions and API keys | Accepted |
| [011](ADR-011-helm-and-ghcr.md) | Helm chart in the repo, images on GHCR, runtime-configured web image | Accepted |
| [012](ADR-012-queue-concurrency-slots.md) | Queue concurrency slots so GPU jobs run one at a time per machine | Accepted |
| [013](ADR-013-render-engines.md) | Selectable render engines; the chrome engine runs the editor in headless Chromium | Accepted |
| [014](ADR-014-machine-learning-service.md) | ML as an Immich-style HTTP service; faster-whisper (default) or ONNX backends | Accepted |

Template: Context → Decision → Consequences (+ Alternatives considered).
