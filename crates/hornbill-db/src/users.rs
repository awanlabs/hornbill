use hornbill_core::UserId;
use sqlx::PgExecutor;

pub const DEV_USER_EMAIL: &str = "dev@hornbill.local";

/// Create (or fetch) the single local user used by `HORNBILL_AUTH_MODE=dev`.
pub async fn upsert_dev_user(executor: impl PgExecutor<'_>) -> Result<UserId, sqlx::Error> {
    sqlx::query_scalar!(
        r#"
        INSERT INTO users (id, email, display_name)
        VALUES ($1, $2, 'Developer')
        ON CONFLICT (email) DO UPDATE SET updated_at = now()
        RETURNING id AS "id: UserId"
        "#,
        UserId::generate() as UserId,
        DEV_USER_EMAIL,
    )
    .fetch_one(executor)
    .await
}
