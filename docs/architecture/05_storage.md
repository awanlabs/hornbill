# 05 — Storage

Bytes live under a **storage root** (`HORNBILL_STORAGE_ROOT`, `/data` in the
image): a Kubernetes PVC today, S3-compatible object storage later. Postgres
stores only **relative** paths, so moving the root, or swapping the backend, is
a config change rather than a data migration. This is the same model as Immich's
`UPLOAD_LOCATION`.

## Layout

```text
<root>/
  uploads/{upload_id}                                 resumable uploads in progress (staged)
  library/{owner}/{checksum[0:2]}/{checksum}.{ext}   originals, content-addressed (sha256)
  derived/{asset}/proxy-720.mp4                       edit proxy (≤720p H.264, written by the media worker)
  derived/{asset}/thumbnail.jpg                       poster frame (≤360 px tall)
  derived/{asset}/waveform.json                       audio peaks (audiowaveform JSON)
  exports/{project}/{revision}-{preset}.mp4           renders (planned)
```

- **Content addressing.** The path of an original is a function of its owner and
  sha256, so the same file uploaded twice by one user is stored once. The
  `assets` table enforces `UNIQUE (owner_id, checksum)`.
- **Sharding** by the first two hex characters keeps directories small.

## API (`hornbill-storage`)

| Item | What |
|---|---|
| `RelPath` | Validated relative path: no leading `/`, no `.`/`..`, no `\`, no empty segments. The only path type that goes in the database. |
| `Checksum` | 64 lowercase hex characters |
| `content_path(owner, checksum, ext)` | Builds the library path above |
| `trait Storage` | `write` (atomic: temp file, then rename), `read`, `exists`, `delete` (idempotent), `ingest` (move a finished local file into place) |
| `staging_path(id)`, `extension_for(filename, mime)` | Upload staging location; safe file extension for the library path |
| `LocalFs` | Filesystem implementation; `absolute(path)` for tools that need a real file (ffmpeg) |

## Uploads

Resumable uploads (tus, [ADR-008](../decisions/ADR-008-tus-uploads.md)) stage
bytes at `uploads/{id}` under the root, so finishing an upload is a rename on
the same filesystem. On completion the server:

1. takes the sha256 (computed while chunks arrived)
2. reuses the owner's existing asset if the checksum matches, deleting the
   staged copy
3. otherwise moves the file to `content_path(owner, sha, ext)`, then inserts the
   asset (`processing`) and enqueues `media.probe` in one transaction

## Later

- **S3.** An `ObjectStore` implementation of `Storage` (likely the `object_store`
  crate, Apache-2.0). Workers that need local files download to a scratch
  directory.
- **Presigned direct uploads** to object storage, once an S3 backend exists.
- **Large uploads** should not go through the Cloudflare tunnel; prefer
  Tailscale or direct LAN access.
