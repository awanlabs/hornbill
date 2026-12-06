use std::time::Duration;

use chrono::{DateTime, Utc};
use hornbill_core::payloads::JobPayload;
use hornbill_core::{JobId, JobKind, JobStatus};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgConnection, PgExecutor, PgPool};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum QueueError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error("could not serialize job payload: {0}")]
    Payload(#[from] serde_json::Error),
    #[error("stored job has unknown kind {0:?}")]
    UnknownKind(String),
}

/// Options for [`enqueue`]. `Default` is priority 0, 5 attempts, run now, no
/// concurrency key.
#[derive(Debug, Clone)]
pub struct EnqueueOptions {
    /// Higher runs first.
    pub priority: i32,
    pub max_attempts: i32,
    /// Do not run before this time (None = now).
    pub run_after: Option<DateTime<Utc>>,
    /// Resource the job occupies while running (e.g. `"gpu"`). Only workers
    /// holding a slot for this key claim it; see [`ConcurrencySlot`].
    pub concurrency_key: Option<String>,
}

impl Default for EnqueueOptions {
    fn default() -> Self {
        Self {
            priority: 0,
            max_attempts: 5,
            run_after: None,
            concurrency_key: None,
        }
    }
}

impl EnqueueOptions {
    /// Defaults with the kind's priority and concurrency key (see
    /// [`JobKind::default_priority`], [`JobKind::concurrency_key`]).
    #[must_use]
    pub fn for_kind(kind: JobKind) -> Self {
        Self {
            priority: kind.default_priority(),
            concurrency_key: kind.concurrency_key().map(str::to_owned),
            ..Self::default()
        }
    }
}

/// A worker's claim on a shared resource: jobs with concurrency key `key`
/// run in `slot` (e.g. key `"gpu"`, slot `"gpu:haziq-homelab"`), at most
/// `concurrency_limits.max_running` at a time (1 when unset), across every
/// worker on every host that uses the same slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConcurrencySlot {
    pub key: String,
    pub slot: String,
}

impl ConcurrencySlot {
    #[must_use]
    pub fn new(key: impl Into<String>, slot: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            slot: slot.into(),
        }
    }
}

/// A job a worker has claimed and now holds a lease on.
#[derive(Debug, Clone)]
pub struct ClaimedJob {
    pub id: JobId,
    pub kind: JobKind,
    pub payload: Value,
    /// 1 on the first try.
    pub attempt: i32,
    pub max_attempts: i32,
}

/// Insert a job. Takes a connection so it can join the caller's transaction:
/// `enqueue(&mut tx, ...)`.
pub async fn enqueue(
    conn: &mut PgConnection,
    kind: JobKind,
    payload: &impl Serialize,
    options: &EnqueueOptions,
) -> Result<JobId, QueueError> {
    let id = JobId::generate();
    let payload = serde_json::to_value(payload)?;
    sqlx::query!(
        r#"
        INSERT INTO jobs (id, kind, payload, priority, max_attempts, run_after, concurrency_key)
        VALUES ($1, $2, $3, $4, $5, COALESCE($6, now()), $7)
        "#,
        id as JobId,
        kind.as_str(),
        payload,
        options.priority,
        options.max_attempts,
        options.run_after,
        options.concurrency_key,
    )
    .execute(conn)
    .await?;
    Ok(id)
}

/// [`enqueue`] for a typed payload; the kind comes from the payload type.
pub async fn enqueue_payload<P: JobPayload>(
    conn: &mut PgConnection,
    payload: &P,
    options: &EnqueueOptions,
) -> Result<JobId, QueueError> {
    enqueue(conn, P::KIND, payload, options).await
}

