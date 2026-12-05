//! Authentication seam. Handlers take a [`CurrentUser`]; how it is resolved
//! (dev user today, OIDC sessions and API keys later) changes here only.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use hornbill_core::UserId;

use crate::error::ApiError;
use crate::state::{AppState, Auth};

/// The authenticated user making the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentUser(pub UserId);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        _parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match state.auth {
            Auth::Dev(user) => Ok(Self(user)),
            Auth::Disabled => Err(ApiError::unauthorized(
                "authentication is not configured on this server (HORNBILL_AUTH_MODE)",
            )),
        }
    }
}
