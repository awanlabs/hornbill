# 04 — API contract

## Code-first OpenAPI

```mermaid
flowchart LR
    rs["server/src/routes/*.rs<br/>#[utoipa::path] + ToSchema DTOs<br/>hornbill-timeline types"] -->|cargo run --bin openapi| spec["open-api/hornbill-openapi.json<br/>(committed)"]
    spec -->|openapi-typescript| ts["@hornbill/sdk<br/>schema.d.ts + openapi-fetch"]
    spec -.->|openapi-generator, later| dart["Dart SDK (mobile)"]
    ts --> web["web/"]
```

- The Rust code is the source of truth. Never edit the JSON or `schema.d.ts` by hand.
- `open-api/bin/generate.sh` regenerates both. CI reruns it and fails if the
  committed files differ.
- The running server also serves the spec at `/api/openapi.json` and an
  interactive reference at `/api/docs` (Scalar).

## Using the SDK

```ts
import { createHornbillClient } from "@hornbill/sdk";

const api = createHornbillClient({ baseUrl: "http://localhost:3283" });
const { data, error, response } = await api.PUT("/api/projects/{id}/document", {
	params: { path: { id } },
	body: { baseVersion, document },
});
if (response.status === 409) {
	// error.currentVersion: reload, merge or ask the user, retry
}
```

Paths, bodies and responses are fully typed from the spec.

## Errors

Every error is `application/problem+json`:

```json
{
  "type": "about:blank",
  "title": "Unprocessable Entity",
  "status": 422,
  "detail": "the project document is invalid",
  "code": "unprocessable",
  "issues": [{ "path": "/currentSceneId", "message": "does not match any scene id" }]
}
```

| Status | `code` | Meaning | Client should |
|---|---|---|---|
| 400 | `bad_request` | Malformed JSON or path | fix the request |
| 401 | `unauthorized` | Not authenticated | log in |
| 404 | `not_found` | No such resource (or not yours) | — |
| 409 | `version_conflict` | Stale `baseVersion`; body has `currentVersion` | reload and retry |
| 422 | `unprocessable` | Valid JSON, invalid content; body has `issues` | show the issues |
| 500 | `internal` | Server bug (details only in server logs) | retry once, then report |
| 503 | `unavailable` | Database down or saturated | fall back to in-browser processing |

**The 4xx/5xx split is load-bearing.** The client's fallback policy (server GPU
vs browser) falls back only on infrastructure errors (5xx, timeouts, server
unreachable) and never on input errors. Bad input must never surface as a 5xx.

## Health and capability

`GET /api/health` is public. It returns 200 with `status: "ok"`, or 503 with
`status: "degraded"`, plus `database`, `queue.depth` and `gpu`. Clients call it
*before* starting an export or transcription to choose the server or browser
path up front ([06 Client fallback](06_client_fallback.md)).

| `gpu` | Meaning |
|---|---|
| `unknown` | no render worker running: server export unavailable |
| `available` | a GPU with working NVENC has a free slot |
| `busy` | every GPU slot is in use; new GPU jobs wait |
| `unavailable` | render workers run without a usable GPU (CPU encoding) |

`transcription` reports server speech-to-text: live ml workers, `available`,
the default backend, each backend (available, device, word timestamps,
experimental) and the models.

`render` adds detail: live workers, the engines and encoders they can run, and
each GPU (name, memory, NVENC, slot, running/limit). It's `null` when the
database is down.

## Endpoints (v0)

