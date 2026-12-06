//! Server exports. Each row snapshots the document it renders, so pruned
//! revisions and later saves never change an export.

use chrono::{DateTime, Utc};
use hornbill_core::{
    ExportId, ExportPreset, ExportStatus, JobId, ProjectId, RenderEngine, UserId, VideoEncoder,
};
use serde_json::Value;
use sqlx::PgExecutor;
use sqlx::types::Json;

/// An `exports` row (without the document snapshot).
#[derive(Debug, Clone, PartialEq)]
pub struct ExportRow {
    pub id: ExportId,
    pub owner_id: UserId,
    pub project_id: ProjectId,
    pub project_version: i32,
    pub preset: Json<ExportPreset>,
    /// `None`: the render worker's default.
    pub engine_requested: Option<RenderEngine>,
    /// `None`: the render worker's default.
    pub encoder_requested: Option<VideoEncoder>,
    pub engine_used: Option<RenderEngine>,
    pub encoder_used: Option<VideoEncoder>,
    pub status: ExportStatus,
    pub progress: Option<f32>,
    pub output_path: Option<String>,
    pub size_bytes: Option<i64>,
    pub error: Option<String>,
    pub job_id: Option<JobId>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// A new export.
#[derive(Debug, Clone)]
pub struct NewExport<'a> {
    pub id: ExportId,
    pub owner_id: UserId,
    pub project_id: ProjectId,
    pub project_version: i32,
    pub document: &'a Value,
    pub preset: ExportPreset,
    /// `None`: the render worker's default.
    pub engine: Option<RenderEngine>,
    /// `None`: the render worker's default.
    pub encoder: Option<VideoEncoder>,
}

pub async fn insert(
    executor: impl PgExecutor<'_>,
    export: &NewExport<'_>,
) -> Result<ExportRow, sqlx::Error> {
    sqlx::query_as!(
        ExportRow,
        r#"
        INSERT INTO exports (id, owner_id, project_id, project_version, document, preset,
                             engine_requested, encoder_requested)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id AS "id: ExportId", owner_id AS "owner_id: UserId", project_id AS "project_id: ProjectId",
           project_version, preset AS "preset: Json<ExportPreset>",
           engine_requested AS "engine_requested: RenderEngine",
           encoder_requested AS "encoder_requested: VideoEncoder",
           engine_used AS "engine_used: RenderEngine", encoder_used AS "encoder_used: VideoEncoder",
           status AS "status: ExportStatus", progress, output_path, size_bytes, error,
           job_id AS "job_id: JobId", created_at, finished_at
        "#,
        export.id as ExportId,
        export.owner_id as UserId,
        export.project_id as ProjectId,
        export.project_version,
        export.document,
        Json(export.preset) as Json<ExportPreset>,
        export.engine as Option<RenderEngine>,
        export.encoder as Option<VideoEncoder>,
    )
    .fetch_one(executor)
    .await
}

