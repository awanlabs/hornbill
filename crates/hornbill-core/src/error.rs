use thiserror::Error;

/// Errors from parsing domain values.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    #[error("unknown job kind: {0:?}")]
    UnknownJobKind(String),
    #[error("unknown worker role: {0:?} (expected server, media, render or ml)")]
    UnknownWorkerRole(String),
    #[error("invalid {what}: {value:?}")]
    InvalidValue { what: &'static str, value: String },
    #[error("invalid id: {0}")]
    InvalidId(#[from] uuid::Error),
}