/// Claim the next runnable job of one of `kinds`, or `None` if there is none.
/// The job is leased to `worker_id` for `lease`.
///
/// Jobs without a concurrency key are always claimable. A job with key `k` is
/// claimable only if `slots` holds a slot for `k` with room left (fewer
/// running jobs in that slot than its limit); the slot is recorded on the job.
/// Claims for the same slot are serialised with an advisory lock, so two
/// workers can't both take the last place.
pub async fn claim(
    pool: &PgPool,
    worker_id: &str,
    lease: Duration,
    kinds: &[JobKind],
    slots: &[ConcurrencySlot],
) -> Result<Option<ClaimedJob>, QueueError> {
    let kinds: Vec<String> = kinds.iter().map(|kind| kind.as_str().to_owned()).collect();
    let keys: Vec<String> = slots.iter().map(|slot| slot.key.clone()).collect();
    let slot_names: Vec<String> = slots.iter().map(|slot| slot.slot.clone()).collect();

    let mut tx = pool.begin().await?;
    // Deterministic order, so two workers with overlapping slots can't deadlock.
    let mut lock_order = slot_names.clone();
    lock_order.sort();
    lock_order.dedup();
    for slot in &lock_order {
        sqlx::query!(
            "SELECT pg_advisory_xact_lock(hashtext('hornbill.slot:' || $1))",
            slot
        )
        .execute(&mut *tx)
        .await?;
    }

    let row = sqlx::query!(
        r#"
        UPDATE jobs
        SET status = 'running',
            attempts = attempts + 1,
            locked_by = $1,
            locked_until = now() + make_interval(secs => $2),
            progress = NULL,
            concurrency_slot = CASE
                WHEN jobs.concurrency_key IS NULL THEN NULL
                ELSE ($5::text[])[array_position($4::text[], jobs.concurrency_key)]
            END,
            updated_at = now()
        WHERE id = (
            SELECT j.id FROM jobs j
            WHERE j.status = 'queued'
              AND j.kind = ANY($3)
              AND j.run_after <= now()
              AND j.attempts < j.max_attempts
              AND (
                j.concurrency_key IS NULL
                OR (
                  j.concurrency_key = ANY($4::text[])
                  AND (
                    SELECT count(*) FROM jobs r
                    WHERE r.status = 'running'
                      AND r.concurrency_slot = ($5::text[])[array_position($4::text[], j.concurrency_key)]
                  ) < COALESCE(
                    (SELECT l.max_running FROM concurrency_limits l
                     WHERE l.slot = ($5::text[])[array_position($4::text[], j.concurrency_key)]),
                    1
                  )
                )
              )
            ORDER BY j.priority DESC, j.run_after
            LIMIT 1
            FOR UPDATE SKIP LOCKED
        )
        RETURNING id AS "id: JobId", kind, payload, attempts, max_attempts
        "#,
        worker_id,
        lease.as_secs_f64(),
        &kinds,
        &keys,
        &slot_names,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    row.map(|row| {
        let kind = row
            .kind
            .parse()
            .map_err(|_| QueueError::UnknownKind(row.kind.clone()))?;
        Ok(ClaimedJob {
            id: row.id,
            kind,
            payload: row.payload,
            attempt: row.attempts,
            max_attempts: row.max_attempts,
        })
    })
    .transpose()
}

/// Extend the lease. Returns `false` if the job is no longer ours (the lease
/// expired and it was re-queued or reassigned): stop working on it.
pub async fn heartbeat(
    executor: impl PgExecutor<'_>,
    id: JobId,
    worker_id: &str,
    lease: Duration,
) -> Result<bool, QueueError> {
    let result = sqlx::query!(
        r#"
        UPDATE jobs
        SET locked_until = now() + make_interval(secs => $3), updated_at = now()
        WHERE id = $1 AND locked_by = $2 AND status = 'running'
        "#,
        id as JobId,
        worker_id,
        lease.as_secs_f64(),
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Record progress in `0.0..=1.0` (clamped).
pub async fn set_progress(
    executor: impl PgExecutor<'_>,
    id: JobId,
    worker_id: &str,
    progress: f32,
) -> Result<(), QueueError> {
    sqlx::query!(
        r#"
        UPDATE jobs SET progress = $3, updated_at = now()
        WHERE id = $1 AND locked_by = $2 AND status = 'running'
        "#,
        id as JobId,
        worker_id,
        progress.clamp(0.0, 1.0),
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Mark a job succeeded. Returns `false` if we no longer owned it.
pub async fn complete(
    executor: impl PgExecutor<'_>,
    id: JobId,
    worker_id: &str,
) -> Result<bool, QueueError> {
    let result = sqlx::query!(
        r#"
        UPDATE jobs
        SET status = 'succeeded', progress = 1, error = NULL,
            locked_by = NULL, locked_until = NULL, updated_at = now()
        WHERE id = $1 AND locked_by = $2 AND status = 'running'
        "#,
        id as JobId,
        worker_id,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Delay before retry number `attempt` (1-based): 2^attempt seconds, capped
/// at one hour.
#[must_use]
pub fn backoff(attempt: i32) -> Duration {
    let exponent = u32::try_from(attempt.clamp(0, 12)).unwrap_or(12);
    Duration::from_secs(2_u64.pow(exponent).min(3600))
}

/// Record a failed attempt. A `retryable` failure with attempts left goes back
/// to `queued` after [`backoff`]; otherwise the job is `failed`. Returns the
/// resulting status, or `None` if we no longer owned the job.
pub async fn fail(
    executor: impl PgExecutor<'_>,
    id: JobId,
    worker_id: &str,
    error: &str,
    retryable: bool,
) -> Result<Option<JobStatus>, QueueError> {
    let status = sqlx::query_scalar!(
        r#"
        UPDATE jobs
        SET status = CASE WHEN $4 AND attempts < max_attempts
                          THEN 'queued'::job_status ELSE 'failed'::job_status END,
            run_after = CASE WHEN $4 AND attempts < max_attempts
                             THEN now() + make_interval(secs => LEAST(power(2, attempts), 3600))
                             ELSE run_after END,
            error = $3,
            locked_by = NULL, locked_until = NULL, updated_at = now()
        WHERE id = $1 AND locked_by = $2 AND status = 'running'
        RETURNING status AS "status: JobStatus"
        "#,
        id as JobId,
        worker_id,
        error,
        retryable,
    )
    .fetch_optional(executor)
    .await?;
    Ok(status)
}

/// Return running jobs whose lease expired (their worker crashed or was
/// killed) to the queue, or fail them if they are out of attempts. Returns
/// the number of jobs touched.
pub async fn requeue_expired(executor: impl PgExecutor<'_>) -> Result<u64, QueueError> {
    let result = sqlx::query!(
        r#"
        UPDATE jobs
        SET status = CASE WHEN attempts < max_attempts
                          THEN 'queued'::job_status ELSE 'failed'::job_status END,
            error = 'lease expired (worker stopped responding)',
            locked_by = NULL, locked_until = NULL, updated_at = now()
        WHERE status = 'running' AND locked_until < now()
        "#
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected())
}

/// Cancel a job that hasn't finished. A running job's next heartbeat fails,
/// which cancels the handler. Returns whether the job was still active.
pub async fn cancel(executor: impl PgExecutor<'_>, id: JobId) -> Result<bool, QueueError> {
    let result = sqlx::query!(
        r#"
        UPDATE jobs
        SET status = 'cancelled', locked_by = NULL, locked_until = NULL, updated_at = now()
        WHERE id = $1 AND status IN ('queued', 'running')
        "#,
        id as JobId,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// A running worker and what it can do, as it last reported.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkerInfo {
    pub id: String,
    pub role: String,
    pub capabilities: Value,
    pub last_seen_at: DateTime<Utc>,
}

/// Record (or refresh) a worker and its capabilities.
pub async fn report_worker(
    executor: impl PgExecutor<'_>,
    id: &str,
    role: &str,
    capabilities: &Value,
) -> Result<(), QueueError> {
    sqlx::query!(
        r#"
        INSERT INTO workers (id, role, capabilities)
        VALUES ($1, $2, $3)
        ON CONFLICT (id) DO UPDATE
        SET role = EXCLUDED.role, capabilities = EXCLUDED.capabilities, last_seen_at = now()
        "#,
        id,
        role,
        capabilities,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Remove a worker that is shutting down cleanly.
pub async fn forget_worker(executor: impl PgExecutor<'_>, id: &str) -> Result<(), QueueError> {
    sqlx::query!("DELETE FROM workers WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(())
}

/// Workers seen within `max_age`, optionally only of one role.
pub async fn live_workers(
    executor: impl PgExecutor<'_>,
    role: Option<&str>,
    max_age: Duration,
) -> Result<Vec<WorkerInfo>, QueueError> {
    let rows = sqlx::query_as!(
        WorkerInfo,
        r#"
        SELECT id, role, capabilities, last_seen_at FROM workers
        WHERE ($1::text IS NULL OR role = $1)
          AND last_seen_at > now() - make_interval(secs => $2)
        ORDER BY id
        "#,
        role,
        max_age.as_secs_f64(),
    )
    .fetch_all(executor)
    .await?;
    Ok(rows)
}

/// How full a concurrency slot is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotUsage {
    pub slot: String,
    pub running: i64,
    pub limit: i32,
}

impl SlotUsage {
    #[must_use]
    pub fn has_room(&self) -> bool {
        self.running < i64::from(self.limit)
    }
}

/// Running jobs and limits for each of `slots` (in the same order).
pub async fn slot_usage(
    executor: impl PgExecutor<'_>,
    slots: &[String],
) -> Result<Vec<SlotUsage>, QueueError> {
    let rows = sqlx::query!(
        r#"
        SELECT s.slot AS "slot!",
               (SELECT count(*) FROM jobs j
                WHERE j.status = 'running' AND j.concurrency_slot = s.slot) AS "running!",
               COALESCE((SELECT l.max_running FROM concurrency_limits l WHERE l.slot = s.slot), 1)
                   AS "limit!"
        FROM unnest($1::text[]) WITH ORDINALITY AS s(slot, position)
        ORDER BY s.position
        "#,
        slots,
    )
    .fetch_all(executor)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| SlotUsage {
            slot: row.slot,
            running: row.running,
            limit: row.limit,
        })
        .collect())
}

/// Number of jobs waiting to run (reported by `/api/health`).
pub async fn queue_depth(executor: impl PgExecutor<'_>) -> Result<i64, QueueError> {
    let depth =
        sqlx::query_scalar!(r#"SELECT count(*) AS "depth!" FROM jobs WHERE status = 'queued'"#)
            .fetch_one(executor)
            .await?;
    Ok(depth)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hornbill_core::AssetId;
    use hornbill_core::payloads::MediaProbe;
    use sqlx::PgPool;

    use super::*;

    const LEASE: Duration = Duration::from_secs(30);

    async fn enqueue_probe(pool: &PgPool, options: &EnqueueOptions) -> JobId {
        let mut conn = pool.acquire().await.unwrap();
        let payload = MediaProbe {
            asset_id: AssetId::generate(),
        };
        enqueue_payload(&mut conn, &payload, options).await.unwrap()
    }

    async fn status(pool: &PgPool, id: JobId) -> (JobStatus, i32, Option<String>) {
        let row = sqlx::query!(
            r#"SELECT status AS "status: JobStatus", attempts, error FROM jobs WHERE id = $1"#,
            id as JobId
        )
        .fetch_one(pool)
        .await
        .unwrap();
        (row.status, row.attempts, row.error)
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn claim_complete_happy_path(pool: PgPool) {
        let id = enqueue_probe(&pool, &EnqueueOptions::default()).await;
        assert_eq!(queue_depth(&pool).await.unwrap(), 1);

        // Other kinds do not see it.
        assert!(
            claim(&pool, "w1", LEASE, &[JobKind::RenderExport], &[])
                .await
                .unwrap()
                .is_none()
        );

        let job = claim(&pool, "w1", LEASE, &[JobKind::MediaProbe], &[])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (job.id, job.kind, job.attempt),
            (id, JobKind::MediaProbe, 1)
        );
        let payload: MediaProbe = serde_json::from_value(job.payload).unwrap();
        assert_eq!(payload.asset_id.as_uuid().get_version_num(), 7);
        assert_eq!(queue_depth(&pool).await.unwrap(), 0);

        // Only the lease holder may finish it.
        assert!(!complete(&pool, id, "w2").await.unwrap());
        assert!(complete(&pool, id, "w1").await.unwrap());
        assert_eq!(status(&pool, id).await.0, JobStatus::Succeeded);
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn concurrent_claims_never_share_a_job(pool: PgPool) {
        for _ in 0..20 {
            enqueue_probe(&pool, &EnqueueOptions::default()).await;
        }
        let mut tasks = Vec::new();
        for worker in 0..8 {
            let pool = pool.clone();
            tasks.push(tokio::spawn(async move {
                let worker_id = format!("w{worker}");
                let mut claimed = Vec::new();
                while let Some(job) = claim(&pool, &worker_id, LEASE, &[JobKind::MediaProbe], &[])
                    .await
                    .unwrap()
                {
                    claimed.push(job.id);
                }
                claimed
            }));
        }
        let mut all = Vec::new();
        for task in tasks {
            all.extend(task.await.unwrap());
        }
        let unique: HashSet<_> = all.iter().collect();
        assert_eq!(all.len(), 20, "every job claimed");
        assert_eq!(unique.len(), 20, "no job claimed twice");
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn retryable_failures_back_off_then_fail(pool: PgPool) {
        let options = EnqueueOptions {
            max_attempts: 2,
            ..EnqueueOptions::default()
        };
        let id = enqueue_probe(&pool, &options).await;

        claim(&pool, "w1", LEASE, &[JobKind::MediaProbe], &[])
            .await
            .unwrap()
            .unwrap();
        let after_first = fail(&pool, id, "w1", "ffprobe timed out", true)
            .await
            .unwrap();
        assert_eq!(after_first, Some(JobStatus::Queued));
        // Backoff: not runnable yet.
        assert!(
            claim(&pool, "w1", LEASE, &[JobKind::MediaProbe], &[])
                .await
                .unwrap()
                .is_none()
        );

        sqlx::query!(
            "UPDATE jobs SET run_after = now() WHERE id = $1",
            id as JobId
        )
        .execute(&pool)
        .await
        .unwrap();
        let job = claim(&pool, "w1", LEASE, &[JobKind::MediaProbe], &[])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(job.attempt, 2);
        let after_second = fail(&pool, id, "w1", "ffprobe timed out", true)
            .await
            .unwrap();
        assert_eq!(after_second, Some(JobStatus::Failed), "out of attempts");
        assert_eq!(
            status(&pool, id).await.2.as_deref(),
            Some("ffprobe timed out")
        );
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn permanent_failures_do_not_retry(pool: PgPool) {
        let id = enqueue_probe(&pool, &EnqueueOptions::default()).await;
        claim(&pool, "w1", LEASE, &[JobKind::MediaProbe], &[])
            .await
            .unwrap()
            .unwrap();
        let outcome = fail(&pool, id, "w1", "unsupported codec", false)
            .await
            .unwrap();
        assert_eq!(outcome, Some(JobStatus::Failed));
        assert_eq!(status(&pool, id).await.1, 1, "one attempt used");
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn expired_leases_are_requeued(pool: PgPool) {
        let id = enqueue_probe(&pool, &EnqueueOptions::default()).await;
        claim(&pool, "dead-worker", LEASE, &[JobKind::MediaProbe], &[])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            requeue_expired(&pool).await.unwrap(),
            0,
            "lease still valid"
        );

        sqlx::query!(
            "UPDATE jobs SET locked_until = now() - interval '1 second' WHERE id = $1",
            id as JobId
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(requeue_expired(&pool).await.unwrap(), 1);
        assert_eq!(status(&pool, id).await.0, JobStatus::Queued);

        // The dead worker cannot complete it any more; a live one can.
        assert!(!heartbeat(&pool, id, "dead-worker", LEASE).await.unwrap());
        let job = claim(&pool, "w2", LEASE, &[JobKind::MediaProbe], &[])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(job.attempt, 2);
        assert!(complete(&pool, id, "w2").await.unwrap());
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn enqueue_rolls_back_with_the_transaction(pool: PgPool) {
        let mut tx = pool.begin().await.unwrap();
        let payload = MediaProbe {
            asset_id: AssetId::generate(),
        };
        enqueue_payload(&mut tx, &payload, &EnqueueOptions::default())
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(queue_depth(&pool).await.unwrap(), 0);
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(3), Duration::from_secs(8));
        assert_eq!(backoff(50), Duration::from_secs(3600));
    }

    async fn enqueue_render(pool: &PgPool) -> JobId {
        let mut conn = pool.acquire().await.unwrap();
        let payload = hornbill_core::payloads::RenderExport {
            export_id: hornbill_core::ExportId::generate(),
        };
        enqueue_payload(
            &mut conn,
            &payload,
            &EnqueueOptions::for_kind(JobKind::RenderExport),
        )
        .await
        .unwrap()
    }

    fn gpu(slot: &str) -> ConcurrencySlot {
        ConcurrencySlot::new(hornbill_core::GPU_CONCURRENCY_KEY, slot)
    }

    const RENDER: &[JobKind] = &[JobKind::RenderExport];

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn gpu_jobs_need_a_slot_and_record_it(pool: PgPool) {
        let id = enqueue_render(&pool).await;
        assert!(
            claim(&pool, "cpu-only", LEASE, RENDER, &[])
                .await
                .unwrap()
                .is_none(),
            "a worker without a gpu slot never takes gpu jobs"
        );
        let job = claim(&pool, "w1", LEASE, RENDER, &[gpu("gpu:node-a")])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(job.id, id);
        let slot = sqlx::query_scalar!(
            "SELECT concurrency_slot FROM jobs WHERE id = $1",
            id as JobId
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(slot.as_deref(), Some("gpu:node-a"));
        let usage = slot_usage(&pool, &["gpu:node-a".to_owned(), "gpu:idle".to_owned()])
            .await
            .unwrap();
        assert_eq!(
            usage,
            vec![
                SlotUsage {
                    slot: "gpu:node-a".into(),
                    running: 1,
                    limit: 1
                },
                SlotUsage {
                    slot: "gpu:idle".into(),
                    running: 0,
                    limit: 1
                },
            ]
        );
        assert!(!usage[0].has_room());
        assert!(usage[1].has_room());
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn one_gpu_job_per_slot_until_it_finishes(pool: PgPool) {
        enqueue_render(&pool).await;
        enqueue_render(&pool).await;
        enqueue_render(&pool).await;
        let first = claim(&pool, "render-a1", LEASE, RENDER, &[gpu("gpu:node-a")])
            .await
            .unwrap()
            .unwrap();
        assert!(
            claim(&pool, "ml-a", LEASE, RENDER, &[gpu("gpu:node-a")])
                .await
                .unwrap()
                .is_none(),
            "another worker on the same GPU waits"
        );
        assert!(
            claim(&pool, "render-b", LEASE, RENDER, &[gpu("gpu:node-b")])
                .await
                .unwrap()
                .is_some(),
            "a different GPU has its own slot"
        );
        complete(&pool, first.id, "render-a1").await.unwrap();
        assert!(
            claim(&pool, "ml-a", LEASE, RENDER, &[gpu("gpu:node-a")])
                .await
                .unwrap()
                .is_some(),
            "the slot frees when the job finishes"
        );
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn simultaneous_claims_respect_the_limit(pool: PgPool) {
        for _ in 0..6 {
            enqueue_render(&pool).await;
        }
        let claimers = (0..8).map(|n| {
            let pool = pool.clone();
            tokio::spawn(async move {
                claim(&pool, &format!("w{n}"), LEASE, RENDER, &[gpu("gpu:node-a")])
                    .await
                    .unwrap()
                    .is_some()
            })
        });
        let mut won = 0;
        for claimer in claimers {
            if claimer.await.unwrap() {
                won += 1;
            }
        }
        assert_eq!(won, 1, "exactly one of eight racing workers gets the GPU");
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn limits_raise_the_number_of_running_jobs(pool: PgPool) {
        sqlx::query!("INSERT INTO concurrency_limits (slot, max_running) VALUES ('gpu:big', 2)")
            .execute(&pool)
            .await
            .unwrap();
        for _ in 0..3 {
            enqueue_render(&pool).await;
        }
        let slots = [gpu("gpu:big")];
        assert!(
            claim(&pool, "w1", LEASE, RENDER, &slots)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            claim(&pool, "w2", LEASE, RENDER, &slots)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            claim(&pool, "w3", LEASE, RENDER, &slots)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn jobs_without_a_key_ignore_slots(pool: PgPool) {
        enqueue_render(&pool).await;
        claim(&pool, "w1", LEASE, RENDER, &[gpu("gpu:node-a")])
            .await
            .unwrap()
            .unwrap();
        enqueue_probe(&pool, &EnqueueOptions::default()).await;
        let kinds = [JobKind::MediaProbe, JobKind::RenderExport];
        let job = claim(&pool, "w2", LEASE, &kinds, &[gpu("gpu:node-a")])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            job.kind,
            JobKind::MediaProbe,
            "the busy GPU doesn't block CPU jobs"
        );
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn cancel_stops_queued_and_running_jobs(pool: PgPool) {
        let queued = enqueue_render(&pool).await;
        assert!(cancel(&pool, queued).await.unwrap());
        assert!(
            claim(&pool, "w1", LEASE, RENDER, &[gpu("g")])
                .await
                .unwrap()
                .is_none()
        );

        let running = enqueue_render(&pool).await;
        claim(&pool, "w1", LEASE, RENDER, &[gpu("g")])
            .await
            .unwrap()
            .unwrap();
        assert!(cancel(&pool, running).await.unwrap());
        assert!(
            !heartbeat(&pool, running, "w1", LEASE).await.unwrap(),
            "the running worker loses its lease, which cancels the handler"
        );
        assert!(!cancel(&pool, running).await.unwrap(), "already cancelled");
        assert_eq!(status(&pool, running).await.0, JobStatus::Cancelled);
    }

    #[sqlx::test(migrator = "hornbill_db::MIGRATOR")]
    async fn workers_report_capabilities(pool: PgPool) {
        let caps = serde_json::json!({ "gpu": { "name": "GTX 1060" } });
        report_worker(&pool, "render-1", "render", &caps)
            .await
            .unwrap();
        report_worker(&pool, "media-1", "media", &serde_json::json!({}))
            .await
            .unwrap();
        let render = live_workers(&pool, Some("render"), Duration::from_secs(60))
            .await
            .unwrap();
        assert_eq!(render.len(), 1);
        assert_eq!(render[0].capabilities["gpu"]["name"], "GTX 1060");
        assert_eq!(
            live_workers(&pool, None, Duration::from_secs(60))
                .await
                .unwrap()
                .len(),
            2
        );
        forget_worker(&pool, "render-1").await.unwrap();
        assert!(
            live_workers(&pool, Some("render"), Duration::from_secs(60))
                .await
                .unwrap()
                .is_empty()
        );
    }
}