pub async fn set_job(
    executor: impl PgExecutor<'_>,
    id: ExportId,
    job_id: JobId,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE exports SET job_id = $2 WHERE id = $1",
        id as ExportId,
        job_id as JobId
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// One of `owner_id`'s exports.
pub async fn get(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: ExportId,
) -> Result<Option<ExportRow>, sqlx::Error> {
    sqlx::query_as!(
        ExportRow,
        r#"
        SELECT id AS "id: ExportId", owner_id AS "owner_id: UserId", project_id AS "project_id: ProjectId",
           project_version, preset AS "preset: Json<ExportPreset>",
           engine_requested AS "engine_requested: RenderEngine",
           encoder_requested AS "encoder_requested: VideoEncoder",
           engine_used AS "engine_used: RenderEngine", encoder_used AS "encoder_used: VideoEncoder",
           status AS "status: ExportStatus", progress, output_path, size_bytes, error,
           job_id AS "job_id: JobId", created_at, finished_at
        FROM exports WHERE id = $1 AND owner_id = $2
        "#,
        id as ExportId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// An export and its document snapshot, for the render worker (not owner
/// scoped: the worker acts for whoever queued the job).
pub async fn get_for_render(
    executor: impl PgExecutor<'_>,
    id: ExportId,
) -> Result<Option<(ExportRow, Value)>, sqlx::Error> {
    let row = sqlx::query!(
        r#"
        SELECT id AS "id: ExportId", owner_id AS "owner_id: UserId", project_id AS "project_id: ProjectId",
           project_version, preset AS "preset: Json<ExportPreset>",
           engine_requested AS "engine_requested: RenderEngine",
           encoder_requested AS "encoder_requested: VideoEncoder",
           engine_used AS "engine_used: RenderEngine", encoder_used AS "encoder_used: VideoEncoder",
           status AS "status: ExportStatus", progress, output_path, size_bytes, error,
           job_id AS "job_id: JobId", created_at, finished_at, document
        FROM exports WHERE id = $1
        "#,
        id as ExportId,
    )
    .fetch_optional(executor)
    .await?;
    Ok(row.map(|row| {
        (
            ExportRow {
                id: row.id,
                owner_id: row.owner_id,
                project_id: row.project_id,
                project_version: row.project_version,
                preset: row.preset,
                engine_requested: row.engine_requested,
                encoder_requested: row.encoder_requested,
                engine_used: row.engine_used,
                encoder_used: row.encoder_used,
                status: row.status,
                progress: row.progress,
                output_path: row.output_path,
                size_bytes: row.size_bytes,
                error: row.error,
                job_id: row.job_id,
                created_at: row.created_at,
                finished_at: row.finished_at,
            },
            row.document,
        )
    }))
}

/// `owner_id`'s exports, newest first, optionally for one project.
pub async fn list(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    project_id: Option<ProjectId>,
    limit: i64,
) -> Result<Vec<ExportRow>, sqlx::Error> {
    sqlx::query_as!(
        ExportRow,
        r#"
        SELECT id AS "id: ExportId", owner_id AS "owner_id: UserId", project_id AS "project_id: ProjectId",
           project_version, preset AS "preset: Json<ExportPreset>",
           engine_requested AS "engine_requested: RenderEngine",
           encoder_requested AS "encoder_requested: VideoEncoder",
           engine_used AS "engine_used: RenderEngine", encoder_used AS "encoder_used: VideoEncoder",
           status AS "status: ExportStatus", progress, output_path, size_bytes, error,
           job_id AS "job_id: JobId", created_at, finished_at
        FROM exports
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

/// Mark an active export as rendering with the engine and encoder chosen.
/// `false` if it is no longer active (e.g. cancelled meanwhile).
pub async fn start(
    executor: impl PgExecutor<'_>,
    id: ExportId,
    engine: RenderEngine,
    encoder: VideoEncoder,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        UPDATE exports
        SET status = 'rendering', engine_used = $2, encoder_used = $3, progress = 0, error = NULL
        WHERE id = $1 AND status IN ('queued', 'rendering')
        "#,
        id as ExportId,
        engine as RenderEngine,
        encoder as VideoEncoder,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

pub async fn set_progress(
    executor: impl PgExecutor<'_>,
    id: ExportId,
    progress: f32,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE exports SET progress = $2 WHERE id = $1 AND status = 'rendering'",
        id as ExportId,
        progress.clamp(0.0, 1.0),
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Rendering finished: record the output. `false` if no longer rendering.
pub async fn finish(
    executor: impl PgExecutor<'_>,
    id: ExportId,
    output_path: &str,
    size_bytes: i64,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        UPDATE exports
        SET status = 'ready', progress = 1, output_path = $2, size_bytes = $3, finished_at = now()
        WHERE id = $1 AND status = 'rendering'
        "#,
        id as ExportId,
        output_path,
        size_bytes,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Rendering failed for good. `false` if it was no longer active.
pub async fn fail(
    executor: impl PgExecutor<'_>,
    id: ExportId,
    error: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        UPDATE exports SET status = 'failed', error = $2, finished_at = now()
        WHERE id = $1 AND status IN ('queued', 'rendering')
        "#,
        id as ExportId,
        error,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Back to queued after a retryable failure (the job is retried).
pub async fn requeue(
    executor: impl PgExecutor<'_>,
    id: ExportId,
    error: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE exports SET status = 'queued', error = $2 WHERE id = $1 AND status = 'rendering'",
        id as ExportId,
        error,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Cancel one of `owner_id`'s exports if it is still active. Returns the
/// updated row (`None` if not found or already finished).
pub async fn cancel(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: ExportId,
) -> Result<Option<ExportRow>, sqlx::Error> {
    sqlx::query_as!(
        ExportRow,
        r#"
        UPDATE exports SET status = 'cancelled', finished_at = now()
        WHERE id = $1 AND owner_id = $2 AND status IN ('queued', 'rendering')
        RETURNING id AS "id: ExportId", owner_id AS "owner_id: UserId", project_id AS "project_id: ProjectId",
           project_version, preset AS "preset: Json<ExportPreset>",
           engine_requested AS "engine_requested: RenderEngine",
           encoder_requested AS "encoder_requested: VideoEncoder",
           engine_used AS "engine_used: RenderEngine", encoder_used AS "encoder_used: VideoEncoder",
           status AS "status: ExportStatus", progress, output_path, size_bytes, error,
           job_id AS "job_id: JobId", created_at, finished_at
        "#,
        id as ExportId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// Delete one of `owner_id`'s exports. Returns the deleted row so the caller
/// can remove its file.
pub async fn delete(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: ExportId,
) -> Result<Option<ExportRow>, sqlx::Error> {
    sqlx::query_as!(
        ExportRow,
        r#"
        DELETE FROM exports WHERE id = $1 AND owner_id = $2
        RETURNING id AS "id: ExportId", owner_id AS "owner_id: UserId", project_id AS "project_id: ProjectId",
           project_version, preset AS "preset: Json<ExportPreset>",
           engine_requested AS "engine_requested: RenderEngine",
           encoder_requested AS "encoder_requested: VideoEncoder",
           engine_used AS "engine_used: RenderEngine", encoder_used AS "encoder_used: VideoEncoder",
           status AS "status: ExportStatus", progress, output_path, size_bytes, error,
           job_id AS "job_id: JobId", created_at, finished_at
        "#,
        id as ExportId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use sqlx::PgPool;

    use super::*;
    use crate::{projects, users};

    async fn owner_and_project(pool: &PgPool) -> (UserId, ProjectId) {
        let owner = users::upsert_dev_user(pool).await.unwrap();
        let project = projects::insert(pool, ProjectId::generate(), owner, "Trip")
            .await
            .unwrap()
            .unwrap();
        (owner, project.id)
    }

    fn new_export<'a>(owner: UserId, project: ProjectId, document: &'a Value) -> NewExport<'a> {
        NewExport {
            id: ExportId::generate(),
            owner_id: owner,
            project_id: project,
            project_version: 3,
            document,
            preset: ExportPreset::default(),
            engine: Some(RenderEngine::Chrome),
            encoder: None,
        }
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn lifecycle_queued_rendering_ready(pool: PgPool) {
        let (owner, project) = owner_and_project(&pool).await;
        let document = json!({ "metadata": { "id": "x" } });
        let created = insert(&pool, &new_export(owner, project, &document))
            .await
            .unwrap();
        assert_eq!(created.status, ExportStatus::Queued);
        assert_eq!(created.preset.0, ExportPreset::default());

        let (row, snapshot) = get_for_render(&pool, created.id).await.unwrap().unwrap();
        assert_eq!(snapshot, document);
        assert_eq!(row.project_version, 3);

        assert!(
            start(&pool, created.id, RenderEngine::Chrome, VideoEncoder::Nvenc)
                .await
                .unwrap()
        );
        set_progress(&pool, created.id, 0.5).await.unwrap();
        assert_eq!(
            get(&pool, owner, created.id)
                .await
                .unwrap()
                .unwrap()
                .progress,
            Some(0.5)
        );
        assert!(
            finish(&pool, created.id, "exports/a.mp4", 1234)
                .await
                .unwrap()
        );

        let done = get(&pool, owner, created.id).await.unwrap().unwrap();
        assert_eq!(done.status, ExportStatus::Ready);
        assert_eq!(done.encoder_used, Some(VideoEncoder::Nvenc));
        assert_eq!(
            (done.output_path.as_deref(), done.size_bytes),
            (Some("exports/a.mp4"), Some(1234))
        );
        assert!(done.finished_at.is_some());
        assert!(
            !fail(&pool, created.id, "late").await.unwrap(),
            "finished exports stay finished"
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn cancel_wins_over_a_late_worker_and_is_owner_scoped(pool: PgPool) {
        let (owner, project) = owner_and_project(&pool).await;
        let document = json!({});
        let created = insert(&pool, &new_export(owner, project, &document))
            .await
            .unwrap();

        assert!(
            cancel(&pool, UserId::generate(), created.id)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            cancel(&pool, owner, created.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            ExportStatus::Cancelled
        );
        assert!(
            !start(&pool, created.id, RenderEngine::Chrome, VideoEncoder::Cpu)
                .await
                .unwrap()
        );
        assert!(!finish(&pool, created.id, "exports/a.mp4", 1).await.unwrap());
        assert!(
            cancel(&pool, owner, created.id).await.unwrap().is_none(),
            "already finished"
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn list_filters_by_owner_and_project(pool: PgPool) {
        let (owner, project) = owner_and_project(&pool).await;
        let other_project = projects::insert(&pool, ProjectId::generate(), owner, "Other")
            .await
            .unwrap()
            .unwrap()
            .id;
        let document = json!({});
        insert(&pool, &new_export(owner, project, &document))
            .await
            .unwrap();
        insert(&pool, &new_export(owner, other_project, &document))
            .await
            .unwrap();

        assert_eq!(list(&pool, owner, None, 50).await.unwrap().len(), 2);
        assert_eq!(
            list(&pool, owner, Some(project), 50).await.unwrap().len(),
            1
        );
        assert!(
            list(&pool, UserId::generate(), None, 50)
                .await
                .unwrap()
                .is_empty()
        );

        let removed = delete(
            &pool,
            owner,
            list(&pool, owner, Some(project), 50).await.unwrap()[0].id,
        )
        .await
        .unwrap();
        assert!(removed.is_some());
        assert_eq!(list(&pool, owner, None, 50).await.unwrap().len(), 1);
    }
}
