//! Which assets a project uses, keyed by the editor's media ids.

use chrono::{DateTime, Utc};
use hornbill_core::{AssetId, ProjectId, UserId};
use sqlx::PgExecutor;

use crate::assets::AssetRow;

/// Result of linking media to a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkOutcome {
    Linked,
    /// The project or the asset doesn't exist or isn't the owner's.
    NotFound,
}

/// A project's media entry with its asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMediaRow {
    pub media_id: String,
    pub linked_at: DateTime<Utc>,
    pub asset: AssetRow,
}

/// Link (or re-link) `media_id` in a project to an asset. Both must belong to
/// `owner_id`. Idempotent; re-linking to a different asset replaces it.
pub async fn link(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    project_id: ProjectId,
    media_id: &str,
    asset_id: AssetId,
) -> Result<LinkOutcome, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        INSERT INTO project_media (project_id, media_id, asset_id)
        SELECT p.id, $3, a.id
        FROM projects p, assets a
        WHERE p.id = $1 AND p.owner_id = $4 AND a.id = $2 AND a.owner_id = $4
        ON CONFLICT (project_id, media_id) DO UPDATE SET asset_id = EXCLUDED.asset_id
        "#,
        project_id as ProjectId,
        asset_id as AssetId,
        media_id,
        owner_id as UserId,
    )
    .execute(executor)
    .await?;
    Ok(if result.rows_affected() == 1 {
        LinkOutcome::Linked
    } else {
        LinkOutcome::NotFound
    })
}

/// Remove a media entry from a project. Returns `false` if there was none
/// (or the project isn't the owner's).
pub async fn unlink(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    project_id: ProjectId,
    media_id: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        DELETE FROM project_media m
        USING projects p
        WHERE m.project_id = p.id AND p.id = $1 AND p.owner_id = $2 AND m.media_id = $3
        "#,
        project_id as ProjectId,
        owner_id as UserId,
        media_id,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// A project's media with their assets, in the order they were linked.
pub async fn list(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    project_id: ProjectId,
) -> Result<Vec<ProjectMediaRow>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"
        SELECT m.media_id, m.created_at AS linked_at,
               a.id AS "id: AssetId", a.owner_id AS "owner_id: UserId", a.checksum,
               a.original_path, a.original_filename, a.mime,
               a.kind AS "kind: hornbill_core::AssetKind", a.size_bytes,
               a.status AS "status: hornbill_core::AssetStatus", a.error, a.duration_ms,
               a.width, a.height, a.fps_num, a.fps_den, a.codec, a.has_audio,
               a.created_at, a.updated_at
        FROM project_media m
        JOIN projects p ON p.id = m.project_id
        JOIN assets a ON a.id = m.asset_id
        WHERE m.project_id = $1 AND p.owner_id = $2
        ORDER BY m.created_at, m.media_id
        "#,
        project_id as ProjectId,
        owner_id as UserId,
    )
    .fetch_all(executor)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| ProjectMediaRow {
            media_id: r.media_id,
            linked_at: r.linked_at,
            asset: AssetRow {
                id: r.id,
                owner_id: r.owner_id,
                checksum: r.checksum,
                original_path: r.original_path,
                original_filename: r.original_filename,
                mime: r.mime,
                kind: r.kind,
                size_bytes: r.size_bytes,
                status: r.status,
                error: r.error,
                duration_ms: r.duration_ms,
                width: r.width,
                height: r.height,
                fps_num: r.fps_num,
                fps_den: r.fps_den,
                codec: r.codec,
                has_audio: r.has_audio,
                created_at: r.created_at,
                updated_at: r.updated_at,
            },
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use hornbill_core::AssetKind;
    use sqlx::PgPool;

    use super::*;
    use crate::assets::{self, NewAsset};
    use crate::projects;
    use crate::users::upsert_dev_user;

    async fn asset(pool: &PgPool, owner: UserId, checksum: &str) -> AssetId {
        assets::insert(
            pool,
            &NewAsset {
                id: AssetId::generate(),
                owner_id: owner,
                checksum,
                original_path: "library/x.mp4",
                original_filename: "clip.mp4",
                mime: "video/mp4",
                kind: AssetKind::Video,
                size_bytes: 1,
            },
        )
        .await
        .unwrap()
        .unwrap()
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn link_list_relink_unlink(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let project = ProjectId::generate();
        projects::insert(&pool, project, owner, "P").await.unwrap();
        let (first, second) = (asset(&pool, owner, A).await, asset(&pool, owner, B).await);

        assert_eq!(
            link(&pool, owner, project, "media-1", first).await.unwrap(),
            LinkOutcome::Linked
        );
        assert_eq!(
            link(&pool, owner, project, "media-1", first).await.unwrap(),
            LinkOutcome::Linked,
            "idempotent"
        );
        link(&pool, owner, project, "media-2", second)
            .await
            .unwrap();
        let rows = list(&pool, owner, project).await.unwrap();
        assert_eq!(
            rows.iter().map(|r| r.media_id.as_str()).collect::<Vec<_>>(),
            ["media-1", "media-2"]
        );
        assert_eq!(rows[0].asset.id, first);

        // Re-link replaces the asset behind a media id.
        link(&pool, owner, project, "media-1", second)
            .await
            .unwrap();
        assert_eq!(
            list(&pool, owner, project).await.unwrap()[0].asset.id,
            second
        );

        assert!(unlink(&pool, owner, project, "media-1").await.unwrap());
        assert!(!unlink(&pool, owner, project, "media-1").await.unwrap());
        assert_eq!(list(&pool, owner, project).await.unwrap().len(), 1);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn cannot_link_other_peoples_projects_or_assets(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let stranger = UserId::generate();
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, 'x@y', 'X')")
            .bind(stranger.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        let project = ProjectId::generate();
        projects::insert(&pool, project, owner, "P").await.unwrap();
        let theirs = asset(&pool, stranger, A).await;
        let mine = asset(&pool, owner, B).await;

        assert_eq!(
            link(&pool, owner, project, "m", theirs).await.unwrap(),
            LinkOutcome::NotFound
        );
        assert_eq!(
            link(&pool, stranger, project, "m", mine).await.unwrap(),
            LinkOutcome::NotFound
        );
        assert!(list(&pool, stranger, project).await.unwrap().is_empty());
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn deleting_an_asset_or_project_removes_links(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let project = ProjectId::generate();
        projects::insert(&pool, project, owner, "P").await.unwrap();
        let id = asset(&pool, owner, A).await;
        link(&pool, owner, project, "m", id).await.unwrap();

        assets::delete(&pool, owner, id).await.unwrap();
        assert!(list(&pool, owner, project).await.unwrap().is_empty());
    }
}
