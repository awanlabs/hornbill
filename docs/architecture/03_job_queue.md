# 03 — Job queue

A small queue on Postgres: no Redis, no broker. The implementation is
`crates/hornbill-queue`; this page is also the contract for non-Rust workers
(the Python ml worker).

## Lifecycle

```mermaid
stateDiagram-v2
    [*] --> queued: enqueue (in caller's tx)
    queued --> running: claim (SKIP LOCKED, attempts+1, lease)
    running --> succeeded: complete
    running --> queued: fail (retryable, attempts left) → run_after += 2^attempts s
    running --> failed: fail (permanent, or out of attempts)
    running --> queued: lease expired (reaper), attempts left
    running --> failed: lease expired, out of attempts
    queued --> cancelled: cancel (later)
```

## Guarantees

- **Atomic enqueue.** `enqueue(&mut tx, ...)` joins the caller's transaction:
  an asset row and its probe job commit or roll back together.
- **No double processing.** `FOR UPDATE SKIP LOCKED` hands each job to exactly
  one claimer without blocking the others. Covered by a test with 8 concurrent
  claimers.
- **Crash recovery.** A claim leases the job until `locked_until`. Running
  workers extend it (heartbeat every 20 s, lease 60 s). Any worker's reaper
  returns expired jobs to `queued`. A worker that lost its lease cannot complete
  the job: every update is guarded by `locked_by`.
- **Retries.** Errors are either *retryable* (infrastructure: timeout, GPU OOM)
  or *permanent* (bad input: corrupt file, unsupported codec, invalid payload).
  Permanent errors fail immediately. Retryable ones back off `2^attempts`
  seconds (capped at 1 h) up to `max_attempts` (default 5). This mirrors the
  client fallback policy: never retry or fall back on input errors.
- **Wake-up.** A trigger sends `NOTIFY hornbill_jobs, '<kind>'` on insert and on
  re-queue. Workers `LISTEN` and also poll every 5 s as a fallback.

## SQL contract (for non-Rust workers)

Claim the next job of your kinds, leasing it for `lease_secs`:

```sql
UPDATE jobs
SET status = 'running', attempts = attempts + 1, locked_by = $worker_id,
    locked_until = now() + make_interval(secs => $lease_secs),
    progress = NULL, updated_at = now()
WHERE id = (
    SELECT id FROM jobs
    WHERE status = 'queued' AND kind = ANY($kinds) AND run_after <= now()
      AND attempts < max_attempts
    ORDER BY priority DESC, run_after
    LIMIT 1
    FOR UPDATE SKIP LOCKED
)
RETURNING id, kind, payload, attempts, max_attempts;
```

Heartbeat (stop working if it updates 0 rows):

```sql
UPDATE jobs SET locked_until = now() + make_interval(secs => $lease_secs), updated_at = now()
WHERE id = $id AND locked_by = $worker_id AND status = 'running';
```

Progress, complete, fail:

```sql
UPDATE jobs SET progress = $p, updated_at = now()
WHERE id = $id AND locked_by = $worker_id AND status = 'running';

UPDATE jobs SET status = 'succeeded', progress = 1, error = NULL,
       locked_by = NULL, locked_until = NULL, updated_at = now()
WHERE id = $id AND locked_by = $worker_id AND status = 'running';

UPDATE jobs
SET status = CASE WHEN $retryable AND attempts < max_attempts THEN 'queued'::job_status ELSE 'failed'::job_status END,
    run_after = CASE WHEN $retryable AND attempts < max_attempts
                     THEN now() + make_interval(secs => LEAST(power(2, attempts), 3600)) ELSE run_after END,
    error = $error, locked_by = NULL, locked_until = NULL, updated_at = now()
WHERE id = $id AND locked_by = $worker_id AND status = 'running';
```

The authoritative versions are in `crates/hornbill-queue/src/ops.rs`; keep this
page in sync when they change.

## Media jobs and priorities

The completing upload enqueues `media.probe`. On success, the probe marks the
asset ready and enqueues follow-ups for its kind in the same transaction.
`JobKind::default_priority` keeps quick jobs ahead of long transcodes on a
single worker.

| Kind | Priority | For | Output |
|---|---|---|---|
| `media.probe` | 10 | every asset | metadata on `assets`; asset `ready` (or `failed` for corrupt files) |
| `media.thumbnail` | 5 | video, image | `derived/{asset}/thumbnail.jpg` |
| `media.waveform` | 3 | video with audio, audio | `derived/{asset}/waveform.json` |
| `media.proxy` | 0 | video | `derived/{asset}/proxy-720.mp4` |

## Writing a Rust handler

```rust
pub struct ProbeHandler { pub storage: LocalFs }

impl JobHandler for ProbeHandler {
    type Payload = hornbill_core::payloads::MediaProbe; // kind comes from the payload

    async fn handle(&self, ctx: &JobContext, payload: MediaProbe) -> Result<(), JobError> {
        ctx.progress(0.5).await;
        run_ffprobe(&payload).await.map_err(JobError::retryable)?;
        Ok(())
    }
}

Worker::new(pool, worker_id).register(ProbeHandler { storage }).run(shutdown).await?;
```

Long handlers should check `ctx.cancellation()`, which fires on shutdown or a
lost lease.

## Later

- **GPU concurrency.** The ml and render workers share one GTX 1060. Add a
  `concurrency_key` (e.g. `gpu`) and claim only when no other job with that key
  is running, or take a Postgres advisory lock around GPU work.
- **Cancellation.** `cancelled` exists in the enum; an API endpoint and a
  handler-side check come with exports.
- **Retention.** Prune `succeeded` jobs after N days.
