//! The media a project uses, keyed by the editor's own media ids.

use axum::extract::State;
use axum::http::StatusCode;
use hornbill_core::{AssetId, ProjectId};
use hornbill_db::assets;
use hornbill_db::project_media::{self, LinkOutcome};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, Problem};
use crate::extract::{Json, Path};
use crate::routes::assets::AssetSummary;

const MAX_MEDIA_ID_CHARS: usize = 200;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_project_media))
        .routes(routes!(link_project_media, unlink_project_media))
}

/// One media entry of a project.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMedia {
    /// The editor's id for this media (referenced from the timeline).
    pub media_id: String,
    pub asset: AssetSummary,
    /// Derived files available so far (`proxy`, `thumbnail`, `waveform`).
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LinkMediaRequest {
    pub asset_id: AssetId,
}

/// List the media a project uses, with their assets.
#[utoipa::path(
    get,
    path = "/projects/{id}/media",
    tag = "projects",
    operation_id = "listProjectMedia",
    params(("id" = ProjectId, Path, description = "Project id")),
    responses(
        (status = 200, body = Vec<ProjectMedia>),
        (status = 401, body = Problem),
    )
)]
async fn list_project_media(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<axum::Json<Vec<ProjectMedia>>, ApiError> {
    let rows = project_media::list(&state.db, user, id).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let files = assets::files(&state.db, row.asset.id)
            .await?
            .into_iter()
            .map(|file| file.kind)
            .collect();
        out.push(ProjectMedia {
            media_id: row.media_id,
            asset: row.asset.into(),
            files,
        });
    }
    Ok(axum::Json(out))
}

/// Link a media id in the project to one of your assets (idempotent;
/// re-linking replaces the asset).
#[utoipa::path(
    put,
    path = "/projects/{id}/media/{media_id}",
    tag = "projects",
    operation_id = "linkProjectMedia",
    params(
        ("id" = ProjectId, Path, description = "Project id"),
        ("media_id" = String, Path, description = "The editor's media id"),
    ),
    request_body = LinkMediaRequest,
    responses(
        (status = 204, description = "Linked"),
        (status = 401, body = Problem),
        (status = 404, description = "Project or asset not found", body = Problem),
        (status = 422, body = Problem),
    )
)]
async fn link_project_media(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((id, media_id)): Path<(ProjectId, String)>,
    Json(request): Json<LinkMediaRequest>,
) -> Result<StatusCode, ApiError> {
    validate_media_id(&media_id)?;
    match project_media::link(&state.db, user, id, &media_id, request.asset_id).await? {
        LinkOutcome::Linked => Ok(StatusCode::NO_CONTENT),
        LinkOutcome::NotFound => Err(ApiError::not_found("project or asset not found")),
    }
}

/// Remove a media entry from the project. The asset stays in your library.
#[utoipa::path(
    delete,
    path = "/projects/{id}/media/{media_id}",
    tag = "projects",
    operation_id = "unlinkProjectMedia",
    params(
        ("id" = ProjectId, Path, description = "Project id"),
        ("media_id" = String, Path, description = "The editor's media id"),
    ),
    responses(
        (status = 204, description = "Unlinked"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    )
)]
async fn unlink_project_media(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((id, media_id)): Path<(ProjectId, String)>,
) -> Result<StatusCode, ApiError> {
    if project_media::unlink(&state.db, user, id, &media_id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("no such media in this project"))
    }
}

fn validate_media_id(media_id: &str) -> Result<(), ApiError> {
    let len = media_id.chars().count();
    if len == 0 || len > MAX_MEDIA_ID_CHARS {
        return Err(ApiError::unprocessable(
            "invalid media id",
            vec![hornbill_timeline::ValidationIssue {
                path: "/mediaId".to_owned(),
                message: format!("must be 1 to {MAX_MEDIA_ID_CHARS} characters"),
            }],
        ));
    }
    Ok(())
}
