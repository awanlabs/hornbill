use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use hornbill_core::ProjectId;
use hornbill_db::projects::{self, DocumentSummary, ProjectRow, SaveOutcome};
use hornbill_timeline::{CanvasSize, FrameRate, ProjectDocument, ValidationIssue};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, Problem};
use crate::extract::{Json, Path};

const MAX_NAME_LEN: usize = 200;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_projects, create_project))
        .routes(routes!(get_project))
        .routes(routes!(save_document))
}

/// A project as shown in lists. Fields derived from the document are `null`
/// until the first save.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: ProjectId,
    pub name: String,
    /// Optimistic-lock version; `0` means no document saved yet.
    pub version: i32,
    #[schema(value_type = Option<hornbill_timeline::schema::FrameRateSchema>)]
    pub fps: Option<FrameRate>,
    pub canvas_size: Option<CanvasSize>,
    /// Timeline duration in ticks (120 000 per second).
    pub duration_ticks: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<ProjectRow> for ProjectSummary {
    fn from(row: ProjectRow) -> Self {
        let fps = row.fps_num.zip(row.fps_den).and_then(|(num, den)| {
            Some(FrameRate {
                numerator: u32::try_from(num).ok()?,
                denominator: u32::try_from(den).ok()?,
            })
        });
        let canvas_size = row.canvas_width.zip(row.canvas_height).and_then(|(w, h)| {
            Some(CanvasSize {
                width: u32::try_from(w).ok()?,
                height: u32::try_from(h).ok()?,
            })
        });
        Self {
            id: row.id,
            name: row.name,
            version: row.version,
            fps,
            canvas_size,
            duration_ticks: row.duration_ticks,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProjectDetail {
    pub project: ProjectSummary,
    /// The latest saved document; `null` before the first save.
    pub document: Option<ProjectDocument>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateProjectRequest {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SaveDocumentRequest {
    /// The version this document was based on (from the last load or save).
    pub base_version: i32,
    pub document: ProjectDocument,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SaveDocumentResponse {
    /// The new version; send it as `baseVersion` on the next save.
    pub version: i32,
}

/// List your projects, most recently updated first.
#[utoipa::path(
    get,
    path = "/projects",
    tag = "projects",
    operation_id = "listProjects",
    responses(
        (status = 200, body = Vec<ProjectSummary>),
        (status = 401, body = Problem),
    )
)]
async fn list_projects(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<axum::Json<Vec<ProjectSummary>>, ApiError> {
    let rows = projects::list(&state.db, user).await?;
    Ok(axum::Json(
        rows.into_iter().map(ProjectSummary::from).collect(),
    ))
}

/// Create an empty project. Save its first document with `PUT
/// /projects/{id}/document` and `baseVersion: 0`.
#[utoipa::path(
    post,
    path = "/projects",
    tag = "projects",
    operation_id = "createProject",
    request_body = CreateProjectRequest,
    responses(
        (status = 201, body = ProjectSummary),
        (status = 401, body = Problem),
        (status = 422, body = Problem),
    )
)]
async fn create_project(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(request): Json<CreateProjectRequest>,
) -> Result<(StatusCode, axum::Json<ProjectSummary>), ApiError> {
    let name = validate_name(&request.name, "/name")?;
    let row = projects::insert(&state.db, ProjectId::generate(), user, name).await?;
    Ok((StatusCode::CREATED, axum::Json(row.into())))
}

/// Get a project and its latest document.
#[utoipa::path(
    get,
    path = "/projects/{id}",
    tag = "projects",
    operation_id = "getProject",
    params(("id" = ProjectId, Path, description = "Project id")),
    responses(
        (status = 200, body = ProjectDetail),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    )
)]
async fn get_project(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<axum::Json<ProjectDetail>, ApiError> {
    let row = projects::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    let document = if row.version > 0 {
        let stored = projects::document(&state.db, id, row.version)
            .await?
            .ok_or_else(|| {
                ApiError::internal(&format!("project {id} has no revision {}", row.version))
            })?;
        Some(serde_json::from_value(stored).map_err(|err| ApiError::internal(&err))?)
    } else {
        None
    };
    Ok(axum::Json(ProjectDetail {
        project: row.into(),
        document,
    }))
}

/// Save a new version of the project document.
///
/// Optimistic locking: the save succeeds only if `baseVersion` is still the
/// current version. Otherwise it returns 409 with `currentVersion`; reload,
/// then retry. `document.metadata.id` must equal the project id.
#[utoipa::path(
    put,
    path = "/projects/{id}/document",
    tag = "projects",
    operation_id = "saveProjectDocument",
    params(("id" = ProjectId, Path, description = "Project id")),
    request_body = SaveDocumentRequest,
    responses(
        (status = 200, body = SaveDocumentResponse),
        (status = 400, body = Problem),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale baseVersion", body = Problem),
        (status = 422, description = "Invalid document", body = Problem),
    )
)]
async fn save_document(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<ProjectId>,
    Json(request): Json<SaveDocumentRequest>,
) -> Result<axum::Json<SaveDocumentResponse>, ApiError> {
    let document = request.document;
    document.validate()?;
    if document.metadata.id != id.to_string() {
        return Err(ApiError::unprocessable(
            "the document belongs to a different project",
            vec![issue(
                "/document/metadata/id",
                "must equal the project id in the URL",
            )],
        ));
    }
    let summary = summarize(&document)?;
    let stored = serde_json::to_value(&document).map_err(|err| ApiError::internal(&err))?;

    let mut tx = state.db.begin().await?;
    let outcome =
        projects::save_document(&mut tx, user, id, request.base_version, &stored, &summary).await?;
    match outcome {
        SaveOutcome::Saved { version } => {
            tx.commit().await?;
            Ok(axum::Json(SaveDocumentResponse { version }))
        }
        SaveOutcome::Conflict { current_version } => {
            Err(ApiError::version_conflict(current_version))
        }
        SaveOutcome::NotFound => Err(ApiError::not_found("project not found")),
    }
}

fn issue(path: &str, message: &str) -> ValidationIssue {
    ValidationIssue {
        path: path.to_owned(),
        message: message.to_owned(),
    }
}

fn validate_name<'a>(name: &'a str, path: &str) -> Result<&'a str, ApiError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_NAME_LEN {
        return Err(ApiError::unprocessable(
            "invalid project name",
            vec![issue(
                path,
                &format!("must be 1 to {MAX_NAME_LEN} characters"),
            )],
        ));
    }
    Ok(trimmed)
}

/// Listing columns from a (validated) document.
fn summarize(document: &ProjectDocument) -> Result<DocumentSummary, ApiError> {
    let to_i32 = |value: u32, path: &str| {
        i32::try_from(value).map_err(|_| {
            ApiError::unprocessable("value out of range", vec![issue(path, "is too large")])
        })
    };
    let settings = &document.settings;
    Ok(DocumentSummary {
        name: validate_name(&document.metadata.name, "/document/metadata/name")?.to_owned(),
        fps_num: to_i32(settings.fps.numerator, "/document/settings/fps/numerator")?,
        fps_den: to_i32(
            settings.fps.denominator,
            "/document/settings/fps/denominator",
        )?,
        canvas_width: to_i32(
            settings.canvas_size.width,
            "/document/settings/canvasSize/width",
        )?,
        canvas_height: to_i32(
            settings.canvas_size.height,
            "/document/settings/canvasSize/height",
        )?,
        duration_ticks: document.metadata.duration.as_ticks(),
    })
}
