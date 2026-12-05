# 02 — Data layer

Postgres is the only stateful service besides the storage root. The API server
runs migrations on startup (`hornbill_db::migrate`), as Immich does.

## Schema

Migrations so far:
- `0001_init.sql`: users, projects, revisions, jobs
- `0002_project_thumbnail.sql`
- `0003_assets.sql`: assets, asset_files, uploads

The remaining tables arrive in their roadmap step.

```mermaid
erDiagram
    users ||--o{ projects : owns
    users ||--o{ project_revisions : authors
    projects ||--o{ project_revisions : has
    users ||--o{ assets : owns
    users ||--o{ uploads : starts
    uploads |o--o| assets : becomes
    assets ||--o{ asset_files : derivatives
    assets ||--o{ captions : "later"
    projects ||--o{ exports : "later"
    assets |o--o{ projects : cover
    users ||--o{ api_keys : "later"

    users {
        uuid id PK
        text email UK
        text oidc_sub UK "nullable"
        text display_name
        timestamptz created_at
        timestamptz updated_at
    }
    projects {
        uuid id PK
        uuid owner_id FK "users ON DELETE CASCADE"
        text name "from document.metadata.name"
        int version "optimistic lock; 0 = no document yet"
        int fps_num "nullable until first save"
        int fps_den
        int canvas_width
        int canvas_height
        bigint duration_ticks
        text thumbnail "data URL, from the document (0002)"
        uuid cover_asset_id "FK added with assets"
        timestamptz created_at
        timestamptz updated_at
    }
    project_revisions {
        uuid project_id PK,FK
        int version PK
        jsonb document "ProjectDocument"
        uuid author_id FK
        timestamptz created_at
    }
    jobs {
        uuid id PK
        text kind "media.probe, ml.transcribe, ..."
        jsonb payload
        job_status status "queued|running|succeeded|failed|cancelled"
        int priority
        int attempts
        int max_attempts
        timestamptz run_after
        text locked_by
        timestamptz locked_until "lease"
        real progress "0..1"
        text error
        timestamptz created_at
        timestamptz updated_at
    }
    assets {
        uuid id PK
        uuid owner_id FK
        text checksum "sha256; UNIQUE(owner_id, checksum)"
        text original_path "relative"
        text original_filename
        text mime
        asset_kind kind "video|image|audio"
        bigint size_bytes
        asset_status status "processing|ready|failed"
        text error
        bigint duration_ms "from probe"
        int width
        int height
        int fps_num
        int fps_den
        text codec
        bool has_audio
    }
    asset_files {
        uuid asset_id PK,FK
        text kind PK "proxy|thumbnail|waveform|filmstrip"
        text path "relative"
        text mime
        bigint size_bytes
    }
    uploads {
        uuid id PK
        uuid owner_id FK
        bigint length
        bigint received_bytes
        text filename
        text mime
        uuid asset_id FK "set when finished"
        timestamptz expires_at
    }
    captions {
        uuid id PK
        uuid asset_id FK
        text model
        text language
        jsonb segments
    }
    exports {
        uuid id PK
        uuid project_id FK
        int revision
        text preset
        text output_path
        uuid job_id FK
    }
    api_keys {
        uuid id PK
        uuid user_id FK
        text name
        text key_hash
    }
```

**Changes from the first plan:** `projects.aspect` became `canvas_width` and
`canvas_height` (exact, and the aspect ratio can be derived), and
`duration_ticks` was added for listings. The listing columns are denormalised
from the document on every save.

## Conventions

- **IDs.** UUIDv7 from the application, never `gen_random_uuid()`.
- **Time.** `timestamptz` everywhere; `updated_at` is set explicitly by queries.
- **Paths.** Relative to the storage root, never absolute ([05](05_storage.md)).
- **Documents.** `project_revisions` is append-only; the newest is current. The
  editor autosaves shortly after every change, so each save also prunes
  revisions beyond the latest 50 (`REVISIONS_TO_KEEP`).
- **Optimistic locking.** `UPDATE projects ... WHERE version = $base` and
  `INSERT project_revisions` run in one transaction. A mismatch returns 409 with
  `currentVersion`. CRDTs are out of scope unless real-time collaboration
  becomes a goal.
- **Ownership.** Every project query filters by `owner_id`. Another user's
  project is a 404, not a 403, so ids do not leak.

## Repositories

`hornbill-db` exposes plain async functions taking `impl PgExecutor` (a pool or a
transaction connection), so the caller owns the transaction boundary:

```rust
let mut tx = state.db.begin().await?;
let outcome = projects::save_document(&mut tx, user, id, base, &doc, &summary).await?;
tx.commit().await?;
```

Queries use `sqlx::query!` and are checked at compile time. By default
(`.cargo/config.toml` sets `SQLX_OFFLINE=true`) they are checked against the
committed `.sqlx/` cache, so building never needs a database. Set
`SQLX_OFFLINE=false` to check against `DATABASE_URL` instead. After changing SQL,
refresh the cache (this always talks to the database):

```bash
cargo sqlx prepare --workspace -- --all-targets
```

## Databases

| Database | Owner | Contents |
|---|---|---|
| `hornbill` | `hornbill-server` (sqlx migrations) | everything above |
| `hornbill_web` | web (drizzle) | OpenCut's legacy better-auth tables and feedback; removed when OIDC lands |
