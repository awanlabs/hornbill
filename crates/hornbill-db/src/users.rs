use chrono::{DateTime, Utc};
use hornbill_core::UserId;
use sqlx::{PgConnection, PgExecutor};

pub const DEV_USER_EMAIL: &str = "dev@hornbill.local";

/// A `users` row. `password_hash` never leaves the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRow {
    pub id: UserId,
    pub email: String,
    pub display_name: String,
    pub password_hash: Option<String>,
    pub is_admin: bool,
    pub disabled_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// A new account. `email` must already be normalised (trimmed, lowercase).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewUser<'a> {
    pub email: &'a str,
    pub display_name: &'a str,
    pub password_hash: &'a str,
    pub is_admin: bool,
}

/// Admin edits to an account; `None` leaves a field unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserUpdate {
    pub display_name: Option<String>,
    pub is_admin: Option<bool>,
    pub disabled: Option<bool>,
    pub password_hash: Option<String>,
}

/// Lowercase and trim an email for storage and lookup.
#[must_use]
pub fn normalise_email(email: &str) -> String {
    email.trim().to_lowercase()
}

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

/// Whether any account that can log in exists. `false` means first run:
/// the setup screen should create the admin.
pub async fn any_accounts(executor: impl PgExecutor<'_>) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM users WHERE password_hash IS NOT NULL) AS "exists!""#
    )
    .fetch_one(executor)
    .await
}

/// Create an account. `None` if the email is taken.
pub async fn create(
    executor: impl PgExecutor<'_>,
    user: &NewUser<'_>,
) -> Result<Option<UserRow>, sqlx::Error> {
    sqlx::query_as!(
        UserRow,
        r#"
        INSERT INTO users (id, email, display_name, password_hash, is_admin)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (email) DO NOTHING
        RETURNING id AS "id: UserId", email, display_name, password_hash, is_admin,
                  disabled_at, created_at
        "#,
        UserId::generate() as UserId,
        user.email,
        user.display_name,
        user.password_hash,
        user.is_admin,
    )
    .fetch_optional(executor)
    .await
}

/// First-run setup: create the admin only if no account exists yet. The
/// advisory lock makes two simultaneous setup requests safe. `None` if
/// setup already happened. Call inside a transaction.
pub async fn create_first_admin(
    conn: &mut PgConnection,
    user: &NewUser<'_>,
) -> Result<Option<UserRow>, sqlx::Error> {
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtext('hornbill.first_admin'))")
        .execute(&mut *conn)
        .await?;
    if any_accounts(&mut *conn).await? {
        return Ok(None);
    }
    create(
        &mut *conn,
        &NewUser {
            is_admin: true,
            ..user.clone()
        },
    )
    .await
}

pub async fn find_by_email(
    executor: impl PgExecutor<'_>,
    email: &str,
) -> Result<Option<UserRow>, sqlx::Error> {
    sqlx::query_as!(
        UserRow,
        r#"
        SELECT id AS "id: UserId", email, display_name, password_hash, is_admin,
               disabled_at, created_at
        FROM users WHERE email = $1
        "#,
        normalise_email(email),
    )
    .fetch_optional(executor)
    .await
}

pub async fn get(
    executor: impl PgExecutor<'_>,
    id: UserId,
) -> Result<Option<UserRow>, sqlx::Error> {
    sqlx::query_as!(
        UserRow,
        r#"
        SELECT id AS "id: UserId", email, display_name, password_hash, is_admin,
               disabled_at, created_at
        FROM users WHERE id = $1
        "#,
        id as UserId,
    )
    .fetch_optional(executor)
    .await
}

/// All accounts that can log in, oldest first (the dev user is hidden).
pub async fn list(executor: impl PgExecutor<'_>) -> Result<Vec<UserRow>, sqlx::Error> {
    sqlx::query_as!(
        UserRow,
        r#"
        SELECT id AS "id: UserId", email, display_name, password_hash, is_admin,
               disabled_at, created_at
        FROM users WHERE password_hash IS NOT NULL
        ORDER BY created_at
        "#
    )
    .fetch_all(executor)
    .await
}

