# ADR-003: Own job queue on Postgres (FOR UPDATE SKIP LOCKED)

- **Status:** Accepted (2026-12-05)

## Context

Uploads trigger probes and proxies; exports and captions run on a GPU worker.
We need durable jobs, retries, crash recovery, and atomic "insert row + enqueue".
Postgres is already required. Candidates: Redis-based queues, `apalis` (Rust,
pre-1.0, own schema), or a small queue of our own.

## Decision

A small queue in `crates/hornbill-queue`: one `jobs` table, claims with
`FOR UPDATE SKIP LOCKED`, leases with heartbeats, a reaper, exponential backoff,
and `LISTEN/NOTIFY` wake-ups with polling as a fallback.

## Consequences

- No extra infrastructure; enqueue joins the caller's transaction.
- The SQL is short and documented (`docs/architecture/03_job_queue.md`), so the
  Python ml worker uses the same queue without a client library.
- We own around 400 lines of queue code and its tests, including concurrency
  tests.
- Throughput is bounded by Postgres, which is ample for a homelab (thousands of
  jobs per hour, not millions).
