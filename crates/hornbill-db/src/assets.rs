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

/// One derived file of an asset owned by `owner_id`.
pub async fn file(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    asset_id: AssetId,
    kind: &str,
) -> Result<Option<AssetFileRow>, sqlx::Error> {
    sqlx::query_as!(
        AssetFileRow,
        r#"
        SELECT f.kind, f.path, f.mime, f.size_bytes, f.width, f.height
        FROM asset_files f JOIN assets a ON a.id = f.asset_id
        WHERE f.asset_id = $1 AND a.owner_id = $2 AND f.kind = $3
        "#,
        asset_id as AssetId,
        owner_id as UserId,
        kind,
    )
    .fetch_optional(executor)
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

/// Probe results for an asset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaInfoUpdate {
    pub duration_ms: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fps_num: Option<i32>,
    pub fps_den: Option<i32>,
    pub codec: Option<String>,
    pub has_audio: bool,
}

/// A derived file produced by the media worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAssetFile<'a> {
    pub asset_id: AssetId,
    pub kind: &'a str,
    pub path: &'a str,
    pub mime: &'a str,
    pub size_bytes: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

/// An asset by id, regardless of owner. For workers, which act on behalf
/// of the system; API handlers must use [`get`].
pub async fn get_by_id(
    executor: impl PgExecutor<'_>,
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
        WHERE id = $1
        "#,
        id as AssetId,
    )
    .fetch_optional(executor)
    .await
}

/// Store probe results and mark the asset ready. Returns `false` if the
/// asset no longer exists.
pub async fn set_media_info(
    executor: impl PgExecutor<'_>,
    id: AssetId,
    info: &MediaInfoUpdate,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        UPDATE assets
        SET duration_ms = $2, width = $3, height = $4, fps_num = $5, fps_den = $6,
            codec = $7, has_audio = $8, status = 'ready', error = NULL, updated_at = now()
        WHERE id = $1
        "#,
        id as AssetId,
        info.duration_ms,
        info.width,
        info.height,
        info.fps_num,
        info.fps_den,
        info.codec,
        info.has_audio,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Record a derived file, replacing an earlier one of the same kind.
/// Returns `false` if the asset no longer exists.
pub async fn upsert_file(
    executor: impl PgExecutor<'_>,
    file: &NewAssetFile<'_>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        r#"
        INSERT INTO asset_files (asset_id, kind, path, mime, size_bytes, width, height)
        SELECT $1, $2, $3, $4, $5, $6, $7
        WHERE EXISTS (SELECT 1 FROM assets WHERE id = $1)
        ON CONFLICT (asset_id, kind) DO UPDATE
        SET path = EXCLUDED.path, mime = EXCLUDED.mime, size_bytes = EXCLUDED.size_bytes,
            width = EXCLUDED.width, height = EXCLUDED.height, created_at = now()
        "#,
        file.asset_id as AssetId,
        file.kind,
        file.path,
        file.mime,
        file.size_bytes,
        file.width,
        file.height,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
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
    async fn probe_results_and_derived_files(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = insert(&pool, &new_asset(owner, SHA))
            .await
            .unwrap()
            .unwrap();
        let info = MediaInfoUpdate {
            duration_ms: Some(2000),
            width: Some(1080),
            height: Some(1920),
            fps_num: Some(30000),
            fps_den: Some(1001),
            codec: Some("h264".into()),
            has_audio: true,
        };
        assert!(set_media_info(&pool, id, &info).await.unwrap());
        let row = get_by_id(&pool, id).await.unwrap().unwrap();
        assert_eq!(row.status, AssetStatus::Ready);
        assert_eq!(
            (row.width, row.height, row.fps_num),
            (Some(1080), Some(1920), Some(30000))
        );

        let mut file = NewAssetFile {
            asset_id: id,
            kind: "thumbnail",
            path: "derived/a/thumbnail.jpg",
            mime: "image/jpeg",
            size_bytes: 100,
            width: Some(203),
            height: Some(360),
        };
        assert!(upsert_file(&pool, &file).await.unwrap());
        file.size_bytes = 200;
        assert!(upsert_file(&pool, &file).await.unwrap(), "re-run replaces");
        let files = files(&pool, id).await.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].size_bytes, 200);

        // Asset deleted while a job ran: nothing is recorded.
        delete(&pool, owner, id).await.unwrap();
        assert!(!upsert_file(&pool, &file).await.unwrap());
        assert!(!set_media_info(&pool, id, &info).await.unwrap());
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