| Method | Path | Notes |
|---|---|---|
| GET | `/api/health` | public |
| GET | `/api/projects` | yours, newest first; includes `thumbnail` |
| POST | `/api/projects` | `{ id?, name, document? }` → 201. `id` is any UUID (generated if omitted; 409 `already_exists` if taken). With `document`, it is saved as version 1 |
| GET | `/api/projects/{id}` | `{ project, document \| null }` |
| PUT | `/api/projects/{id}/document` | `{ baseVersion, document }` → `{ version }`; 409 / 422 |
| DELETE | `/api/projects/{id}` | 204; 404 if not yours or missing |
| GET | `/api/projects/{id}/media` | the project's media: `[{ mediaId, asset, files }]` |
| PUT | `/api/projects/{id}/media/{mediaId}` | `{ assetId }`: link the editor's media id to your asset (idempotent) |
| DELETE | `/api/projects/{id}/media/{mediaId}` | unlink; the asset stays in your library |
| OPTIONS | `/api/uploads` | tus capabilities (`Tus-Version`, `Tus-Extension`, `Tus-Max-Size`) |
| POST | `/api/uploads` | start a tus upload: `Upload-Length`, `Upload-Metadata` (`filename`, `filetype`) → 201, `Location: uploads/{id}` |
| HEAD | `/api/uploads/{id}` | `Upload-Offset` to resume from; `Hornbill-Asset-Id` once finished |
| PATCH | `/api/uploads/{id}` | append bytes at `Upload-Offset`; the completing request returns `Hornbill-Asset-Id` |
| DELETE | `/api/uploads/{id}` | cancel an upload |
| GET | `/api/assets` | your uploaded media, newest first |
| GET | `/api/assets/{id}` | metadata + derived files |
| GET | `/api/assets/{id}/original` | the file; supports `Range` |
| GET | `/api/assets/{id}/files/{kind}` | derived file (`proxy`, `thumbnail`, `waveform`); `Range`; 404 until produced |
| DELETE | `/api/assets/{id}` | removes the asset and its bytes |
| POST | `/api/projects/{id}/exports` | `{ preset?, engine?, encoder? }` → 201. Snapshots the latest saved document; 422 if nothing is saved yet or the preset is invalid. Omitted engine/encoder = the render worker's default |
| GET | `/api/exports?projectId=` | your exports, newest first (100) |
| GET | `/api/exports/{id}` | status (`queued`, `rendering`, `ready`, `failed`, `cancelled`), progress, engine/encoder used, error |
| POST | `/api/exports/{id}/cancel` | stops a queued or rendering export; 409 if finished |
| GET | `/api/exports/{id}/file` | the MP4; `Range`; 409 until `ready` |
| DELETE | `/api/exports/{id}` | cancels if active, deletes the row and file |
| POST | `/api/transcriptions?model=&backend=&language=&wordTimestamps=&projectId=` | body: 16 kHz PCM WAV (`audio/wav`, ≤ 512 MB / 4 h) → 201. Validated (header, rate, length) before queueing; omitted backend = the ML service default |
| GET | `/api/transcriptions?projectId=` | yours, newest first (100; without segments) |
| GET | `/api/transcriptions/{id}` | status (`queued`, `running`, `ready`, `failed`, `cancelled`), progress, backend used, language, `segments` when ready |
| POST | `/api/transcriptions/{id}/cancel` | 409 if finished |
| DELETE | `/api/transcriptions/{id}` | cancels if active, removes the row and its audio |

