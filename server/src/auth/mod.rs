//! Authentication. Handlers take [`CurrentUser`] (anyone signed in) or
//! [`AdminUser`]; how a request is authenticated is decided here only.
//!
//! Resolution order:
//! 1. `HORNBILL_AUTH_MODE=dev`: the dev user (an admin)
//! 2. `x-api-key` header: an API key
//! 3. `x-render-token` header: the chrome render engine reading an export's
//!    media as its owner (read-only: GET/HEAD only)
//! 4. `hornbill_session` cookie: a browser session (sliding expiry)
//!
//! The pure building blocks (hashing, tokens, cookies, origin check, rate
//! limiting) live in the submodules and are unit-tested.

pub mod cookie;
pub mod origin;
pub mod password;
pub mod rate_limit;
pub mod token;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use hornbill_core::UserId;
use hornbill_db::{api_keys, render_tokens, sessions};
use uuid::Uuid;

use crate::error::ApiError;
use crate::state::{AppState, Auth};

pub const API_KEY_HEADER: &str = "x-api-key";
pub const RENDER_TOKEN_HEADER: &str = "x-render-token";

/// How the current request was authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Dev,
    Session(Uuid),
    ApiKey(Uuid),
    /// Render worker's headless browser; read-only.
    RenderToken,
}

/// The authenticated caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub user_id: UserId,
    pub is_admin: bool,
    pub via: Via,
}

/// Anyone signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentUser(pub UserId);

/// A signed-in admin; others get 403.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdminUser(pub UserId);

impl FromRequestParts<AppState> for Identity {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // Resolve once per request even if several extractors ask.
        if let Some(identity) = parts.extensions.get::<Self>() {
            return Ok(*identity);
        }
        let identity = resolve(&parts.headers, state)
            .await?
            .ok_or_else(|| ApiError::unauthorized("sign in to continue"))?;
        if identity.via == Via::RenderToken && !matches!(parts.method, Method::GET | Method::HEAD) {
            return Err(ApiError::forbidden("render tokens are read-only"));
        }
        parts.extensions.insert(identity);
        Ok(identity)
    }
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Identity::from_request_parts(parts, state)
            .await
            .map(|identity| Self(identity.user_id))
    }
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let identity = Identity::from_request_parts(parts, state).await?;
        if identity.is_admin {
            Ok(Self(identity.user_id))
        } else {
            Err(ApiError::forbidden("admins only"))
        }
    }
}

/// The caller's identity, or `None` if the request carries no valid
/// credentials. Also used by `/api/auth/status`.
pub async fn resolve(headers: &HeaderMap, state: &AppState) -> Result<Option<Identity>, ApiError> {
    if let Auth::Dev(user_id) = state.auth {
        return Ok(Some(Identity {
            user_id,
            is_admin: true,
            via: Via::Dev,
        }));
    }

    if let Some(key) = headers.get(API_KEY_HEADER).and_then(|v| v.to_str().ok()) {
        let owner = api_keys::find_owner(&state.db, &token::hash_secret(key)).await?;
        // A wrong key is an error, not a fall-through to the cookie.
        let owner = owner.ok_or_else(|| ApiError::unauthorized("invalid API key"))?;
        api_keys::touch(&state.db, owner.key_id).await?;
        return Ok(Some(Identity {
            user_id: owner.user_id,
            is_admin: owner.is_admin,
            via: Via::ApiKey(owner.key_id),
        }));
    }

    if let Some(token) = headers
        .get(RENDER_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
    {
        let owner = render_tokens::find_owner(&state.db, token)
            .await?
            .ok_or_else(|| ApiError::unauthorized("invalid or expired render token"))?;
        return Ok(Some(Identity {
            user_id: owner,
            is_admin: false,
            via: Via::RenderToken,
        }));
    }

    let Some(token) = cookie::session_token(headers) else {
        return Ok(None);
    };
    let Some(session) = sessions::find_active(&state.db, &token::hash_secret(token)).await? else {
        return Ok(None);
    };
    // Sliding expiry, written at most once a day.
    let now = Utc::now();
    if now - session.last_seen_at > chrono::Duration::days(1) {
        let ttl = chrono::Duration::from_std(state.auth_settings.session_ttl)
            .unwrap_or_else(|_| chrono::Duration::days(30));
        sessions::touch(&state.db, session.session_id, now + ttl).await?;
    }
    Ok(Some(Identity {
        user_id: session.user_id,
        is_admin: session.is_admin,
        via: Via::Session(session.session_id),
    }))
}

/// CSRF defence in depth. `SameSite=Lax` already keeps the session cookie off
/// cross-site writes; when the public URL is configured, state-changing
/// requests that rely on the cookie must also come from that origin. API-key
/// requests are exempt (browsers never attach that header on their own).
pub async fn csrf_guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let unsafe_method = !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if let (true, Some(public_url)) = (unsafe_method, state.auth_settings.public_url.as_deref()) {
        let headers = request.headers();
        let uses_cookie =
            !headers.contains_key(API_KEY_HEADER) && headers.contains_key(header::COOKIE);
        let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
        if uses_cookie && !origin::origin_allowed(origin, public_url) {
            return ApiError::forbidden("request origin is not allowed").into_response();
        }
    }
    next.run(request).await
}
