use std::sync::Arc;

use hornbill_config::DEFAULT_MAX_UPLOAD_BYTES;
use hornbill_core::UserId;
use hornbill_storage::LocalFs;
use sqlx::PgPool;

use crate::upload_registry::UploadRegistry;

/// Shared by every request
#[derive(Debug, Clone)]
pub struct AppState {
    pub db: PgPool,
    pub storage: LocalFs,
    pub auth: Auth,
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
            uploads: Arc::new(UploadRegistry::default()),
            max_upload_bytes: DEFAULT_MAX_UPLOAD_BYTES,
        }
    }

    #[must_use]
    pub const fn with_max_upload_bytes(mut self, max_upload_bytes: u64) -> Self {
        self.max_upload_bytes = max_upload_bytes;
        self
    }
}

/// How requests are authenticated (from `HORNBILL_AUTH_MODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    /// Reject authenticated endpoints. Default until OIDC/API keys land.
    Disabled,
    /// Every request acts as this local development user.
    Dev(UserId),
}
