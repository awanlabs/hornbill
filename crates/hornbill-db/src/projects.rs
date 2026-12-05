use chrono::{DateTime, Utc};
use hornbill_core::{ProjectId, UserId};
use serde_json::Value;
use sqlx::{PgConnection, PgExecutor};

/// How many document revisions to keep per project. The editor autosaves
/// shortly after every change, so without pruning revisions grow without
/// bound. Older revisions are deleted on save.
pub const REVISIONS_TO_KEEP: i32 = 50;

/// A `projects` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRow {
    pub id: ProjectId,
    pub owner_id: UserId,
    pub name: String,
    pub version: i32,
    pub fps_num: Option<i32>,
    pub fps_den: Option<i32>,
    pub canvas_width: Option<i32>,
    pub canvas_height: Option<i32>,
    pub duration_ticks: Option<i64>,
    pub thumbnail: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Listing columns derived from a document, written on every save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSummary {
    pub name: String,
    pub fps_num: i32,
    pub fps_den: i32,
    pub canvas_width: i32,
    pub canvas_height: i32,
    pub duration_ticks: i64,
    pub thumbnail: Option<String>,
}

/// Result of an optimistic-lock save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Saved as this new version.
    Saved { version: i32 },
    /// Someone saved first; the caller's base version is stale.
    Conflict { current_version: i32 },
    /// No such project for this owner.
    NotFound,
}

/// Insert a project. Returns `None` if the id is already taken (by any
/// owner): clients may choose their own ids, so this is an expected outcome,
/// not an error.
pub async fn insert(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    owner_id: UserId,
    name: &str,
) -> Result<Option<ProjectRow>, sqlx::Error> {
    sqlx::query_as!(
        ProjectRow,
        r#"
        INSERT INTO projects (id, owner_id, name)
        VALUES ($1, $2, $3)
        ON CONFLICT (id) DO NOTHING
        RETURNING id AS "id: ProjectId", owner_id AS "owner_id: UserId", name, version,
                  fps_num, fps_den, canvas_width, canvas_height, duration_ticks, thumbnail,
                  created_at, updated_at
        "#,
        id as ProjectId,
        owner_id as UserId,
        name,
    )
    .fetch_optional(executor)
    .await
}

