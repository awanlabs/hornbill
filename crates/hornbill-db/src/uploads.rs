use chrono::{DateTime, Utc};
use hornbill_core::{AssetId, UploadId, UserId};
use sqlx::PgExecutor;

/// An `uploads` row: a resumable upload in progress (or just finished).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRow {
    pub id: UploadId,
    pub owner_id: UserId,
    pub length: i64,
    pub received_bytes: i64,
    pub filename: String,
    pub mime: String,
    pub asset_id: Option<AssetId>,
    pub expires_at: DateTime<Utc>,
}

pub async fn create(
    executor: impl PgExecutor<'_>,
    id: UploadId,
    owner_id: UserId,
    length: i64,
    filename: &str,
    mime: &str,
    expires_at: DateTime<Utc>,
) -> Result<UploadRow, sqlx::Error> {
    sqlx::query_as!(
        UploadRow,
        r#"
        INSERT INTO uploads (id, owner_id, length, filename, mime, expires_at)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id AS "id: UploadId", owner_id AS "owner_id: UserId", length, received_bytes,
                  filename, mime, asset_id AS "asset_id: AssetId", expires_at
        "#,
        id as UploadId,
        owner_id as UserId,
        length,
        filename,
        mime,
        expires_at,
    )
    .fetch_one(executor)
    .await
}

/// An unexpired upload owned by `owner_id`.
pub async fn get(
    executor: impl PgExecutor<'_>,
    owner_id: UserId,
    id: UploadId,
) -> Result<Option<UploadRow>, sqlx::Error> {
    sqlx::query_as!(
        UploadRow,
        r#"
        SELECT id AS "id: UploadId", owner_id AS "owner_id: UserId", length, received_bytes,
               filename, mime, asset_id AS "asset_id: AssetId", expires_at
        FROM uploads
        WHERE id = $1 AND owner_id = $2 AND expires_at > now()
        "#,
        id as UploadId,
        owner_id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// Record progress and push the expiry out (uploads expire after inactivity).
pub async fn set_received(
    executor: impl PgExecutor<'_>,
    id: UploadId,
    received_bytes: i64,
    expires_at: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE uploads SET received_bytes = $2, expires_at = $3, updated_at = now() WHERE id = $1",
        id as UploadId,
        received_bytes,
        expires_at,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Link a completed upload to the asset it became.
pub async fn set_asset(
    executor: impl PgExecutor<'_>,
    id: UploadId,
    asset_id: AssetId,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE uploads SET asset_id = $2, updated_at = now() WHERE id = $1",
        id as UploadId,
        asset_id as AssetId,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete(executor: impl PgExecutor<'_>, id: UploadId) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM uploads WHERE id = $1", id as UploadId)
        .execute(executor)
        .await?;
    Ok(())
}

/// Delete expired uploads and return their ids, so the caller can remove the
/// staged files. Finished uploads (with an asset) have no staged file left
/// and are deleted too.
pub async fn delete_expired(executor: impl PgExecutor<'_>) -> Result<Vec<UploadId>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"DELETE FROM uploads WHERE expires_at <= now() RETURNING id AS "id: UploadId""#
    )
    .fetch_all(executor)
    .await
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use sqlx::PgPool;

    use super::*;
    use crate::users::upsert_dev_user;

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn progress_expiry_and_scoping(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = UploadId::generate();
        let soon = Utc::now() + Duration::hours(1);
        create(&pool, id, owner, 100, "clip.mp4", "video/mp4", soon)
            .await
            .unwrap();

        set_received(&pool, id, 40, soon).await.unwrap();
        let row = get(&pool, owner, id).await.unwrap().unwrap();
        assert_eq!((row.received_bytes, row.length), (40, 100));
        assert_eq!(get(&pool, UserId::generate(), id).await.unwrap(), None);

        // Expired uploads are invisible and get swept.
        set_received(&pool, id, 40, Utc::now() - Duration::seconds(1))
            .await
            .unwrap();
        assert_eq!(get(&pool, owner, id).await.unwrap(), None);
        assert_eq!(delete_expired(&pool).await.unwrap(), [id]);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn received_bytes_cannot_exceed_length(pool: PgPool) {
        let owner = upsert_dev_user(&pool).await.unwrap();
        let id = UploadId::generate();
        create(
            &pool,
            id,
            owner,
            10,
            "a.png",
            "image/png",
            Utc::now() + Duration::hours(1),
        )
        .await
        .unwrap();
        assert!(set_received(&pool, id, 11, Utc::now()).await.is_err());
    }
}
