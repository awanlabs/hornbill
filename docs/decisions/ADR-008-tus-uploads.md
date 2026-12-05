# ADR-008: Resumable uploads with our own minimal tus server

- **Status:** Accepted (2026-12-05)

## Context

Uploads are mostly phone videos: often gigabytes, over Wi-Fi or mobile data
that drops. Public access goes through a Cloudflare Tunnel, which rejects
request bodies over 100 MB. A single POST of the whole file fails on both
counts.

[tus](https://tus.io) is the open protocol for resumable uploads, with mature
clients for the web (tus-js-client, Uppy), iOS (TUSKit) and Android. Rust tus
*server* crates are immature or unmaintained.

## Decision

Implement the server side of tus 1.0.0 ourselves in `server/src/routes/uploads.rs`:
core protocol plus the creation, termination and expiration extensions.

- Clients upload in chunks (about 50 MB, under the tunnel limit) and resume from
  `Upload-Offset` after a failure.
- Bytes are staged under the storage root (`uploads/{id}`). The sha256 is
  computed incrementally as chunks arrive (re-hashed from disk if the server
  restarted mid-upload).
- The request that completes an upload deduplicates by `(owner, sha256)`, moves
  the file to `library/{owner}/{sha[0:2]}/{sha}.{ext}`, and creates the asset and
  its `media.probe` job in one transaction. The asset id comes back in the
  `Hornbill-Asset-Id` header.
- `Location` is relative to the endpoint (`uploads/{id}`), so uploads work both
  directly and behind the web app's `/hornbill-api` proxy.
- Abandoned uploads expire 24 h after their last activity and are swept every
  10 minutes.

## Consequences

- About 400 lines of protocol code, covered by integration tests and an interop
  run with the official tus-js-client.
- PATCH requests for one upload are serialised with an in-process lock, which
  assumes a single API replica. Running several replicas needs a shared lock
  (e.g. a Postgres advisory lock) or sticky routing.
- Not supported: deferred length (`Upload-Defer-Length`), the concatenation
  extension, and client checksums (the server computes its own sha256).
