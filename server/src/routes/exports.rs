//! Server exports: render a saved project to MP4 on a render worker.

use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use hornbill_core::payloads::RenderExport;
use hornbill_core::{
    ExportId, ExportPreset, ExportStatus, JobKind, ProjectId, RenderEngine, VideoEncoder,
};
use hornbill_db::exports::{self, ExportRow, NewExport};
use hornbill_db::projects;
use hornbill_queue::EnqueueOptions;
use hornbill_storage::{RelPath, Storage};
use serde::{Deserialize, Serialize};
use tracing::warn;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, Problem};
use crate::extract::{Json, Path};
use crate::routes::assets::serve_stored;

const LIST_LIMIT: i64 = 100;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(create_export))
        .routes(routes!(list_exports))
        .routes(routes!(get_export, delete_export))
        .routes(routes!(cancel_export))
        .routes(routes!(download_export))
}

/// A server export.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub id: ExportId,
    pub project_id: ProjectId,
    /// The document revision rendered.
    pub project_version: i32,
    pub preset: ExportPreset,
    /// `null`: the render worker's default.
    pub engine_requested: Option<RenderEngine>,
    /// `null`: the render worker's default.
    pub encoder_requested: Option<VideoEncoder>,
    pub engine_used: Option<RenderEngine>,
    pub encoder_used: Option<VideoEncoder>,
    pub status: ExportStatus,
    /// `0..1` while rendering.
    pub progress: Option<f32>,
    pub size_bytes: Option<i64>,
    /// Why it failed, when `status` is `failed`.
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl From<ExportRow> for Export {
    fn from(row: ExportRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            project_version: row.project_version,
            preset: row.preset.0,
            engine_requested: row.engine_requested,
            encoder_requested: row.encoder_requested,
            engine_used: row.engine_used,
            encoder_used: row.encoder_used,
            status: row.status,
            progress: row.progress,
            size_bytes: row.size_bytes,
            error: row.error,
            created_at: row.created_at,
            finished_at: row.finished_at,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateExportRequest {
    /// Output settings. Defaults to the project's canvas size and frame rate.
    #[serde(default)]
    pub preset: Option<ExportPreset>,
    /// Render engine. Omit to use the render worker's default.
    #[serde(default)]
    pub engine: Option<RenderEngine>,
    /// Video encoder. Omit to use the render worker's default.
    #[serde(default)]
    pub encoder: Option<VideoEncoder>,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ListExportsQuery {
    /// Only exports of this project.
    pub project_id: Option<ProjectId>,
}

fn i32_to_u32(value: Option<i32>) -> Option<u32> {
    value.and_then(|value| u32::try_from(value).ok())
}

/// Render the project's latest saved document on the server. The export
/// snapshots that document: later edits don't change it.
#[utoipa::path(
    post,
    path = "/projects/{id}/exports",
    tag = "exports",
    operation_id = "createExport",
    params(("id" = ProjectId, Path, description = "Project id")),
    request_body = CreateExportRequest,
    responses(
        (status = 201, body = Export),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, description = "Invalid preset, or the project has no saved document yet", body = Problem),
    )
)]
async fn create_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(project_id): Path<ProjectId>,
    Json(request): Json<CreateExportRequest>,
) -> Result<(StatusCode, axum::Json<Export>), ApiError> {
    let project = projects::get(&state.db, user, project_id)
        .await?
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    if project.version < 1 {
        return Err(ApiError::unprocessable(
            "save the project before exporting it",
            Vec::new(),
        ));
    }
    let document = projects::document(&state.db, project.id, project.version)
        .await?
        .ok_or_else(|| ApiError::internal(&"latest project revision is missing"))?;

    let preset = request.preset.unwrap_or_else(|| {
        ExportPreset::for_canvas(
            i32_to_u32(project.canvas_width).unwrap_or(1920),
            i32_to_u32(project.canvas_height).unwrap_or(1080),
            i32_to_u32(project.fps_num).unwrap_or(30),
            i32_to_u32(project.fps_den).unwrap_or(1),
        )
    });
    preset
        .validate()
        .map_err(|reason| ApiError::unprocessable(reason, Vec::new()))?;

    let export_id = ExportId::generate();
    let mut tx = state.db.begin().await?;
    let mut row = exports::insert(
        &mut *tx,
        &NewExport {
            id: export_id,
            owner_id: user,
            project_id: project.id,
            project_version: project.version,
            document: &document,
            preset,
            engine: request.engine,
            encoder: request.encoder,
        },
    )
    .await?;
    let job_id = hornbill_queue::enqueue_payload(
        &mut tx,
        &RenderExport { export_id },
        &EnqueueOptions::for_kind(JobKind::RenderExport),
    )
    .await
    .map_err(|err| ApiError::internal(&err))?;
    exports::set_job(&mut *tx, export_id, job_id).await?;
    tx.commit().await?;
    row.job_id = Some(job_id);

    Ok((StatusCode::CREATED, axum::Json(row.into())))
}

