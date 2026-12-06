//! Server transcriptions (captions). Rows go queued → running → ready |
//! failed | cancelled; the segments land here when ready.

use chrono::{DateTime, Utc};
use hornbill_core::{
    AsrBackend, AsrModel, JobId, ProjectId, TranscriptSegment, TranscriptionId,
    TranscriptionStatus, UserId,
};
use sqlx::PgExecutor;
use sqlx::types::Json;

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptionRow {
    pub id: TranscriptionId,
    pub owner_id: UserId,
    pub project_id: Option<ProjectId>,
    pub audio_path: String,
    pub audio_seconds: f32,
    pub model: AsrModel,
    pub backend_requested: Option<AsrBackend>,
    pub backend_used: Option<AsrBackend>,
    pub language_requested: Option<String>,
    pub language: Option<String>,
    pub word_timestamps: bool,
    pub status: TranscriptionStatus,
    pub progress: Option<f32>,
    pub segments: Option<Json<Vec<TranscriptSegment>>>,
    pub error: Option<String>,
    pub job_id: Option<JobId>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct NewTranscription<'a> {
    pub id: TranscriptionId,
    pub owner_id: UserId,
    pub project_id: Option<ProjectId>,
    pub audio_path: &'a str,
    pub audio_seconds: f32,
    pub model: AsrModel,
    pub backend: Option<AsrBackend>,
    pub language: Option<&'a str>,
    pub word_timestamps: bool,
}

pub async fn insert(
    executor: impl PgExecutor<'_>,
    new: &NewTranscription<'_>,
) -> Result<TranscriptionRow, sqlx::Error> {
    sqlx::query_as!(
        TranscriptionRow,
        r#"
        INSERT INTO transcriptions (id, owner_id, project_id, audio_path, audio_seconds, model,
                                    backend_requested, language_requested, word_timestamps)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
        RETURNING id AS "id: TranscriptionId", owner_id AS "owner_id: UserId",
            project_id AS "project_id: ProjectId", audio_path, audio_seconds,
            model AS "model: AsrModel", backend_requested AS "backend_requested: AsrBackend",
            backend_used AS "backend_used: AsrBackend", language_requested, language,
            word_timestamps, status AS "status: TranscriptionStatus", progress,
            segments AS "segments: Json<Vec<TranscriptSegment>>", error,
            job_id AS "job_id: JobId", created_at, finished_at
        "#,
        new.id as TranscriptionId,
        new.owner_id as UserId,
        new.project_id.map(|id| id.as_uuid()),
        new.audio_path,
        new.audio_seconds,
        new.model as AsrModel,
        new.backend as Option<AsrBackend>,
        new.language,
        new.word_timestamps,
    )
    .fetch_one(executor)
    .await
}

