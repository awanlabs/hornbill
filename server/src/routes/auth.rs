//! Sign-in: first-run setup, login, logout, the current user, and changing
//! your own password.

use std::time::Instant;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{AppendHeaders, IntoResponse, Response};
use chrono::{DateTime, Utc};
use hornbill_core::UserId;
use hornbill_db::sessions;
use hornbill_db::users::{self, NewUser, UserRow, UserUpdate};
use serde::{Deserialize, Serialize};
use sqlx::PgExecutor;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::{Identity, Via, cookie, password, token};
use crate::error::{ApiError, Problem};
use crate::extract::Json;
use crate::state::Auth;

const MAX_EMAIL_LEN: usize = 254;
const MAX_DISPLAY_NAME_LEN: usize = 100;
const MAX_USER_AGENT_LEN: usize = 256;
/// The one message for every failed login, so it never reveals whether an
/// email has an account.
const LOGIN_FAILED: &str = "invalid email or password";

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(auth_status))
        .routes(routes!(setup))
        .routes(routes!(login))
        .routes(routes!(logout))
        .routes(routes!(me))
        .routes(routes!(change_password))
}

/// An account as clients see it. The password hash never leaves the server.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: UserId,
    pub email: String,
    pub display_name: String,
    pub is_admin: bool,
    pub disabled: bool,
    pub created_at: DateTime<Utc>,
}

impl From<UserRow> for User {
    fn from(row: UserRow) -> Self {
        Self {
            id: row.id,
            email: row.email,
            display_name: row.display_name,
            is_admin: row.is_admin,
            disabled: row.disabled_at.is_some(),
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    /// Accounts with passwords; the editor shows setup/login screens.
    Local,
    /// Single implicit developer user; no sign-in.
    Dev,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub mode: AuthMode,
    /// No account exists yet: the first visitor creates the admin.
    pub setup_required: bool,
    /// The signed-in user, or `null`.
    pub user: Option<User>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetupRequest {
    pub email: String,
    pub password: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// Trimmed, lowercase email, or why it was rejected.
pub fn validate_email(email: &str) -> Result<String, ApiError> {
    let email = users::normalise_email(email);
    let valid = email.len() <= MAX_EMAIL_LEN
        && !email.chars().any(char::is_whitespace)
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        });
    if valid {
        Ok(email)
    } else {
        Err(ApiError::bad_request("email is not a valid address"))
    }
}

/// Trimmed display name, 1 to 100 characters.
pub fn validate_display_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_DISPLAY_NAME_LEN {
        return Err(ApiError::bad_request(format!(
            "display name must be 1 to {MAX_DISPLAY_NAME_LEN} characters"
        )));
    }
    Ok(name.to_owned())
}

/// Validate and hash a new password off the async runtime.
pub async fn hash_new_password(state: &AppState, new_password: String) -> Result<String, ApiError> {
    password::validate_new_password(&new_password)
        .map_err(|reason| ApiError::bad_request(format!("password {reason}")))?;
    let _slot = state
        .password_slots
        .acquire()
        .await
        .map_err(|err| ApiError::internal(&err))?;
    tokio::task::spawn_blocking(move || password::hash_password(&new_password))
        .await
        .map_err(|err| ApiError::internal(&err))?
        .map_err(|err| ApiError::internal(&err))
}

/// Verify a password off the async runtime. With no stored hash, spends the
/// same time on a dummy hash and fails.
async fn check_password(
    state: &AppState,
    candidate: String,
    phc: Option<String>,
) -> Result<bool, ApiError> {
    let _slot = state
        .password_slots
        .acquire()
        .await
        .map_err(|err| ApiError::internal(&err))?;
    tokio::task::spawn_blocking(move || match phc {
        Some(phc) => password::verify_password(&candidate, &phc),
        None => password::verify_dummy(&candidate),
    })
    .await
    .map_err(|err| ApiError::internal(&err))
}

/// Create a session and return its `Set-Cookie` value.
async fn start_session(
    executor: impl PgExecutor<'_>,
    state: &AppState,
    user_id: UserId,
    headers: &HeaderMap,
) -> Result<String, ApiError> {
    let secret = token::new_session_token().map_err(|err| ApiError::internal(&err))?;
    let ttl = state.auth_settings.session_ttl;
    let expires_at =
        Utc::now() + chrono::Duration::from_std(ttl).map_err(|err| ApiError::internal(&err))?;
    let user_agent: Option<String> = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(|ua| ua.chars().take(MAX_USER_AGENT_LEN).collect());
    sessions::create(
        executor,
        user_id,
        &token::hash_secret(&secret),
        user_agent.as_deref(),
        expires_at,
    )
    .await?;
    let max_age = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
    Ok(cookie::session_cookie(
        &secret,
        max_age,
        state.auth_settings.cookie_secure,
    ))
}

fn require_local(state: &AppState) -> Result<(), ApiError> {
    match state.auth {
        Auth::Local => Ok(()),
        Auth::Dev(_) => Err(ApiError::bad_request(
            "not available with HORNBILL_AUTH_MODE=dev",
        )),
    }
}

async fn load_user(state: &AppState, id: UserId) -> Result<UserRow, ApiError> {
    users::get(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("sign in to continue"))
}

/// Whether setup is needed and who is signed in. Never fails with 401, so
/// the editor can decide which screen to show.
#[utoipa::path(
    get,
    path = "/auth/status",
    tag = "auth",
    operation_id = "getAuthStatus",
    security(()),
    responses((status = 200, body = AuthStatus))
)]
async fn auth_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<axum::Json<AuthStatus>, ApiError> {
    let (mode, setup_required) = match state.auth {
        Auth::Local => (AuthMode::Local, !users::any_accounts(&state.db).await?),
        Auth::Dev(_) => (AuthMode::Dev, false),
    };
    // An invalid API key or cookie just means "signed out" here.
    let identity = crate::auth::resolve(&headers, &state).await.ok().flatten();
    let user = match identity {
        Some(identity) => users::get(&state.db, identity.user_id)
            .await?
            .map(User::from),
        None => None,
    };
    Ok(axum::Json(AuthStatus {
        mode,
        setup_required,
        user,
    }))
}

