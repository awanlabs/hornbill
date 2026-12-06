//! API keys. Only `sha256(key)` is stored; `prefix` is shown to users.

use chrono::{DateTime, Utc};
use hornbill_core::UserId;
use sqlx::PgExecutor;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKeyRow {
    pub id: Uuid,
    pub name: String,
    pub prefix: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// The owner of a valid key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyOwner {
    pub key_id: Uuid,
    pub user_id: UserId,
    pub is_admin: bool,
}

pub async fn create(
    executor: impl PgExecutor<'_>,
    user_id: UserId,
    name: &str,
    prefix: &str,
    key_hash: &[u8],
) -> Result<ApiKeyRow, sqlx::Error> {
    sqlx::query_as!(
        ApiKeyRow,
        r#"
        INSERT INTO api_keys (id, user_id, name, prefix, key_hash)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id, name, prefix, last_used_at, created_at
        "#,
        Uuid::now_v7(),
        user_id as UserId,
        name,
        prefix,
        key_hash,
    )
    .fetch_one(executor)
    .await
}

pub async fn list(
    executor: impl PgExecutor<'_>,
    user_id: UserId,
) -> Result<Vec<ApiKeyRow>, sqlx::Error> {
    sqlx::query_as!(
        ApiKeyRow,
        r#"
        SELECT id, name, prefix, last_used_at, created_at
        FROM api_keys WHERE user_id = $1 ORDER BY created_at
        "#,
        user_id as UserId,
    )
    .fetch_all(executor)
    .await
}

pub async fn delete(
    executor: impl PgExecutor<'_>,
    user_id: UserId,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!(
        "DELETE FROM api_keys WHERE id = $1 AND user_id = $2",
        id,
        user_id as UserId,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// The owner of a key hash, if the key exists and its user can log in.
pub async fn find_owner(
    executor: impl PgExecutor<'_>,
    key_hash: &[u8],
) -> Result<Option<KeyOwner>, sqlx::Error> {
    sqlx::query_as!(
        KeyOwner,
        r#"
        SELECT k.id AS key_id, u.id AS "user_id: UserId", u.is_admin
        FROM api_keys k JOIN users u ON u.id = k.user_id
        WHERE k.key_hash = $1 AND u.disabled_at IS NULL AND u.password_hash IS NOT NULL
        "#,
        key_hash,
    )
    .fetch_optional(executor)
    .await
}

/// Record use, at most once a minute per key (avoids a write per request).
pub async fn touch(executor: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        r#"
        UPDATE api_keys SET last_used_at = now()
        WHERE id = $1 AND (last_used_at IS NULL OR last_used_at < now() - interval '1 minute')
        "#,
        id,
    )
    .execute(executor)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    use super::*;
    use crate::users::{self, NewUser, UserUpdate};

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn keys_resolve_to_active_owners_and_are_scoped(pool: PgPool) {
        let owner = users::create(
            &pool,
            &NewUser {
                email: "a@x.lan",
                display_name: "A",
                password_hash: "$argon2id$fake",
                is_admin: true,
            },
        )
        .await
        .unwrap()
        .unwrap()
        .id;
        let key = create(&pool, owner, "laptop script", "hbk_abcdefgh", b"key-hash")
            .await
            .unwrap();

        let found = find_owner(&pool, b"key-hash").await.unwrap().unwrap();
        assert_eq!(
            (found.user_id, found.is_admin, found.key_id),
            (owner, true, key.id)
        );
        touch(&pool, key.id).await.unwrap();
        assert!(list(&pool, owner).await.unwrap()[0].last_used_at.is_some());

        users::update(
            &pool,
            owner,
            &UserUpdate {
                disabled: Some(true),
                ..UserUpdate::default()
            },
        )
        .await
        .unwrap();
        assert!(
            find_owner(&pool, b"key-hash").await.unwrap().is_none(),
            "disabled users' keys stop working"
        );

        assert!(
            !delete(&pool, UserId::generate(), key.id).await.unwrap(),
            "only the owner can delete"
        );
        assert!(delete(&pool, owner, key.id).await.unwrap());
        assert!(list(&pool, owner).await.unwrap().is_empty());
    }
}
