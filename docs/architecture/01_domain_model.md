# 01 — Domain model

## Identifiers (`hornbill-core`)

`UserId`, `ProjectId`, `AssetId`, `JobId` are newtypes over UUIDv7: time-ordered,
generated in Rust (`::generate()`), serialized as bare UUID strings. Distinct
types mean a `ProjectId` can never be passed where an `AssetId` is expected.

## Roles and jobs

| `WorkerRole` | Binary | Job kinds |
|---|---|---|
| `server` | `hornbill-server` | none (enqueues) |
| `media` | `hornbill-media` | `media.probe`, `media.proxy`, `media.thumbnail` |
| `render` | `hornbill-render` | `render.export` |
| `ml` | Python image | `ml.transcribe` |

`JobKind::as_str()` is the stable dotted name stored in `jobs.kind`. Typed
payloads live in `hornbill_core::payloads`, implementing `JobPayload` (which ties
a payload type to its kind). Payloads must stay backwards compatible: add fields
with `#[serde(default)]`.

## The project document (`hornbill-timeline`)

The editor saves a JSON document: the web's `SerializedProject`, currently
**version 31**. `hornbill-timeline` is its Rust model and the single source for
every other language (TS and Dart types are generated through the OpenAPI spec).

```text
ProjectDocument
├── metadata { id, name, thumbnail?, duration, createdAt, updatedAt }
├── settings { fps, canvasSize, canvasSizeMode?, background, ... }
├── currentSceneId
├── version            ← editor document version
├── timelineViewState?
└── scenes[]
    └── Scene { id, name, isMain, bookmarks[], tracks }
        └── SceneTracks { main: Track(video), overlay: Track[], audio: Track[] }
            └── Track { id, name, type, muted?, hidden?, elements[] }
                └── TimelineElement (tagged by "type")
                    video | image | text | sticker | graphic | effect | audio
```

**Units.** Time is `MediaTime`: integer ticks, 120 000 per second, from
`rust/crates/time` (the same type the WASM editor uses). Frame rates are
rationals (`30000/1001`).

**Lossless by design.**

- Deep editor internals the server does not interpret (keyframe `animations`,
  `masks`) are opaque JSON.
- Every struct keeps unknown keys in `extra` and writes them back. A newer
  editor's fields survive a save through an older server.
- `field?: T | null` keeps "absent" and `null` distinct.

**Validation** (`ProjectDocument::validate`) enforces the editor's invariants and
returns every issue with a JSON-pointer path:

- exactly one main scene, and `currentSceneId` exists
- the main track is a video track
- elements sit on compatible track types (video ← video/image, text ← text,
  audio ← audio, graphic ← sticker/graphic, effect ← effect)
- unique ids; non-negative times and trims; audio `sourceType` matches its field
- `version ≤ SUPPORTED_DOCUMENT_VERSION` (newer documents are rejected, not
  truncated)

**Keeping web and server in sync.** `web/src/services/storage/server-document-contract.ts`
fails `tsc` if `SerializedProject` stops being assignable to the generated
`ProjectDocument`. When the editor bumps its project version:

1. update `crates/hornbill-timeline` (and its fixture)
2. bump `SUPPORTED_DOCUMENT_VERSION`
3. run `open-api/bin/generate.sh`
