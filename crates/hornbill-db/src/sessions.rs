//! Browser sessions. Only `sha256(token)` is stored.

use chrono::{DateTime, Utc};
use hornbill_core::UserId;
use sqlx::PgExecutor;
use uuid::Uuid;

/// A valid session and the user it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSession {
    pub session_id: Uuid,
    pub user_id: UserId,
    pub is_admin: bool,
    pub expires_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

pub async fn create(
    executor: impl PgExecutor<'_>,
    user_id: UserId,
    token_hash: &[u8],
    user_agent: Option<&str>,
    expires_at: DateTime<Utc>,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar!(
        r#"
        INSERT INTO sessions (id, user_id, token_hash, user_agent, expires_at)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
        Uuid::now_v7(),
        user_id as UserId,
        token_hash,
        user_agent,
        expires_at,
    )
    .fetch_one(executor)
    .await
}

/// The session for a token hash, if it exists, hasn't expired, and its user
/// can still log in (not disabled, still has a password).
pub async fn find_active(
    executor: impl PgExecutor<'_>,
    token_hash: &[u8],
) -> Result<Option<ActiveSession>, sqlx::Error> {
    sqlx::query_as!(
        ActiveSession,
        r#"
        SELECT s.id AS session_id, u.id AS "user_id: UserId", u.is_admin,
               s.expires_at, s.last_seen_at
        FROM sessions s JOIN users u ON u.id = s.user_id
        WHERE s.token_hash = $1 AND s.expires_at > now()
          AND u.disabled_at IS NULL AND u.password_hash IS NOT NULL
        "#,
        token_hash,
    )
    .fetch_optional(executor)
    .await
}

/// Slide the expiry forward (callers throttle this to about once a day).
pub async fn touch(
    executor: impl PgExecutor<'_>,
    session_id: Uuid,
    expires_at: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE sessions SET last_seen_at = now(), expires_at = $2 WHERE id = $1",
        session_id,
        expires_at,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete_by_token(
    executor: impl PgExecutor<'_>,
    token_hash: &[u8],
) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM sessions WHERE token_hash = $1", token_hash)
        .execute(executor)
        .await?;
    Ok(())
}

/// Sign a user out everywhere, optionally keeping one session (the caller's).
pub async fn delete_for_user(
    executor: impl PgExecutor<'_>,
    user_id: UserId,
    keep: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query!(
        "DELETE FROM sessions WHERE user_id = $1 AND ($2::uuid IS NULL OR id <> $2)",
        user_id as UserId,
        keep,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected())
}

/// Remove expired sessions. Returns how many.
pub async fn delete_expired(executor: impl PgExecutor<'_>) -> Result<u64, sqlx::Error> {
    let result = sqlx::query!("DELETE FROM sessions WHERE expires_at <= now()")
        .execute(executor)
        .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use sqlx::PgPool;

    use super::*;
    use crate::users::{self, NewUser, UserUpdate};

    async fn user(pool: &PgPool, email: &str) -> UserId {
        users::create(
            pool,
            &NewUser {
                email,
                display_name: "U",
                password_hash: "$argon2id$fake",
                is_admin: false,
            },
        )
        .await
        .unwrap()
        .unwrap()
        .id
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn sessions_resolve_until_expired_disabled_or_deleted(pool: PgPool) {
        let id = user(&pool, "a@x.lan").await;
        let later = Utc::now() + Duration::days(30);
        create(&pool, id, b"hash-1", Some("Firefox"), later)
            .await
            .unwrap();

        let active = find_active(&pool, b"hash-1").await.unwrap().unwrap();
        assert_eq!(active.user_id, id);
        assert!(find_active(&pool, b"unknown").await.unwrap().is_none());

        // Disabled users' sessions stop working immediately.
        users::update(
            &pool,
            id,
            &UserUpdate {
                disabled: Some(true),
                ..UserUpdate::default()
            },
        )
        .await
        .unwrap();
        assert!(find_active(&pool, b"hash-1").await.unwrap().is_none());
        users::update(
            &pool,
            id,
            &UserUpdate {
                disabled: Some(false),
                ..UserUpdate::default()
            },
        )
        .await
        .unwrap();

        touch(&pool, active.session_id, Utc::now() - Duration::seconds(1))
            .await
            .unwrap();
        assert!(
            find_active(&pool, b"hash-1").await.unwrap().is_none(),
            "expired"
        );
        assert_eq!(delete_expired(&pool).await.unwrap(), 1);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn sign_out_everywhere_except_current(pool: PgPool) {
        let id = user(&pool, "a@x.lan").await;
        let later = Utc::now() + Duration::days(30);
        let current = create(&pool, id, b"current", None, later).await.unwrap();
        create(&pool, id, b"laptop", None, later).await.unwrap();
        create(&pool, id, b"phone", None, later).await.unwrap();

        assert_eq!(delete_for_user(&pool, id, Some(current)).await.unwrap(), 2);
        assert!(find_active(&pool, b"current").await.unwrap().is_some());
        delete_by_token(&pool, b"current").await.unwrap();
        assert!(find_active(&pool, b"current").await.unwrap().is_none());
    }
}