pub async fn set_job(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
    job_id: JobId,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE transcriptions SET job_id = $2 WHERE id = $1",
        id as TranscriptionId,
        job_id as JobId
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// One of `owner_id`'s transcriptions.
pub async fn get(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: TranscriptionId,
) -> Result<Option<TranscriptionRow>, sqlx::Error> {
    sqlx::query_as!(
        TranscriptionRow,
        r#"
        SELECT id AS "id: TranscriptionId", owner_id AS "owner_id: UserId",
            project_id AS "project_id: ProjectId", audio_path, audio_seconds,
            model AS "model: AsrModel", backend_requested AS "backend_requested: AsrBackend",
            backend_used AS "backend_used: AsrBackend", language_requested, language,
            word_timestamps, status AS "status: TranscriptionStatus", progress,
            segments AS "segments: Json<Vec<TranscriptSegment>>", error,
            job_id AS "job_id: JobId", created_at, finished_at
        FROM transcriptions WHERE id = $1 AND owner_id = $2
        "#,
        id as TranscriptionId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// A transcription for the ml worker (not owner scoped).
pub async fn get_for_worker(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
) -> Result<Option<TranscriptionRow>, sqlx::Error> {
    sqlx::query_as!(
        TranscriptionRow,
        r#"
        SELECT id AS "id: TranscriptionId", owner_id AS "owner_id: UserId",
            project_id AS "project_id: ProjectId", audio_path, audio_seconds,
            model AS "model: AsrModel", backend_requested AS "backend_requested: AsrBackend",
            backend_used AS "backend_used: AsrBackend", language_requested, language,
            word_timestamps, status AS "status: TranscriptionStatus", progress,
            segments AS "segments: Json<Vec<TranscriptSegment>>", error,
            job_id AS "job_id: JobId", created_at, finished_at
        FROM transcriptions WHERE id = $1
        "#,
        id as TranscriptionId,
    )
    .fetch_optional(executor)
    .await
}

/// `owner_id`'s transcriptions, newest first, optionally for one project.
/// Segments are left out of listings (they can be large).
pub async fn list(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    project_id: Option<ProjectId>,
    limit: i64,
) -> Result<Vec<TranscriptionRow>, sqlx::Error> {
    sqlx::query_as!(
        TranscriptionRow,
        r#"
        SELECT id AS "id: TranscriptionId", owner_id AS "owner_id: UserId",
            project_id AS "project_id: ProjectId", audio_path, audio_seconds,
            model AS "model: AsrModel", backend_requested AS "backend_requested: AsrBackend",
            backend_used AS "backend_used: AsrBackend", language_requested, language,
            word_timestamps, status AS "status: TranscriptionStatus", progress,
            NULL::jsonb AS "segments: Json<Vec<TranscriptSegment>>", error,
            job_id AS "job_id: JobId", created_at, finished_at
        FROM transcriptions
        WHERE owner_id = $1 AND ($2::uuid IS NULL OR project_id = $2)
        ORDER BY created_at DESC
        LIMIT $3
        "#,
        owner_id as UserId,
        project_id.map(|id| id.as_uuid()),
        limit,
    )
    .fetch_all(executor)
    .await
}

/// Queued → running. `false` if no longer active (cancelled meanwhile).
pub async fn start(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        UPDATE transcriptions SET status = 'running', progress = 0, error = NULL
        WHERE id = $1 AND status IN ('queued', 'running')
        "#,
        id as TranscriptionId,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// The service picked a backend (recorded as soon as it starts).
pub async fn set_backend(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
    backend: AsrBackend,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE transcriptions SET backend_used = $2 WHERE id = $1 AND status = 'running'",
        id as TranscriptionId,
        backend as AsrBackend,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn set_progress(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
    progress: f32,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE transcriptions SET progress = $2 WHERE id = $1 AND status = 'running'",
        id as TranscriptionId,
        progress.clamp(0.0, 1.0),
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Running → ready with the result. `false` if no longer running.
pub async fn finish(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
    language: Option<&str>,
    segments: &[TranscriptSegment],
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        UPDATE transcriptions
        SET status = 'ready', progress = 1, language = COALESCE($2, language_requested),
            segments = $3, finished_at = now()
        WHERE id = $1 AND status = 'running'
        "#,
        id as TranscriptionId,
        language,
        Json(segments) as Json<&[TranscriptSegment]>,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Failed for good. `false` if no longer active.
pub async fn fail(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
    error: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        UPDATE transcriptions SET status = 'failed', error = $2, finished_at = now()
        WHERE id = $1 AND status IN ('queued', 'running')
        "#,
        id as TranscriptionId,
        error,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Back to queued after a retryable failure.
pub async fn requeue(
    executor: impl PgExecutor<'_>,
    id: TranscriptionId,
    error: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE transcriptions SET status = 'queued', error = $2 WHERE id = $1 AND status = 'running'",
        id as TranscriptionId,
        error,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Cancel one of `owner_id`'s active transcriptions. Returns the row.
pub async fn cancel(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: TranscriptionId,
) -> Result<Option<TranscriptionRow>, sqlx::Error> {
    sqlx::query_as!(
        TranscriptionRow,
        r#"
        UPDATE transcriptions SET status = 'cancelled', finished_at = now()
        WHERE id = $1 AND owner_id = $2 AND status IN ('queued', 'running')
        RETURNING id AS "id: TranscriptionId", owner_id AS "owner_id: UserId",
            project_id AS "project_id: ProjectId", audio_path, audio_seconds,
            model AS "model: AsrModel", backend_requested AS "backend_requested: AsrBackend",
            backend_used AS "backend_used: AsrBackend", language_requested, language,
            word_timestamps, status AS "status: TranscriptionStatus", progress,
            segments AS "segments: Json<Vec<TranscriptSegment>>", error,
            job_id AS "job_id: JobId", created_at, finished_at
        "#,
        id as TranscriptionId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// Delete one of `owner_id`'s transcriptions; returns it (to remove its audio).
pub async fn delete(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: TranscriptionId,
) -> Result<Option<TranscriptionRow>, sqlx::Error> {
    sqlx::query_as!(
        TranscriptionRow,
        r#"
        DELETE FROM transcriptions WHERE id = $1 AND owner_id = $2
        RETURNING id AS "id: TranscriptionId", owner_id AS "owner_id: UserId",
            project_id AS "project_id: ProjectId", audio_path, audio_seconds,
            model AS "model: AsrModel", backend_requested AS "backend_requested: AsrBackend",
            backend_used AS "backend_used: AsrBackend", language_requested, language,
            word_timestamps, status AS "status: TranscriptionStatus", progress,
            segments AS "segments: Json<Vec<TranscriptSegment>>", error,
            job_id AS "job_id: JobId", created_at, finished_at
        "#,
        id as TranscriptionId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    use super::*;
    use crate::{projects, users};

    async fn new_row(pool: &PgPool) -> (UserId, TranscriptionRow) {
        let owner = users::upsert_dev_user(pool).await.unwrap();
        let project = projects::insert(pool, ProjectId::generate(), owner, "P")
            .await
            .unwrap()
            .unwrap()
            .id;
        let row = insert(
            pool,
            &NewTranscription {
                id: TranscriptionId::generate(),
                owner_id: owner,
                project_id: Some(project),
                audio_path: "transcriptions/x.wav",
                audio_seconds: 31.5,
                model: AsrModel::WhisperSmall,
                backend: None,
                language: Some("ms"),
                word_timestamps: true,
            },
        )
        .await
        .unwrap();
        (owner, row)
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn lifecycle_to_ready_with_segments(pool: PgPool) {
        let (owner, row) = new_row(&pool).await;
        assert_eq!(row.status, TranscriptionStatus::Queued);
        assert!(start(&pool, row.id).await.unwrap());
        set_backend(&pool, row.id, AsrBackend::FasterWhisper)
            .await
            .unwrap();
        set_progress(&pool, row.id, 0.4).await.unwrap();
        let segments = vec![TranscriptSegment {
            start: 0.0,
            end: 2.0,
            text: "Selamat pagi.".into(),
            words: vec![],
        }];
        assert!(finish(&pool, row.id, None, &segments).await.unwrap());

        let done = get(&pool, owner, row.id).await.unwrap().unwrap();
        assert_eq!(done.status, TranscriptionStatus::Ready);
        assert_eq!(done.backend_used, Some(AsrBackend::FasterWhisper));
        assert_eq!(
            done.language.as_deref(),
            Some("ms"),
            "falls back to the requested language"
        );
        assert_eq!(done.segments.unwrap().0, segments);
        assert!(
            list(&pool, owner, None, 10).await.unwrap()[0]
                .segments
                .is_none(),
            "listings skip segments"
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn cancel_beats_a_late_worker_and_delete_returns_the_row(pool: PgPool) {
        let (owner, row) = new_row(&pool).await;
        assert!(
            cancel(&pool, UserId::generate(), row.id)
                .await
                .unwrap()
                .is_none(),
            "owner scoped"
        );
        assert_eq!(
            cancel(&pool, owner, row.id).await.unwrap().unwrap().status,
            TranscriptionStatus::Cancelled
        );
        assert!(!start(&pool, row.id).await.unwrap());
        assert!(!finish(&pool, row.id, Some("en"), &[]).await.unwrap());
        assert_eq!(
            delete(&pool, owner, row.id)
                .await
                .unwrap()
                .unwrap()
                .audio_path,
            "transcriptions/x.wav"
        );
        assert!(get(&pool, owner, row.id).await.unwrap().is_none());
    }
}
