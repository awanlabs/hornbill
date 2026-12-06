//! User management for admins. There is no public sign-up: after first-run
//! setup, the admin creates every account.

use axum::extract::State;
use axum::http::StatusCode;
use hornbill_core::UserId;
use hornbill_db::sessions;
use hornbill_db::users::{self, NewUser, UserUpdate};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::AdminUser;
use crate::error::{ApiError, Problem};
use crate::extract::{Json, Path};
use crate::routes::auth::{User, hash_new_password, validate_display_name, validate_email};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_users, create_user))
        .routes(routes!(update_user, delete_user))
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserRequest {
    pub email: String,
    pub display_name: String,
    /// Initial password; share it with the person, who can change it.
    pub password: String,
    #[serde(default)]
    pub is_admin: bool,
}

/// Fields to change; omitted fields stay as they are.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    pub is_admin: Option<bool>,
    /// Disabled users can't sign in, and their sessions and API keys stop working.
    pub disabled: Option<bool>,
    /// Reset the password. Signs the user out everywhere.
    pub password: Option<String>,
}

/// All accounts.
#[utoipa::path(
    get,
    path = "/admin/users",
    tag = "admin",
    operation_id = "listUsers",
    responses(
        (status = 200, body = Vec<User>),
        (status = 401, body = Problem),
        (status = 403, body = Problem),
    )
)]
async fn list_users(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<axum::Json<Vec<User>>, ApiError> {
    let rows = users::list(&state.db).await?;
    Ok(axum::Json(rows.into_iter().map(User::from).collect()))
}

/// Create an account.
#[utoipa::path(
    post,
    path = "/admin/users",
    tag = "admin",
    operation_id = "createUser",
    request_body = CreateUserRequest,
    responses(
        (status = 201, body = User),
        (status = 400, body = Problem),
        (status = 401, body = Problem),
        (status = 403, body = Problem),
        (status = 409, description = "Email already in use", body = Problem),
    )
)]
async fn create_user(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(request): Json<CreateUserRequest>,
) -> Result<(StatusCode, axum::Json<User>), ApiError> {
    let email = validate_email(&request.email)?;
    let display_name = validate_display_name(&request.display_name)?;
    let password_hash = hash_new_password(&state, request.password).await?;
    let created = users::create(
        &state.db,
        &NewUser {
            email: &email,
            display_name: &display_name,
            password_hash: &password_hash,
            is_admin: request.is_admin,
        },
    )
    .await?
    .ok_or_else(|| ApiError::already_exists("a user with this email already exists"))?;
    Ok((StatusCode::CREATED, axum::Json(created.into())))
}

/// Edit an account: rename, grant or revoke admin, disable, reset password.
/// You can't disable yourself or remove your own admin rights.
#[utoipa::path(
    patch,
    path = "/admin/users/{id}",
    tag = "admin",
    operation_id = "updateUser",
    params(("id" = UserId, Path, description = "User id")),
    request_body = UpdateUserRequest,
    responses(
        (status = 200, body = User),
        (status = 400, body = Problem),
        (status = 401, body = Problem),
        (status = 403, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Would leave no active admin", body = Problem),
    )
)]
async fn update_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<UserId>,
    Json(request): Json<UpdateUserRequest>,
) -> Result<axum::Json<User>, ApiError> {
    let demotes_or_disables = request.is_admin == Some(false) || request.disabled == Some(true);
    if id == admin && demotes_or_disables {
        return Err(ApiError::bad_request(
            "you can't disable yourself or remove your own admin rights",
        ));
    }
    let display_name = request
        .display_name
        .as_deref()
        .map(validate_display_name)
        .transpose()?;
    let password_hash = match request.password {
        Some(password) => Some(hash_new_password(&state, password).await?),
        None => None,
    };
    let signs_out = password_hash.is_some() || request.disabled == Some(true);

    let mut tx = state.db.begin().await?;
    let updated = users::update(
        &mut *tx,
        id,
        &UserUpdate {
            display_name,
            is_admin: request.is_admin,
            disabled: request.disabled,
            password_hash,
        },
    )
    .await?
    .filter(|user| user.password_hash.is_some())
    .ok_or_else(|| ApiError::not_found("user not found"))?;
    if users::active_admin_count(&mut *tx).await? == 0 {
        return Err(ApiError::already_exists(
            "there must be at least one active admin",
        ));
    }
    if signs_out {
        sessions::delete_for_user(&mut *tx, id, None).await?;
    }
    tx.commit().await?;
    Ok(axum::Json(updated.into()))
}

/// Delete an account and everything it owns (projects, assets). You can't
/// delete yourself.
#[utoipa::path(
    delete,
    path = "/admin/users/{id}",
    tag = "admin",
    operation_id = "deleteUser",
    params(("id" = UserId, Path, description = "User id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 400, body = Problem),
        (status = 401, body = Problem),
        (status = 403, body = Problem),
        (status = 404, body = Problem),
    )
)]
async fn delete_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<UserId>,
) -> Result<StatusCode, ApiError> {
    if id == admin {
        return Err(ApiError::bad_request("you can't delete your own account"));
    }
    if users::delete(&state.db, id).await? {
        tracing::info!(user = %id, by = %admin, "user deleted");
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("user not found"))
    }
}