/// Apply admin edits. Returns the updated row, or `None` if not found.
pub async fn update(
    executor: impl PgExecutor<'_>,
    id: UserId,
    changes: &UserUpdate,
) -> Result<Option<UserRow>, sqlx::Error> {
    sqlx::query_as!(
        UserRow,
        r#"
        UPDATE users SET
            display_name  = COALESCE($2, display_name),
            is_admin      = COALESCE($3, is_admin),
            disabled_at   = CASE WHEN $4::boolean IS NULL THEN disabled_at
                                 WHEN $4 THEN COALESCE(disabled_at, now())
                                 ELSE NULL END,
            password_hash = COALESCE($5, password_hash),
            updated_at    = now()
        WHERE id = $1
        RETURNING id AS "id: UserId", email, display_name, password_hash, is_admin,
                  disabled_at, created_at
        "#,
        id as UserId,
        changes.display_name,
        changes.is_admin,
        changes.disabled,
        changes.password_hash,
    )
    .fetch_optional(executor)
    .await
}

/// Number of active admins (to refuse removing the last one).
pub async fn active_admin_count(executor: impl PgExecutor<'_>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM users WHERE is_admin AND disabled_at IS NULL AND password_hash IS NOT NULL"#
    )
    .fetch_one(executor)
    .await
}

/// Delete an account and (by cascade) everything it owns.
pub async fn delete(executor: impl PgExecutor<'_>, id: UserId) -> Result<bool, sqlx::Error> {
    let result = sqlx::query!("DELETE FROM users WHERE id = $1", id as UserId)
        .execute(executor)
        .await?;
    Ok(result.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    use super::*;

    fn account<'a>(email: &'a str, admin: bool) -> NewUser<'a> {
        NewUser {
            email,
            display_name: "Someone",
            password_hash: "$argon2id$fake",
            is_admin: admin,
        }
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn dev_user_upsert_is_idempotent_and_not_an_account(pool: PgPool) {
        let first = upsert_dev_user(&pool).await.unwrap();
        assert_eq!(first, upsert_dev_user(&pool).await.unwrap());
        assert!(!any_accounts(&pool).await.unwrap(), "dev user can't log in");
        assert!(list(&pool).await.unwrap().is_empty());
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn first_admin_only_once(pool: PgPool) {
        let mut tx = pool.begin().await.unwrap();
        let admin = create_first_admin(&mut tx, &account("boss@home.lan", false))
            .await
            .unwrap()
            .unwrap();
        tx.commit().await.unwrap();
        assert!(admin.is_admin, "first account is always admin");

        let mut tx = pool.begin().await.unwrap();
        assert!(
            create_first_admin(&mut tx, &account("second@home.lan", false))
                .await
                .unwrap()
                .is_none()
        );
        assert!(any_accounts(&pool).await.unwrap());
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn emails_are_unique_and_case_insensitive(pool: PgPool) {
        let created = create(&pool, &account(&normalise_email("  Mum@Home.LAN "), false))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(created.email, "mum@home.lan");
        assert!(
            create(&pool, &account("mum@home.lan", false))
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            find_by_email(&pool, "MUM@home.lan")
                .await
                .unwrap()
                .unwrap()
                .id,
            created.id
        );
        // The database refuses non-normalised emails outright.
        assert!(
            create(&pool, &account("Upper@Case.com", false))
                .await
                .is_err()
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn admin_edits_and_last_admin_count(pool: PgPool) {
        let admin = create(&pool, &account("a@x.lan", true))
            .await
            .unwrap()
            .unwrap();
        let kid = create(&pool, &account("k@x.lan", false))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active_admin_count(&pool).await.unwrap(), 1);

        let disabled = update(
            &pool,
            kid.id,
            &UserUpdate {
                disabled: Some(true),
                ..UserUpdate::default()
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert!(disabled.disabled_at.is_some());
        let renamed = update(
            &pool,
            kid.id,
            &UserUpdate {
                display_name: Some("Kiddo".into()),
                disabled: Some(false),
                ..UserUpdate::default()
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            (renamed.display_name.as_str(), renamed.disabled_at),
            ("Kiddo", None)
        );

        update(
            &pool,
            admin.id,
            &UserUpdate {
                is_admin: Some(false),
                ..UserUpdate::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(active_admin_count(&pool).await.unwrap(), 0);
        assert!(delete(&pool, kid.id).await.unwrap());
        assert_eq!(list(&pool).await.unwrap().len(), 1);
    }
}
