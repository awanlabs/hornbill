use hornbill_core::UserId;
use hornbill_storage::LocalFs;
use sqlx::PgPool;

/// Shared by every request. Cheap to clone (pool and paths are handles).
#[derive(Debug, Clone)]
pub struct AppState {
    pub db: PgPool,
    pub storage: LocalFs,
    pub auth: Auth,
}

/// How requests are authenticated (from `HORNBILL_AUTH_MODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    /// Reject authenticated endpoints. Default until OIDC/API keys land.
    Disabled,
    /// Every request acts as this local development user.
    Dev(UserId),
}
