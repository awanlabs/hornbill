//! API errors as RFC 9457 problem details (`application/problem+json`).
//!
//! Status codes are part of the contract: clients fall back to in-browser
//! processing only on infrastructure errors (5xx, timeouts), never on 4xx.
//! So bad input must be 4xx and server faults must be 5xx, exactly.

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hornbill_timeline::{InvalidDocument, ValidationIssue};
use serde::Serialize;
use tracing::error;
use utoipa::ToSchema;

/// Error body returned by every endpoint.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// Always `about:blank`; use `code` to branch.
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    pub detail: String,
    /// Stable machine-readable error code.
    pub code: String,
    /// Validation problems, for `unprocessable` errors.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ValidationIssue>,
    /// The project's current version, for `version_conflict` errors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_version: Option<i32>,
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    detail: String,
    issues: Vec<ValidationIssue>,
    current_version: Option<i32>,
    retry_after_secs: Option<u64>,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            code,
            detail: detail.into(),
            issues: Vec::new(),
            current_version: None,
            retry_after_secs: None,
        }
    }

    /// Authenticated, but not allowed (e.g. not an admin, bad origin).
    pub fn forbidden(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", detail)
    }

    /// Rate-limited; the client should wait `retry_after_secs`.
    pub fn too_many_requests(detail: impl Into<String>, retry_after_secs: u64) -> Self {
        Self {
            retry_after_secs: Some(retry_after_secs),
            ..Self::new(StatusCode::TOO_MANY_REQUESTS, "too_many_requests", detail)
        }
    }

    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", detail)
    }

    pub fn unauthorized(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", detail)
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", detail)
    }

    pub fn version_conflict(current_version: i32) -> Self {
        Self {
            current_version: Some(current_version),
            ..Self::new(
                StatusCode::CONFLICT,
                "version_conflict",
                format!(
                    "the project was saved by someone else (current version {current_version}); reload and retry"
                ),
            )
        }
    }

    /// The client must send a header it omitted (e.g. `Tus-Resumable`).
    pub fn precondition_failed(detail: impl Into<String>) -> Self {
        Self::new(
            StatusCode::PRECONDITION_FAILED,
            "precondition_failed",
            detail,
        )
    }

    pub fn unsupported_media_type(detail: impl Into<String>) -> Self {
        Self::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            detail,
        )
    }

    pub fn payload_too_large(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large", detail)
    }

    /// A resumable upload PATCH was sent at the wrong offset.
    pub fn offset_mismatch(current_offset: i64) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "offset_mismatch",
            format!(
                "Upload-Offset does not match the server ({current_offset}); resume from there"
            ),
        )
    }

    /// The resource already exists (e.g. a client-chosen id is taken).
    pub fn already_exists(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "already_exists", detail)
    }

    pub fn unprocessable(detail: impl Into<String>, issues: Vec<ValidationIssue>) -> Self {
        Self {
            issues,
            ..Self::new(StatusCode::UNPROCESSABLE_ENTITY, "unprocessable", detail)
        }
    }

    /// The database is unreachable or saturated: an infrastructure error the
    /// client may fall back on.
    pub fn unavailable(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable", detail)
    }

    /// Unexpected server fault. The cause is logged, not sent to the client.
    pub fn internal(cause: &dyn std::fmt::Display) -> Self {
        error!(error = %cause, "internal error");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        )
    }

    #[must_use]
    pub const fn status(&self) -> StatusCode {
        self.status
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        match err {
            sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed | sqlx::Error::Io(_) => {
                error!(error = %err, "database unavailable");
                Self::unavailable("the database is unavailable")
            }
            other => Self::internal(&other),
        }
    }
}

impl From<InvalidDocument> for ApiError {
    fn from(err: InvalidDocument) -> Self {
        Self::unprocessable("the project document is invalid", err.issues)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Problem {
            kind: "about:blank".to_owned(),
            title: self.status.canonical_reason().unwrap_or("Error").to_owned(),
            status: self.status.as_u16(),
            detail: self.detail,
            code: self.code.to_owned(),
            issues: self.issues,
            current_version: self.current_version,
        };
        let mut response = (self.status, Json(body)).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if let Some(seconds) = self.retry_after_secs {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}
