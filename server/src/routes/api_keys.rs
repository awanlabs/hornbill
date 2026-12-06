//! API keys for scripts, the mobile app and MCP clients. Sent as
//! `x-api-key`; the secret is shown once, at creation.

use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use hornbill_db::api_keys::{self, ApiKeyRow};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{CurrentUser, token};
use crate::error::{ApiError, Problem};
use crate::extract::{Json, Path};

const MAX_NAME_LEN: usize = 100;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_api_keys, create_api_key))
        .routes(routes!(delete_api_key))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiKey {
    pub id: Uuid,
    pub name: String,
    /// First characters of the key, so you can tell keys apart.
    pub prefix: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl From<ApiKeyRow> for ApiKey {
    fn from(row: ApiKeyRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            prefix: row.prefix,
            last_used_at: row.last_used_at,
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateApiKeyRequest {
    /// What the key is for, e.g. "backup script".
    pub name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CreatedApiKey {
    pub key: ApiKey,
    /// The key itself. Shown only now; store it somewhere safe.
    pub secret: String,
}

/// Your API keys.
#[utoipa::path(
    get,
    path = "/api-keys",
    tag = "api-keys",
    operation_id = "listApiKeys",
    responses((status = 200, body = Vec<ApiKey>), (status = 401, body = Problem))
)]
async fn list_api_keys(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<axum::Json<Vec<ApiKey>>, ApiError> {
    let keys = api_keys::list(&state.db, user).await?;
    Ok(axum::Json(keys.into_iter().map(ApiKey::from).collect()))
}

/// Create an API key. The response holds the secret, which is never shown again.
#[utoipa::path(
    post,
    path = "/api-keys",
    tag = "api-keys",
    operation_id = "createApiKey",
    request_body = CreateApiKeyRequest,
    responses(
        (status = 201, body = CreatedApiKey),
        (status = 400, body = Problem),
        (status = 401, body = Problem),
    )
)]
async fn create_api_key(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(request): Json<CreateApiKeyRequest>,
) -> Result<(StatusCode, axum::Json<CreatedApiKey>), ApiError> {
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
        return Err(ApiError::bad_request(format!(
            "name must be 1 to {MAX_NAME_LEN} characters"
        )));
    }
    let (secret, prefix) = token::new_api_key().map_err(|err| ApiError::internal(&err))?;
    let key =
        api_keys::create(&state.db, user, name, &prefix, &token::hash_secret(&secret)).await?;
    Ok((
        StatusCode::CREATED,
        axum::Json(CreatedApiKey {
            key: key.into(),
            secret,
        }),
    ))
}

/// Revoke one of your API keys.
#[utoipa::path(
    delete,
    path = "/api-keys/{id}",
    tag = "api-keys",
    operation_id = "deleteApiKey",
    params(("id" = Uuid, Path, description = "API key id")),
    responses(
        (status = 204, description = "Revoked"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    )
)]
async fn delete_api_key(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if api_keys::delete(&state.db, user, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("API key not found"))
    }
}