pub async fn get(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: ProjectId,
) -> Result<Option<ProjectRow>, sqlx::Error> {
    sqlx::query_as!(
        ProjectRow,
        r#"
        SELECT id AS "id: ProjectId", owner_id AS "owner_id: UserId", name, version,
               fps_num, fps_den, canvas_width, canvas_height, duration_ticks, thumbnail,
               created_at, updated_at
        FROM projects
        WHERE id = $1 AND owner_id = $2
        "#,
        id as ProjectId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// The owner's projects, most recently updated first.
pub async fn list(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
) -> Result<Vec<ProjectRow>, sqlx::Error> {
    sqlx::query_as!(
        ProjectRow,
        r#"
        SELECT id AS "id: ProjectId", owner_id AS "owner_id: UserId", name, version,
               fps_num, fps_den, canvas_width, canvas_height, duration_ticks, thumbnail,
               created_at, updated_at
        FROM projects
        WHERE owner_id = $1
        ORDER BY updated_at DESC
        "#,
        owner_id as UserId,
    )
    .fetch_all(executor)
    .await
}

/// Delete a project and (by cascade) its revisions. Returns `false` if the
/// owner has no such project.
pub async fn delete(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: ProjectId,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        "DELETE FROM projects WHERE id = $1 AND owner_id = $2",
        id as ProjectId,
        owner_id as UserId,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// The document stored for `version`, if any.
pub async fn document(
    executor: impl PgExecutor<'_>,
    project_id: ProjectId,
    version: i32,
) -> Result<Option<Value>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT document FROM project_revisions WHERE project_id = $1 AND version = $2",
        project_id as ProjectId,
        version,
    )
    .fetch_optional(executor)
    .await
}

/// Save a new document revision if `base_version` is still current, then
/// prune revisions beyond [`REVISIONS_TO_KEEP`].
///
/// Runs several statements; call it inside a transaction so the version bump,
/// the revision insert and the pruning commit together.
pub async fn save_document(
    conn: &mut PgConnection,
    owner_id: UserId,
    project_id: ProjectId,
    base_version: i32,
    document: &Value,
    summary: &DocumentSummary,
) -> Result<SaveOutcome, sqlx::Error> {
    let saved = sqlx::query_scalar!(
        r#"
        UPDATE projects
        SET version = version + 1,
            name = $4, fps_num = $5, fps_den = $6,
            canvas_width = $7, canvas_height = $8, duration_ticks = $9,
            thumbnail = $10,
            updated_at = now()
        WHERE id = $1 AND owner_id = $2 AND version = $3
        RETURNING version
        "#,
        project_id as ProjectId,
        owner_id as UserId,
        base_version,
        summary.name,
        summary.fps_num,
        summary.fps_den,
        summary.canvas_width,
        summary.canvas_height,
        summary.duration_ticks,
        summary.thumbnail,
    )
    .fetch_optional(&mut *conn)
    .await?;

    let Some(version) = saved else {
        let current = sqlx::query_scalar!(
            "SELECT version FROM projects WHERE id = $1 AND owner_id = $2",
            project_id as ProjectId,
            owner_id as UserId,
        )
        .fetch_optional(&mut *conn)
        .await?;
        return Ok(current.map_or(SaveOutcome::NotFound, |current_version| {
            SaveOutcome::Conflict { current_version }
        }));
    };

    sqlx::query!(
        r#"
        INSERT INTO project_revisions (project_id, version, document, author_id)
        VALUES ($1, $2, $3, $4)
        "#,
        project_id as ProjectId,
        version,
        document,
        owner_id as UserId,
    )
    .execute(&mut *conn)
    .await?;

    sqlx::query!(
        "DELETE FROM project_revisions WHERE project_id = $1 AND version <= $2",
        project_id as ProjectId,
        version - REVISIONS_TO_KEEP,
    )
    .execute(&mut *conn)
    .await?;

    Ok(SaveOutcome::Saved { version })
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use sqlx::PgPool;

    use super::*;
    use crate::users::upsert_dev_user;

    fn summary(name: &str) -> DocumentSummary {
        DocumentSummary {
            name: name.to_owned(),
            fps_num: 30,
            fps_den: 1,
            canvas_width: 1920,
            canvas_height: 1080,
            duration_ticks: 120_000,
            thumbnail: Some("data:image/png;base64,AAAA".to_owned()),
        }
    }

    async fn save(pool: &PgPool, owner: UserId, id: ProjectId, base: i32) -> SaveOutcome {
        let mut tx = pool.begin().await.unwrap();
        let outcome = save_document(
            &mut tx,
            owner,
            id,
            base,
            &json!({ "v": base + 1 }),
            &summary("Trip"),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        outcome
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn save_uses_optimistic_locking(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = ProjectId::generate();
        let created = insert(&pool, id, owner, "Draft").await.unwrap().unwrap();
        assert_eq!(created.version, 0);

        assert_eq!(
            save(&pool, owner, id, 0).await,
            SaveOutcome::Saved { version: 1 }
        );
        // A second client still holding version 0 loses.
        assert_eq!(
            save(&pool, owner, id, 0).await,
            SaveOutcome::Conflict { current_version: 1 }
        );

        let row = get(&pool, owner, id).await.unwrap().unwrap();
        assert_eq!((row.version, row.name.as_str()), (1, "Trip"));
        assert_eq!(row.duration_ticks, Some(120_000));
        assert_eq!(row.thumbnail.as_deref(), Some("data:image/png;base64,AAAA"));
        assert_eq!(
            document(&pool, id, 1).await.unwrap(),
            Some(json!({ "v": 1 }))
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn insert_reports_taken_ids(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = ProjectId::generate();
        assert!(insert(&pool, id, owner, "First").await.unwrap().is_some());
        assert!(insert(&pool, id, owner, "Again").await.unwrap().is_none());
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn old_revisions_are_pruned(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = ProjectId::generate();
        insert(&pool, id, owner, "Busy").await.unwrap();
        let total = REVISIONS_TO_KEEP + 5;
        for base in 0..total {
            assert_eq!(
                save(&pool, owner, id, base).await,
                SaveOutcome::Saved { version: base + 1 }
            );
        }
        let (count, oldest): (i64, i32) = sqlx::query_as(
            "SELECT count(*), min(version) FROM project_revisions WHERE project_id = $1",
        )
        .bind(id.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, i64::from(REVISIONS_TO_KEEP));
        assert_eq!(oldest, total - REVISIONS_TO_KEEP + 1);
        assert!(
            document(&pool, id, total).await.unwrap().is_some(),
            "latest kept"
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn projects_are_scoped_to_their_owner(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = ProjectId::generate();
        insert(&pool, id, owner, "Mine").await.unwrap();

        let stranger = UserId::generate();
        assert_eq!(get(&pool, stranger, id).await.unwrap(), None);
        assert!(list(&pool, stranger).await.unwrap().is_empty());
        assert!(!delete(&pool, stranger, id).await.unwrap());

        let mut tx = pool.begin().await.unwrap();
        let outcome = save_document(&mut tx, stranger, id, 0, &json!({}), &summary("x"))
            .await
            .unwrap();
        assert_eq!(outcome, SaveOutcome::NotFound);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn delete_removes_project_and_revisions(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = ProjectId::generate();
        insert(&pool, id, owner, "Gone soon").await.unwrap();
        save(&pool, owner, id, 0).await;

        assert!(delete(&pool, owner, id).await.unwrap());
        assert_eq!(get(&pool, owner, id).await.unwrap(), None);
        assert_eq!(document(&pool, id, 1).await.unwrap(), None);
        assert!(
            !delete(&pool, owner, id).await.unwrap(),
            "second delete is a no-op"
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn dev_user_upsert_is_idempotent(pool: PgPool) {
        let first = upsert_dev_user(&pool).await.unwrap();
        let second = upsert_dev_user(&pool).await.unwrap();
        assert_eq!(first, second);
    }
}
