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

Claim the next job of your kinds, leasing it for `lease_secs`. `$keys` and
`$slots` are parallel arrays of the concurrency slots you hold (see
[Concurrency slots](#concurrency-slots-gpu)): an ML worker on the GPU node
passes `keys = {gpu}`, `slots = {gpu:<node name>}`. Run it in a transaction
that first takes `pg_advisory_xact_lock(hashtext('hornbill.slot:' || slot))`
for each slot, in sorted order:

```sql
UPDATE jobs
SET status = 'running', attempts = attempts + 1, locked_by = $worker_id,
    locked_until = now() + make_interval(secs => $lease_secs),
    progress = NULL, updated_at = now(),
    concurrency_slot = CASE WHEN jobs.concurrency_key IS NULL THEN NULL
        ELSE ($slots::text[])[array_position($keys::text[], jobs.concurrency_key)] END
WHERE id = (
    SELECT j.id FROM jobs j
    WHERE j.status = 'queued' AND j.kind = ANY($kinds) AND j.run_after <= now()
      AND j.attempts < j.max_attempts
      AND (j.concurrency_key IS NULL OR (
            j.concurrency_key = ANY($keys::text[])
            AND (SELECT count(*) FROM jobs r WHERE r.status = 'running'
                 AND r.concurrency_slot = ($slots::text[])[array_position($keys::text[], j.concurrency_key)])
              < COALESCE((SELECT l.max_running FROM concurrency_limits l
                 WHERE l.slot = ($slots::text[])[array_position($keys::text[], j.concurrency_key)]), 1)))
    ORDER BY j.priority DESC, j.run_after
    LIMIT 1
    FOR UPDATE SKIP LOCKED
)
RETURNING id, kind, payload, attempts, max_attempts;
```

The Rust implementation is `hornbill_queue::claim`; keep the two in step.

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

## Concurrency slots (GPU)

The GTX 1060 (3 GB, time-sliced, no memory isolation) can't run two GPU jobs
at once: they'd share 3 GB and run out of memory
([ADR-012](../decisions/ADR-012-queue-concurrency-slots.md)).

- A job may carry a **concurrency key**: `JobKind::concurrency_key()` gives
  `gpu` for `render.export` and `ml.transcribe`, and `EnqueueOptions::for_kind`
  sets it.
- A worker holds **slots**: `Worker::with_slot(ConcurrencySlot::new("gpu",
  "gpu:<node>"))`. Workers on the same machine use the same slot name, so the
  render and ML workers share it. Each node's GPU has its own slot.
- Claiming a keyed job needs a slot for that key with room: fewer running jobs
  in the slot than `concurrency_limits.max_running` (1 when there's no row).
  The slot is written to `jobs.concurrency_slot`.
- Claims for a slot are serialised with an advisory transaction lock (tested
  with 8 workers racing for one slot: exactly one wins). The slot frees when
  the job completes, fails, is cancelled, or its lease expires.
- Jobs without a key are unaffected, and a busy GPU never blocks CPU jobs.

Workers also report capabilities to `workers` (`Worker::with_capabilities`,
refreshed every heartbeat interval, removed on clean shutdown).
`/api/health` reads it together with slot usage.

**Cancellation:** `hornbill_queue::cancel` sets a queued or running job to
`cancelled`. A running worker's next heartbeat then fails, which cancels the
handler through `ctx.cancellation()`.

## Later
- **Retention.** Prune `succeeded` jobs after N days.
