# 00 — System overview

Hornbill is a self-hosted video editor. The **server is the source of truth**
and every client (web today, mobile later) is a thin client of one API, the
same model as Immich.

## Runtime

```mermaid
flowchart TB
    subgraph clients["Clients (generated SDKs)"]
        web["web/ — Next.js editor<br/>@hornbill/sdk + hornbill-wasm"]
        mobile["mobile/ (later)<br/>Dart SDK"]
    end

    subgraph image["hornbill image — HORNBILL_ROLE picks the binary"]
        api["hornbill-server<br/>axum + utoipa · :3283"]
        media["hornbill-media<br/>CPU: probe, proxies"]
        render["hornbill-render<br/>GPU export (later)"]
    end

    ml["ml worker — Python image (later)<br/>faster-whisper, GPU"]

    pg[("PostgreSQL · db hornbill<br/>tables + jobs queue")]
    fs[("Storage root<br/>PVC → S3 later")]

    web -- "REST /api/*" --> api
    mobile -- "REST /api/*" --> api
    api -- "CRUD + enqueue (same tx)" --> pg
    api --> fs
    media -- "claim · heartbeat · complete" --> pg
    render -- "claim · complete" --> pg
    ml -- "same SQL" --> pg
    media --> fs
    render --> fs
    ml --> fs
    pg -. "NOTIFY hornbill_jobs" .-> media & render & ml
```

The web app still carries OpenCut's Next.js API routes and better-auth tables;
these live in a separate `hornbill_web` database until server-side OIDC
replaces them ([ADR-007](../decisions/ADR-007-separate-web-database.md)).

## Code

```mermaid
flowchart LR
    subgraph bins["Binaries"]
        server["server/<br/>hornbill-server · openapi"]
        wmedia["workers/media"]
        wrender["workers/render"]
    end

    subgraph io["crates/ — I/O"]
        db["hornbill-db"]
        queue["hornbill-queue"]
        storage["hornbill-storage"]
        config["hornbill-config"]
    end

    subgraph pure["crates/ — pure"]
        timeline["hornbill-timeline"]
        core["hornbill-core"]
    end

    subgraph fork["rust/ — forked from OpenCut"]
        time["hornbill-time"]
        comp["compositor · gpu · effects · masks"]
        wasm["hornbill-wasm"]
    end

    subgraph contract["open-api/"]
        spec["hornbill-openapi.json"]
        sdk["@hornbill/sdk"]
    end

    server --> db & queue & storage & config & timeline & core
    wmedia --> db & queue & storage & config & core
    wrender --> db & queue & config & core
    db --> core
    queue --> core
    storage --> core
    timeline --> time
    wasm --> time & comp
    wrender -. "phase 2" .-> comp
    server -- "bin openapi" --> spec --> sdk
```

Rules:

- **Dependencies point down.** Binaries → I/O crates → pure crates. Workers
  never depend on `server`.
- **Pure crates stay pure.** `hornbill-core` and `hornbill-timeline` have no
  tokio, no sqlx, no filesystem.
- **One place per rule.** Anything the API and a worker both need (job
  payloads, storage paths, the document model) lives in `crates/`.
- **One time model.** `hornbill-timeline` reuses `MediaTime`/`FrameRate` from
  `rust/crates/time`, the crate the browser runs as WASM.

## Repository map

| Path | Purpose |
|---|---|
| `server/` | HTTP API; owns migrations at startup; source of the OpenAPI spec |
| `workers/{media,render,ml}` | Job processors per role |
| `crates/` | Shared backend crates (see above) |
| `rust/` | OpenCut-derived compositor crates + WASM bindings |
| `web/` | Next.js editor (OpenCut fork) |
| `open-api/` | Generated spec and SDKs; `bin/generate.sh` |
| `deploy/` | Dockerfile, compose; k8s manifests later |
| `docs/` | This documentation |

## Request lifecycle (save a project)

```mermaid
sequenceDiagram
    participant C as web (@hornbill/sdk)
    participant A as hornbill-server
    participant P as Postgres

    C->>A: PUT /api/projects/{id}/document {baseVersion, document}
    A->>A: parse ProjectDocument, validate()
    A->>P: BEGIN; UPDATE projects SET version = version + 1 WHERE id AND owner AND version = baseVersion
    alt no row updated
        A-->>C: 409 version_conflict {currentVersion}
    else updated
        A->>P: INSERT project_revisions; COMMIT
        A-->>C: 200 {version}
    end
```

Next: [01 Domain model](01_domain_model.md) · [02 Data layer](02_data_layer.md) ·
[03 Job queue](03_job_queue.md) · [04 API contract](04_api_contract.md) ·
[05 Storage](05_storage.md)
