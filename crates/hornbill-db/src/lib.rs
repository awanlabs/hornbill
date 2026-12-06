//! Postgres access for Hornbill: connection pool, embedded migrations and
//! repositories.
//!
//! Repositories are plain async functions that take an executor (`&PgPool`
//! or `&mut PgConnection` inside a transaction), so callers decide the
//! transaction boundary. Queries use `sqlx::query!` macros, checked at compile
//! time against `.sqlx/` (offline) or `DATABASE_URL`.

use std::time::Duration;

use sqlx::postgres::{PgPool, PgPoolOptions};

pub mod api_keys;
pub mod assets;
pub mod exports;
pub mod project_media;
pub mod projects;
pub mod render_tokens;
pub mod sessions;
pub mod transcriptions;
pub mod uploads;
pub mod users;

pub use sqlx::PgPool as Pool;
pub use sqlx::{Error, PgConnection, Postgres, Transaction};

/// Versioned migrations from `crates/hornbill-db/migrations`, embedded at
/// compile time.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Open a connection pool.
pub async fn connect(database_url: &str, max_connections: u32) -> Result<PgPool, Error> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await
}

/// Apply pending migrations.
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    MIGRATOR.run(pool).await
}

/// Cheap liveness check for `/api/health`.
pub async fn ping(pool: &PgPool) -> Result<(), Error> {
    sqlx::query("SELECT 1").execute(pool).await.map(|_| ())
}
