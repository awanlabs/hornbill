//! Render tokens: short-lived, read-only credentials that let the chrome
//! render engine's headless browser load an export's media through the API
//! as the export's owner. Only sha256(token) is stored; a token stops working
//! when it expires or its export is no longer queued/rendering.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use chrono::{DateTime, Utc};
use hornbill_core::{ExportId, UserId};
use sha2::{Digest, Sha256};
use sqlx::PgExecutor;

/// Prefix that makes render tokens recognisable in logs and scanners.
pub const PREFIX: &str = "hbr_";

#[derive(Debug, thiserror::Error)]
pub enum RenderTokenError {
    #[error("no randomness available: {0}")]
    Random(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Create a token for `export_id`, valid until `expires_at`. Returns the
/// token itself (shown once, never stored).
pub async fn issue(
    executor: impl PgExecutor<'_>,
    export_id: ExportId,
    owner_id: UserId,
    expires_at: DateTime<Utc>,
) -> Result<String, RenderTokenError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|err| RenderTokenError::Random(err.to_string()))?;
    let token = format!("{PREFIX}{}", B64.encode(bytes));
    sqlx::query!(
        r#"
        INSERT INTO render_tokens (token_hash, export_id, owner_id, expires_at)
        VALUES ($1, $2, $3, $4)
        "#,
        hash(&token),
        export_id as ExportId,
        owner_id as UserId,
        expires_at,
    )
    .execute(executor)
    .await?;
    Ok(token)
}

/// The owner a token acts for, if it is valid: not expired, and its export is
/// still queued or rendering.
pub async fn find_owner(
    executor: impl PgExecutor<'_>,
    token: &str,
) -> Result<Option<UserId>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"
        SELECT t.owner_id AS "owner_id: UserId"
        FROM render_tokens t JOIN exports e ON e.id = t.export_id
        WHERE t.token_hash = $1 AND t.expires_at > now()
          AND e.status IN ('queued', 'rendering')
        "#,
        hash(token),
    )
    .fetch_optional(executor)
    .await
}

/// Revoke an export's tokens (after rendering).
pub async fn revoke_for_export(
    executor: impl PgExecutor<'_>,
    export_id: ExportId,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM render_tokens WHERE export_id = $1",
        export_id as ExportId
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Remove expired tokens. Returns how many.
pub async fn delete_expired(executor: impl PgExecutor<'_>) -> Result<u64, sqlx::Error> {
    let result = sqlx::query!("DELETE FROM render_tokens WHERE expires_at <= now()")
        .execute(executor)
        .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use hornbill_core::{ExportPreset, ProjectId};
    use serde_json::json;
    use sqlx::PgPool;

    use super::*;
    use crate::exports::{self, NewExport};
    use crate::{projects, users};

    async fn export(pool: &PgPool) -> (UserId, ExportId) {
        let owner = users::upsert_dev_user(pool).await.unwrap();
        let project = projects::insert(pool, ProjectId::generate(), owner, "P")
            .await
            .unwrap()
            .unwrap()
            .id;
        let id = ExportId::generate();
        exports::insert(
            pool,
            &NewExport {
                id,
                owner_id: owner,
                project_id: project,
                project_version: 1,
                document: &json!({}),
                preset: ExportPreset::default(),
                engine: None,
                encoder: None,
            },
        )
        .await
        .unwrap();
        (owner, id)
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn tokens_act_for_the_owner_while_the_export_is_active(pool: PgPool) {
        let (owner, id) = export(&pool).await;
        let token = issue(&pool, id, owner, Utc::now() + Duration::hours(1))
            .await
            .unwrap();
        assert!(token.starts_with("hbr_"));
        assert_eq!(find_owner(&pool, &token).await.unwrap(), Some(owner));
        assert_eq!(find_owner(&pool, "hbr_forged").await.unwrap(), None);

        exports::cancel(&pool, owner, id).await.unwrap();
        assert_eq!(
            find_owner(&pool, &token).await.unwrap(),
            None,
            "dead once the export stops"
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn tokens_expire_and_can_be_revoked(pool: PgPool) {
        let (owner, id) = export(&pool).await;
        let expired = issue(&pool, id, owner, Utc::now() - Duration::seconds(1))
            .await
            .unwrap();
        assert_eq!(find_owner(&pool, &expired).await.unwrap(), None);
        assert_eq!(delete_expired(&pool).await.unwrap(), 1);

        let live = issue(&pool, id, owner, Utc::now() + Duration::hours(1))
            .await
            .unwrap();
        revoke_for_export(&pool, id).await.unwrap();
        assert_eq!(find_owner(&pool, &live).await.unwrap(), None);
    }
}