/// Your exports, newest first (up to 100).
#[utoipa::path(
    get,
    path = "/exports",
    tag = "exports",
    operation_id = "listExports",
    params(ListExportsQuery),
    responses((status = 200, body = Vec<Export>), (status = 401, body = Problem))
)]
async fn list_exports(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<ListExportsQuery>,
) -> Result<axum::Json<Vec<Export>>, ApiError> {
    let rows = exports::list(&state.db, user, query.project_id, LIST_LIMIT).await?;
    Ok(axum::Json(rows.into_iter().map(Export::from).collect()))
}

#[utoipa::path(
    get,
    path = "/exports/{id}",
    tag = "exports",
    operation_id = "getExport",
    params(("id" = ExportId, Path, description = "Export id")),
    responses((status = 200, body = Export), (status = 401, body = Problem), (status = 404, body = Problem))
)]
async fn get_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<ExportId>,
) -> Result<axum::Json<Export>, ApiError> {
    let row = exports::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("export not found"))?;
    Ok(axum::Json(row.into()))
}

/// Stop a queued or rendering export.
#[utoipa::path(
    post,
    path = "/exports/{id}/cancel",
    tag = "exports",
    operation_id = "cancelExport",
    params(("id" = ExportId, Path, description = "Export id")),
    responses(
        (status = 200, body = Export),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Already finished", body = Problem),
    )
)]
async fn cancel_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<ExportId>,
) -> Result<axum::Json<Export>, ApiError> {
    let mut tx = state.db.begin().await?;
    let Some(row) = exports::cancel(&mut *tx, user, id).await? else {
        return match exports::get(&mut *tx, user, id).await? {
            Some(_) => Err(ApiError::already_exists("export already finished")),
            None => Err(ApiError::not_found("export not found")),
        };
    };
    if let Some(job_id) = row.job_id {
        hornbill_queue::cancel(&mut *tx, job_id)
            .await
            .map_err(|err| ApiError::internal(&err))?;
    }
    tx.commit().await?;
    Ok(axum::Json(row.into()))
}

/// Delete an export and its file (cancelling it first if it is running).
#[utoipa::path(
    delete,
    path = "/exports/{id}",
    tag = "exports",
    operation_id = "deleteExport",
    params(("id" = ExportId, Path, description = "Export id")),
    responses((status = 204, description = "Deleted"), (status = 401, body = Problem), (status = 404, body = Problem))
)]
async fn delete_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<ExportId>,
) -> Result<StatusCode, ApiError> {
    let mut tx = state.db.begin().await?;
    let row = exports::delete(&mut *tx, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("export not found"))?;
    if let (true, Some(job_id)) = (row.status.is_active(), row.job_id) {
        hornbill_queue::cancel(&mut *tx, job_id)
            .await
            .map_err(|err| ApiError::internal(&err))?;
    }
    tx.commit().await?;

    if let Some(path) = row.output_path.as_deref() {
        match RelPath::new(path) {
            Ok(path) => {
                if let Err(err) = state.storage.delete(&path).await {
                    warn!(export = %id, error = %err, "could not delete export file");
                }
            }
            Err(err) => warn!(export = %id, error = %err, "export has an invalid output path"),
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Download a finished export (supports `Range`).
#[utoipa::path(
    get,
    path = "/exports/{id}/file",
    tag = "exports",
    operation_id = "downloadExport",
    params(("id" = ExportId, Path, description = "Export id")),
    responses(
        (status = 200, description = "The MP4", content_type = "video/mp4"),
        (status = 206, description = "Part of the MP4 (Range request)", content_type = "video/mp4"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Not ready yet", body = Problem),
    )
)]
async fn download_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<ExportId>,
    request: Request,
) -> Result<Response, ApiError> {
    let row = exports::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("export not found"))?;
    let (ExportStatus::Ready, Some(path)) = (row.status, row.output_path.as_deref()) else {
        return Err(ApiError::already_exists("export isn't ready yet"));
    };
    let name = projects::get(&state.db, user, row.project_id)
        .await?
        .map_or_else(|| "export".to_owned(), |project| project.name);
    let filename = format!("{}.mp4", name.trim());
    serve_stored(&state, path, "video/mp4", Some(&filename), request).await
}