/// First-run setup: create the admin account and sign in. Only works while
/// no account exists.
#[utoipa::path(
    post,
    path = "/auth/setup",
    tag = "auth",
    operation_id = "setup",
    security(()),
    request_body = SetupRequest,
    responses(
        (status = 201, body = User, description = "Admin created; session cookie set"),
        (status = 400, body = Problem),
        (status = 409, description = "Setup is already complete", body = Problem),
    )
)]
async fn setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<SetupRequest>,
) -> Result<Response, ApiError> {
    require_local(&state)?;
    let email = validate_email(&request.email)?;
    let display_name = validate_display_name(&request.display_name)?;
    // Cheap check first, so a finished setup doesn't burn a hash.
    if users::any_accounts(&state.db).await? {
        return Err(ApiError::already_exists("setup is already complete"));
    }
    let password_hash = hash_new_password(&state, request.password).await?;

    let mut tx = state.db.begin().await?;
    let admin = users::create_first_admin(
        &mut tx,
        &NewUser {
            email: &email,
            display_name: &display_name,
            password_hash: &password_hash,
            is_admin: true,
        },
    )
    .await?
    .ok_or_else(|| ApiError::already_exists("setup is already complete"))?;
    let set_cookie = start_session(&mut *tx, &state, admin.id, &headers).await?;
    tx.commit().await?;
    tracing::info!(user = %admin.id, "first-run setup created the admin account");

    Ok((
        StatusCode::CREATED,
        AppendHeaders([(header::SET_COOKIE, set_cookie)]),
        axum::Json(User::from(admin)),
    )
        .into_response())
}

