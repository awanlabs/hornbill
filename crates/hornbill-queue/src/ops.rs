use std::time::Duration;

use chrono::{DateTime, Utc};
use hornbill_core::payloads::JobPayload;
use hornbill_core::{JobId, JobKind, JobStatus};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgConnection, PgExecutor};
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

/// Options for [`enqueue`]. `Default` is priority 0, 5 attempts, run now.
#[derive(Debug, Clone)]
pub struct EnqueueOptions {
    /// Higher runs first.
    pub priority: i32,
    pub max_attempts: i32,
    /// Do not run before this time (None = now).
    pub run_after: Option<DateTime<Utc>>,
}

impl Default for EnqueueOptions {
    fn default() -> Self {
        Self {
            priority: 0,
            max_attempts: 5,
            run_after: None,
        }
    }
}

impl EnqueueOptions {
    /// Defaults with the kind's priority (see [`JobKind::default_priority`]).
    #[must_use]
    pub fn for_kind(kind: JobKind) -> Self {
        Self {
            priority: kind.default_priority(),
            ..Self::default()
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
        INSERT INTO jobs (id, kind, payload, priority, max_attempts, run_after)
        VALUES ($1, $2, $3, $4, $5, COALESCE($6, now()))
        "#,
        id as JobId,
        kind.as_str(),
        payload,
        options.priority,
        options.max_attempts,
        options.run_after,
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
pub async fn claim(
    executor: impl PgExecutor<'_>,
    worker_id: &str,
    lease: Duration,
    kinds: &[JobKind],
) -> Result<Option<ClaimedJob>, QueueError> {
    let kinds: Vec<String> = kinds.iter().map(|kind| kind.as_str().to_owned()).collect();
    let row = sqlx::query!(
        r#"
        UPDATE jobs
        SET status = 'running',
            attempts = attempts + 1,
            locked_by = $1,
            locked_until = now() + make_interval(secs => $2),
            progress = NULL,
            updated_at = now()
        WHERE id = (
            SELECT id FROM jobs
            WHERE status = 'queued'
              AND kind = ANY($3)
              AND run_after <= now()
              AND attempts < max_attempts
            ORDER BY priority DESC, run_after
            LIMIT 1
            FOR UPDATE SKIP LOCKED
        )
        RETURNING id AS "id: JobId", kind, payload, attempts, max_attempts
        "#,
        worker_id,
        lease.as_secs_f64(),
        &kinds,
    )
    .fetch_optional(executor)
    .await?;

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
            claim(&pool, "w1", LEASE, &[JobKind::RenderExport])
                .await
                .unwrap()
                .is_none()
        );

        let job = claim(&pool, "w1", LEASE, &[JobKind::MediaProbe])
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
                while let Some(job) = claim(&pool, &worker_id, LEASE, &[JobKind::MediaProbe])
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

        claim(&pool, "w1", LEASE, &[JobKind::MediaProbe])
            .await
            .unwrap()
            .unwrap();
        let after_first = fail(&pool, id, "w1", "ffprobe timed out", true)
            .await
            .unwrap();
        assert_eq!(after_first, Some(JobStatus::Queued));
        // Backoff: not runnable yet.
        assert!(
            claim(&pool, "w1", LEASE, &[JobKind::MediaProbe])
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
        let job = claim(&pool, "w1", LEASE, &[JobKind::MediaProbe])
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
        claim(&pool, "w1", LEASE, &[JobKind::MediaProbe])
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
        claim(&pool, "dead-worker", LEASE, &[JobKind::MediaProbe])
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
        let job = claim(&pool, "w2", LEASE, &[JobKind::MediaProbe])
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
}
