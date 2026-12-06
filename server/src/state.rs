use std::sync::Arc;
use std::time::Duration;

use hornbill_config::DEFAULT_MAX_UPLOAD_BYTES;
use hornbill_core::UserId;
use hornbill_storage::LocalFs;
use sqlx::PgPool;
use tokio::sync::Semaphore;

use crate::auth::rate_limit::LoginLimiter;
use crate::upload_registry::UploadRegistry;

/// Shared by every request. Cheap to clone (pool, paths and registries are
/// handles).
#[derive(Debug, Clone)]
pub struct AppState {
    pub db: PgPool,
    pub storage: LocalFs,
    pub auth: Auth,
    pub auth_settings: AuthSettings,
    /// Failed-login limiter (in memory: single API replica).
    pub login_limiter: Arc<LoginLimiter>,
    /// Bounds concurrent Argon2 work so unauthenticated logins can't
    /// exhaust the CPU (or the blocking thread pool).
    pub password_slots: Arc<Semaphore>,
    /// In-process state of uploads in progress (per-upload locks, hashers).
    pub uploads: Arc<UploadRegistry>,
    pub max_upload_bytes: u64,
}

impl AppState {
    #[must_use]
    pub fn new(db: PgPool, storage: LocalFs, auth: Auth) -> Self {
        Self {
            db,
            storage,
            auth,
            auth_settings: AuthSettings::default(),
            login_limiter: Arc::new(LoginLimiter::default()),
            password_slots: Arc::new(Semaphore::new(4)),
            uploads: Arc::new(UploadRegistry::default()),
            max_upload_bytes: DEFAULT_MAX_UPLOAD_BYTES,
        }
    }

    #[must_use]
    pub const fn with_max_upload_bytes(mut self, max_upload_bytes: u64) -> Self {
        self.max_upload_bytes = max_upload_bytes;
        self
    }

    #[must_use]
    pub fn with_auth_settings(mut self, auth_settings: AuthSettings) -> Self {
        self.auth_settings = auth_settings;
        self
    }

    #[must_use]
    pub fn with_login_limiter(mut self, limiter: LoginLimiter) -> Self {
        self.login_limiter = Arc::new(limiter);
        self
    }
}

/// How requests are authenticated (from `HORNBILL_AUTH_MODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    /// Local accounts: session cookies and API keys.
    Local,
    /// Every request acts as this local development user (an admin).
    Dev(UserId),
}

/// Session and CSRF settings.
#[derive(Debug, Clone)]
pub struct AuthSettings {
    /// Public origin of the web app; enables the CSRF origin check.
    pub public_url: Option<String>,
    pub cookie_secure: bool,
    /// How long a session lasts without activity.
    pub session_ttl: Duration,
}

impl Default for AuthSettings {
    fn default() -> Self {
        Self {
            public_url: None,
            cookie_secure: true,
            session_ttl: Duration::from_secs(30 * 24 * 60 * 60),
        }
    }
}
