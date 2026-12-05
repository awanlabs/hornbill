# 05 — Storage

Bytes live under a **storage root** (`HORNBILL_STORAGE_ROOT`, `/data` in the
image): a Kubernetes PVC today, S3-compatible object storage later. Postgres
stores only **relative** paths, so moving the root, or swapping the backend, is
a config change rather than a data migration. This is the same model as Immich's
`UPLOAD_LOCATION`.

## Layout

```text
<root>/
  library/{owner}/{checksum[0:2]}/{checksum}.{ext}   originals, content-addressed (sha256)
  derived/{asset}/proxy-720.mp4                       proxies, thumbnails, waveforms (planned)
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
| `trait Storage` | `write` (atomic: temp file, then rename), `read`, `exists`, `delete` (idempotent) |
| `LocalFs` | Filesystem implementation; `absolute(path)` for tools that need a real file (ffmpeg) |

## Later

- **S3.** An `ObjectStore` implementation of `Storage` (likely the `object_store`
  crate, Apache-2.0). Workers that need local files download to a scratch
  directory.
- **Resumable uploads.** tus endpoints write chunks to a staging area. On
  completion: hash, `content_path`, move into place, insert the asset row and
  enqueue `media.probe` in one transaction.
- **Large uploads** should not go through the Cloudflare tunnel; prefer
  Tailscale or direct LAN access.
