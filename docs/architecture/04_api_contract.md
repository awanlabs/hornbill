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
path up front ([06 Client fallback](06_client_fallback.md)). `gpu` reports
`unknown` until GPU workers register their capacity.

## Endpoints (v0)

| Method | Path | Notes |
|---|---|---|
| GET | `/api/health` | public |
| GET | `/api/projects` | yours, newest first |
| POST | `/api/projects` | `{ name }` → 201, version 0, no document |
| GET | `/api/projects/{id}` | `{ project, document \| null }` |
| PUT | `/api/projects/{id}/document` | `{ baseVersion, document }` → `{ version }`; 409 / 422 |

`document.metadata.id` must equal the project id. The server keeps project ids;
documents cannot be moved between projects by editing JSON.

## Auth

Handlers take a `CurrentUser` extractor; the resolution strategy lives in
`server/src/auth.rs` only.

| `HORNBILL_AUTH_MODE` | Behaviour |
|---|---|
| `none` (default) | Authenticated endpoints return 401 |
| `dev` | Every request is the local dev user. Never expose. |
| *(later)* `oidc` | OIDC sessions + API keys |

## Adding an endpoint

See [CONTRIBUTING](../../.github/CONTRIBUTING.md#adding-an-api-endpoint).
