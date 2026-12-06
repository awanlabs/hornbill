use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(health))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    /// Everything needed to serve requests is up.
    Ok,
    /// A dependency is down; clients should fall back to in-browser work.
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ComponentStatus {
    Up,
    Down,
}

/// GPU availability for server-side export and captions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum GpuStatus {
    /// Not reported yet (no GPU worker has registered).
    Unknown,
    Available,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct QueueHealth {
    /// Jobs waiting to run; `null` when the database is down.
    pub depth: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HealthResponse {
    pub status: HealthStatus,
    /// Server version (crate version).
    pub version: String,
    pub database: ComponentStatus,
    pub queue: QueueHealth,
    pub gpu: GpuStatus,
}

/// Server health and capacity.
///
/// Clients call this before choosing the server or the in-browser path for
/// export and captions. Returns 503 when the server cannot do work.
#[utoipa::path(
    get,
    path = "/health",
    tag = "server",
    operation_id = "getHealth",
    security(()),
    responses(
        (status = 200, description = "Server is healthy", body = HealthResponse),
        (status = 503, description = "Server is degraded", body = HealthResponse),
    )
)]
async fn health(State(state): State<AppState>) -> (StatusCode, Json<HealthResponse>) {
    let database_up = hornbill_db::ping(&state.db).await.is_ok();
    let depth = if database_up {
        hornbill_queue::queue_depth(&state.db).await.ok()
    } else {
        None
    };
    let (status, code) = if database_up {
        (HealthStatus::Ok, StatusCode::OK)
    } else {
        (HealthStatus::Degraded, StatusCode::SERVICE_UNAVAILABLE)
    };
    let body = HealthResponse {
        status,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        database: if database_up {
            ComponentStatus::Up
        } else {
            ComponentStatus::Down
        },
        queue: QueueHealth { depth },
        gpu: GpuStatus::Unknown,
    };
    (code, Json(body))
}