/// Sign in with email and password. Sets the session cookie.
#[utoipa::path(
    post,
    path = "/auth/login",
    tag = "auth",
    operation_id = "login",
    security(()),
    request_body = LoginRequest,
    responses(
        (status = 200, body = User, description = "Signed in; session cookie set"),
        (status = 401, description = "Wrong email or password (one message for both)", body = Problem),
        (status = 429, description = "Too many failed attempts; see Retry-After", body = Problem),
    )
)]
async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    require_local(&state)?;
    let email = users::normalise_email(&request.email);
    let limit_key = format!("email:{email}");
    if let Err(retry_after) = state.login_limiter.check(&limit_key, Instant::now()) {
        return Err(ApiError::too_many_requests(
            "too many failed sign-in attempts; try again later",
            retry_after.as_secs().max(1),
        ));
    }

    let user = users::find_by_email(&state.db, &email).await?;
    let stored_hash = user
        .as_ref()
        .filter(|user| user.disabled_at.is_none())
        .and_then(|user| user.password_hash.clone());
    let password_ok = check_password(&state, request.password, stored_hash).await?;
    let user = match user {
        Some(user) if password_ok => user,
        _ => {
            state
                .login_limiter
                .record_failure(&limit_key, Instant::now());
            return Err(ApiError::unauthorized(LOGIN_FAILED));
        }
    };
    state.login_limiter.reset(&limit_key);

    let set_cookie = start_session(&state.db, &state, user.id, &headers).await?;
    Ok((
        AppendHeaders([(header::SET_COOKIE, set_cookie)]),
        axum::Json(User::from(user)),
    )
        .into_response())
}

/// Sign out: end this browser session and clear the cookie. Succeeds even
/// when already signed out.
#[utoipa::path(
    post,
    path = "/auth/logout",
    tag = "auth",
    operation_id = "logout",
    security(()),
    responses((status = 204, description = "Signed out; cookie cleared"))
)]
async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    if let Some(secret) = cookie::session_token(&headers) {
        sessions::delete_by_token(&state.db, &token::hash_secret(secret)).await?;
    }
    let clear = cookie::clear_session_cookie(state.auth_settings.cookie_secure);
    Ok((
        StatusCode::NO_CONTENT,
        AppendHeaders([(header::SET_COOKIE, clear)]),
    )
        .into_response())
}

/// The signed-in user.
#[utoipa::path(
    get,
    path = "/auth/me",
    tag = "auth",
    operation_id = "getCurrentUser",
    responses((status = 200, body = User), (status = 401, body = Problem))
)]
async fn me(
    State(state): State<AppState>,
    identity: Identity,
) -> Result<axum::Json<User>, ApiError> {
    Ok(axum::Json(
        load_user(&state, identity.user_id).await?.into(),
    ))
}

/// Change your own password. Signs out your other sessions.
#[utoipa::path(
    post,
    path = "/auth/password",
    tag = "auth",
    operation_id = "changePassword",
    request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "Password changed"),
        (status = 400, description = "New password too short or too long", body = Problem),
        (status = 401, body = Problem),
        (status = 403, description = "Current password is wrong", body = Problem),
    )
)]
async fn change_password(
    State(state): State<AppState>,
    identity: Identity,
    Json(request): Json<ChangePasswordRequest>,
) -> Result<StatusCode, ApiError> {
    require_local(&state)?;
    let user = load_user(&state, identity.user_id).await?;
    if !check_password(&state, request.current_password, user.password_hash).await? {
        return Err(ApiError::forbidden("current password is wrong"));
    }
    let password_hash = hash_new_password(&state, request.new_password).await?;

    let mut tx = state.db.begin().await?;
    users::update(
        &mut *tx,
        user.id,
        &UserUpdate {
            password_hash: Some(password_hash),
            ..UserUpdate::default()
        },
    )
    .await?;
    let keep = match identity.via {
        Via::Session(session_id) => Some(session_id),
        Via::Dev | Via::ApiKey(_) | Via::RenderToken => None,
    };
    sessions::delete_for_user(&mut *tx, user.id, keep).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_are_normalised_and_checked() {
        assert_eq!(validate_email("  Mum@Home.LAN ").unwrap(), "mum@home.lan");
        for bad in ["", "no-at-sign", "@home.lan", "mum@", "a b@c.d", "a@b@c"] {
            assert!(validate_email(bad).is_err(), "{bad:?}");
        }
        assert!(validate_email(&format!("{}@x.lan", "a".repeat(250))).is_err());
    }

    #[test]
    fn display_names_are_trimmed_and_bounded() {
        assert_eq!(validate_display_name("  Mum ").unwrap(), "Mum");
        assert!(validate_display_name("   ").is_err());
        assert!(validate_display_name(&"x".repeat(101)).is_err());
    }
}
