use chrono::{DateTime, Utc};
use hornbill_core::{AssetId, AssetKind, AssetStatus, UserId};
use sqlx::PgExecutor;

/// An `assets` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRow {
    pub id: AssetId,
    pub owner_id: UserId,
    pub checksum: String,
    pub original_path: String,
    pub original_filename: String,
    pub mime: String,
    pub kind: AssetKind,
    pub size_bytes: i64,
    pub status: AssetStatus,
    pub error: Option<String>,
    pub duration_ms: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fps_num: Option<i32>,
    pub fps_den: Option<i32>,
    pub codec: Option<String>,
    pub has_audio: Option<bool>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// An `asset_files` row (a derived file: proxy, thumbnail, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFileRow {
    pub kind: String,
    pub path: String,
    pub mime: String,
    pub size_bytes: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

/// What is known about an original when it is ingested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAsset<'a> {
    pub id: AssetId,
    pub owner_id: UserId,
    pub checksum: &'a str,
    pub original_path: &'a str,
    pub original_filename: &'a str,
    pub mime: &'a str,
    pub kind: AssetKind,
    pub size_bytes: i64,
}

/// Insert a new asset. Returns `None` if the owner already has an asset with
/// this checksum (deduplication); look it up with [`find_by_checksum`].
pub async fn insert(
    executor: impl PgExecutor<'_>,
    asset: &NewAsset<'_>,
) -> Result<Option<AssetId>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"
        INSERT INTO assets (id, owner_id, checksum, original_path, original_filename, mime, kind, size_bytes)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        ON CONFLICT (owner_id, checksum) DO NOTHING
        RETURNING id AS "id: AssetId"
        "#,
        asset.id as AssetId,
        asset.owner_id as UserId,
        asset.checksum,
        asset.original_path,
        asset.original_filename,
        asset.mime,
        asset.kind as AssetKind,
        asset.size_bytes,
    )
    .fetch_optional(executor)
    .await
}

pub async fn find_by_checksum(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    checksum: &str,
) -> Result<Option<AssetId>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT id AS "id: AssetId" FROM assets WHERE owner_id = $1 AND checksum = $2"#,
        owner_id as UserId,
        checksum,
    )
    .fetch_optional(executor)
    .await
}

pub async fn get(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: AssetId,
) -> Result<Option<AssetRow>, sqlx::Error> {
    sqlx::query_as!(
        AssetRow,
        r#"
        SELECT id AS "id: AssetId", owner_id AS "owner_id: UserId", checksum, original_path,
               original_filename, mime, kind AS "kind: AssetKind", size_bytes,
               status AS "status: AssetStatus", error, duration_ms, width, height,
               fps_num, fps_den, codec, has_audio, created_at, updated_at
        FROM assets
        WHERE id = $1 AND owner_id = $2
        "#,
        id as AssetId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// The owner's assets, newest first.
pub async fn list(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
) -> Result<Vec<AssetRow>, sqlx::Error> {
    sqlx::query_as!(
        AssetRow,
        r#"
        SELECT id AS "id: AssetId", owner_id AS "owner_id: UserId", checksum, original_path,
               original_filename, mime, kind AS "kind: AssetKind", size_bytes,
               status AS "status: AssetStatus", error, duration_ms, width, height,
               fps_num, fps_den, codec, has_audio, created_at, updated_at
        FROM assets
        WHERE owner_id = $1
        ORDER BY created_at DESC
        "#,
        owner_id as UserId,
    )
    .fetch_all(executor)
    .await
}

pub async fn files(
    executor: impl PgExecutor<'_>,
    asset_id: AssetId,
) -> Result<Vec<AssetFileRow>, sqlx::Error> {
    sqlx::query_as!(
        AssetFileRow,
        r#"
        SELECT kind, path, mime, size_bytes, width, height
        FROM asset_files WHERE asset_id = $1 ORDER BY kind
        "#,
        asset_id as AssetId,
    )
    .fetch_all(executor)
    .await
}

/// Delete an asset (and, by cascade, its derived-file rows). Returns the
/// storage paths that belonged to it, so the caller can delete the bytes
/// after the transaction commits; `None` if the owner has no such asset.
pub async fn delete(
    executor: impl PgExecutor<'_> + Copy,
    owner_id: UserId,
    id: AssetId,
) -> Result<Option<Vec<String>>, sqlx::Error> {
    let derived = sqlx::query_scalar!(
        r#"
        SELECT f.path FROM asset_files f
        JOIN assets a ON a.id = f.asset_id
        WHERE a.id = $1 AND a.owner_id = $2
        "#,
        id as AssetId,
        owner_id as UserId,
    )
    .fetch_all(executor)
    .await?;
    let original = sqlx::query_scalar!(
        "DELETE FROM assets WHERE id = $1 AND owner_id = $2 RETURNING original_path",
        id as AssetId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await?;
    Ok(original.map(|original| {
        let mut paths = derived;
        paths.push(original);
        paths
    }))
}

/// Mark an asset ready (used by the media worker after probing).
pub async fn mark_ready(executor: impl PgExecutor<'_>, id: AssetId) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        "UPDATE assets SET status = 'ready', error = NULL, updated_at = now() WHERE id = $1",
        id as AssetId,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Mark an asset as permanently failed with a reason.
pub async fn mark_failed(
    executor: impl PgExecutor<'_>,
    id: AssetId,
    error: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        "UPDATE assets SET status = 'failed', error = $2, updated_at = now() WHERE id = $1",
        id as AssetId,
        error,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    use super::*;
    use crate::users::upsert_dev_user;

    const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    fn new_asset(owner: UserId, checksum: &str) -> NewAsset<'_> {
        NewAsset {
            id: AssetId::generate(),
            owner_id: owner,
            checksum,
            original_path: "library/u/9f/x.mp4",
            original_filename: "beach.mp4",
            mime: "video/mp4",
            kind: AssetKind::Video,
            size_bytes: 1024,
        }
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn same_checksum_deduplicates_per_owner(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let first = insert(&pool, &new_asset(owner, SHA))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(insert(&pool, &new_asset(owner, SHA)).await.unwrap(), None);
        assert_eq!(
            find_by_checksum(&pool, owner, SHA).await.unwrap(),
            Some(first)
        );

        let row = get(&pool, owner, first).await.unwrap().unwrap();
        assert_eq!(
            (row.kind, row.status),
            (AssetKind::Video, AssetStatus::Processing)
        );
        assert!(mark_ready(&pool, first).await.unwrap());
        assert_eq!(
            get(&pool, owner, first).await.unwrap().unwrap().status,
            AssetStatus::Ready
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn delete_returns_paths_and_is_owner_scoped(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = insert(&pool, &new_asset(owner, SHA))
            .await
            .unwrap()
            .unwrap();
        sqlx::query("INSERT INTO asset_files (asset_id, kind, path, mime, size_bytes) VALUES ($1, 'proxy', 'derived/p.mp4', 'video/mp4', 10)")
            .bind(id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(files(&pool, id).await.unwrap().len(), 1);

        assert_eq!(delete(&pool, UserId::generate(), id).await.unwrap(), None);
        let paths = delete(&pool, owner, id).await.unwrap().unwrap();
        assert_eq!(paths, ["derived/p.mp4", "library/u/9f/x.mp4"]);
        assert!(files(&pool, id).await.unwrap().is_empty());
        assert!(list(&pool, owner).await.unwrap().is_empty());
    }
}