Uploads use the [tus 1.0.0](https://tus.io/protocols/resumable-upload)
protocol ([ADR-008](../decisions/ADR-008-tus-uploads.md)), so use a tus client
(`tus-js-client`, Uppy, TUSKit) with endpoint `…/api/uploads`, a chunk size of
about 50 MB, and `metadata: { filename, filetype }`. Every tus response carries
`Tus-Resumable: 1.0.0`.

`document.metadata.id` must equal the project id, so documents cannot be moved
between projects by editing JSON. Clients may choose ids so the editor keeps the
UUIDs it already uses locally.

## Web client

The editor persists projects through a `ProjectStore`
(`web/src/services/projects/`), chosen once at build time:

| `NEXT_PUBLIC_HORNBILL_BROWSER_ONLY` | Store | Projects live in |
|---|---|---|
| unset (default) | `ServerProjectStore` | the server; the browser calls `/hornbill-api/*`, which a Next.js route handler proxies to `HORNBILL_API_URL` (runtime, default `http://localhost:3283`; same origin, no CORS) |
| `true` | `LocalProjectStore` | the browser (IndexedDB), no accounts |

**Importing browser projects.** In server mode the editor never touches the
browser's project list, so anything left in it was made in browser-only mode.
The projects page offers to import those (`services/projects/import.ts`):
each is created on the server with its own id and document, its media is
queued for upload (and resumes when the project is next opened), and the
browser entry is removed only after the server accepted it. A 409 means it's
already there, so it's skipped. Browser storage is per origin, so only
projects made on the same address can be imported.

The server store remembers the version it last loaded or saved per project and
sends it as `baseVersion`. On save errors, `ProjectManager` does one of three
things:

- **409:** pauses autosave and asks the user to *Reload* or *Keep mine*
  (`overwriteProject`, which saves on the server's current version).
- **Network error or 5xx:** keeps the changes in memory, shows one toast, and
  retries every 5 s.
- **Other 4xx:** shows the server's message.

### Media in server mode

`MediaAsset.file` stays a local `File` (preview, export, audio and
transcription all read it through mediabunny's `BlobSource`). What changes is
where it comes from: `services/media-sync/`.

- **Import:** the clip is usable immediately (local file, cached in OPFS).
  `MediaSync` uploads it in the background over tus (50 MB chunks,
  resumable), links it to the project (`PUT …/media/{mediaId}`), then polls the
  asset until it is `ready`. The assets panel shows *Uploading %*,
  *Processing* or *Upload failed (Retry)*.
- **Open:** `hydrateProjectMedia` lists the project's server media. Clips
  already in this browser use the local file; others are downloaded (the
  **proxy** for video, the original for images and audio) and cached in OPFS
  with `quality: "proxy" | "original"`. Local media the server lacks is
  queued for upload.
- **Remove / undo:** removal unlinks on the server; undo relinks using the
  known asset id (no re-upload).
- **Export:** proxy-quality clips are swapped for their originals first
  (`ensureOriginals`). If that download fails, the export fails with a clear
  error.

## Auth

Local accounts, Immich style ([ADR-010](../decisions/ADR-010-local-accounts.md)).
Handlers take `CurrentUser` (anyone signed in) or `AdminUser` (403 for
others). How a request is authenticated is decided in `server/src/auth/` only:

1. `HORNBILL_AUTH_MODE=dev`: the dev user (an admin), no credentials needed
2. `x-api-key: hbk_…`: an API key (a wrong key is 401, never a fall-through)
3. `x-render-token: hbr_…`: the chrome render engine's headless browser,
   acting as the export's owner, **GET/HEAD only**, valid while the export
   renders ([ADR-013](../decisions/ADR-013-render-engines.md))
4. `hornbill_session` cookie: a browser session

| `HORNBILL_AUTH_MODE` | Behaviour |
|---|---|
| `local` (default) | Accounts with passwords, sessions and API keys |
| `dev` | Every request is the local dev user. Never expose. |

| Endpoint | Who | Notes |
|---|---|---|
| `GET /api/auth/status` | anyone | `{ mode, setupRequired, user }`; never 401 |
| `POST /api/auth/setup` | first visitor | creates the admin and signs in; 409 afterwards |
| `POST /api/auth/login` | anyone | 401 with one message for every failure; 429 + `Retry-After` |
| `POST /api/auth/logout` | anyone | deletes the session, clears the cookie |
| `GET /api/auth/me` | signed in | |
| `POST /api/auth/password` | signed in | needs the current password; signs out other sessions |
| `GET/POST /api/api-keys`, `DELETE /api/api-keys/{id}` | signed in | the secret is returned once |
| `GET/POST /api/admin/users`, `PATCH/DELETE /api/admin/users/{id}` | admin | can't disable, demote or delete yourself; at least one active admin |

Config:

| Variable | Default | Meaning |
|---|---|---|
| `HORNBILL_PUBLIC_URL` | unset | Origin of the web app. When set, cookie-authenticated writes must send a matching `Origin` (CSRF). Set it for any exposed server. |
| `HORNBILL_COOKIE_SECURE` | `true` | Mark the cookie `Secure`. Set `false` only for plain HTTP other than localhost (Safari won't keep Secure cookies on `http://localhost`). |

In the OpenAPI spec every operation requires the `session` or `apiKey` scheme
unless it declares `security(())` (health, tus OPTIONS, the public auth
endpoints).

## Adding an endpoint

See [CONTRIBUTING](../../.github/CONTRIBUTING.md#adding-an-api-endpoint).
