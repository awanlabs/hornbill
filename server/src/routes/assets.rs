use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use chrono::{DateTime, Utc};
use hornbill_core::{AssetId, AssetKind, AssetStatus};
use hornbill_db::assets::{self, AssetFileRow, AssetRow};
use hornbill_storage::{RelPath, Storage};
use hornbill_timeline::FrameRate;
use serde::Serialize;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use tracing::warn;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, Problem};
use crate::extract::Path;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_assets))
        .routes(routes!(get_asset, delete_asset))
        .routes(routes!(download_original))
        .routes(routes!(download_file))
}

/// An uploaded original. Media fields are `null` until the probe job ran.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AssetSummary {
    pub id: AssetId,
    pub filename: String,
    pub mime: String,
    pub kind: AssetKind,
    pub size_bytes: i64,
    pub status: AssetStatus,
    /// Why processing failed, when `status` is `failed`.
    pub error: Option<String>,
    pub duration_ms: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    #[schema(value_type = Option<hornbill_timeline::schema::FrameRateSchema>)]
    pub fps: Option<FrameRate>,
    pub codec: Option<String>,
    pub has_audio: Option<bool>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<AssetRow> for AssetSummary {
    fn from(row: AssetRow) -> Self {
        let fps = row.fps_num.zip(row.fps_den).and_then(|(num, den)| {
            Some(FrameRate {
                numerator: u32::try_from(num).ok()?,
                denominator: u32::try_from(den).ok()?,
            })
        });
        Self {
            id: row.id,
            filename: row.original_filename,
            mime: row.mime,
            kind: row.kind,
            size_bytes: row.size_bytes,
            status: row.status,
            error: row.error,
            duration_ms: row.duration_ms,
            width: row.width,
            height: row.height,
            fps,
            codec: row.codec,
            has_audio: row.has_audio,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A file derived from an original by the media worker.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AssetFile {
    /// `proxy`, `thumbnail`, `waveform` or `filmstrip`.
    pub kind: String,
    pub mime: String,
    pub size_bytes: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

impl From<AssetFileRow> for AssetFile {
    fn from(row: AssetFileRow) -> Self {
        Self {
            kind: row.kind,
            mime: row.mime,
            size_bytes: row.size_bytes,
            width: row.width,
            height: row.height,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AssetDetail {
    pub asset: AssetSummary,
    pub files: Vec<AssetFile>,
}

/// List your uploaded media, newest first.
#[utoipa::path(
    get,
    path = "/assets",
    tag = "assets",
    operation_id = "listAssets",
    responses(
        (status = 200, body = Vec<AssetSummary>),
        (status = 401, body = Problem),
    )
)]
async fn list_assets(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<axum::Json<Vec<AssetSummary>>, ApiError> {
    let rows = assets::list(&state.db, user).await?;
    Ok(axum::Json(
        rows.into_iter().map(AssetSummary::from).collect(),
    ))
}

/// Get an asset and its derived files.
#[utoipa::path(
    get,
    path = "/assets/{id}",
    tag = "assets",
    operation_id = "getAsset",
    params(("id" = AssetId, Path, description = "Asset id")),
    responses(
        (status = 200, body = AssetDetail),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    )
)]
async fn get_asset(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<AssetId>,
) -> Result<axum::Json<AssetDetail>, ApiError> {
    let row = assets::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("asset not found"))?;
    let files = assets::files(&state.db, id).await?;
    Ok(axum::Json(AssetDetail {
        asset: row.into(),
        files: files.into_iter().map(AssetFile::from).collect(),
    }))
}

/// Download (or stream) the original file. Supports `Range` requests, so
/// video players can seek.
#[utoipa::path(
    get,
    path = "/assets/{id}/original",
    tag = "assets",
    operation_id = "downloadAssetOriginal",
    params(("id" = AssetId, Path, description = "Asset id")),
    responses(
        (status = 200, description = "The whole file", content_type = "application/octet-stream"),
        (status = 206, description = "The requested byte range"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 416, description = "Range not satisfiable"),
    )
)]
async fn download_original(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<AssetId>,
    request: Request,
) -> Result<Response, ApiError> {
    let row = assets::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("asset not found"))?;
    serve_stored(
        &state,
        &row.original_path,
        &row.mime,
        Some(&row.original_filename),
        request,
    )
    .await
}

/// Kinds of derived files the media worker produces.
const FILE_KINDS: [&str; 4] = ["proxy", "thumbnail", "waveform", "filmstrip"];

/// Download a derived file: `proxy` (≤720p MP4), `thumbnail` (JPEG) or
/// `waveform` (audiowaveform JSON). Supports `Range`. 404 until the media
/// worker has produced it.
#[utoipa::path(
    get,
    path = "/assets/{id}/files/{kind}",
    tag = "assets",
    operation_id = "downloadAssetFile",
    params(
        ("id" = AssetId, Path, description = "Asset id"),
        ("kind" = String, Path, description = "proxy, thumbnail, waveform or filmstrip"),
    ),
    responses(
        (status = 200, description = "The file"),
        (status = 206, description = "The requested byte range"),
        (status = 401, body = Problem),
        (status = 404, description = "No such asset, or not produced yet", body = Problem),
    )
)]
async fn download_file(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((id, kind)): Path<(AssetId, String)>,
    request: Request,
) -> Result<Response, ApiError> {
    if !FILE_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::not_found(format!("unknown file kind {kind:?}")));
    }
    let file = assets::file(&state.db, user, id, &kind)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("asset has no {kind} (yet)")))?;
    serve_stored(&state, &file.path, &file.mime, None, request).await
}

/// Stream a file from storage with `Range` support and our content type.
pub(crate) async fn serve_stored(
    state: &AppState,
    stored_path: &str,
    mime: &str,
    filename: Option<&str>,
    request: Request,
) -> Result<Response, ApiError> {
    let path = RelPath::new(stored_path).map_err(|err| ApiError::internal(&err))?;
    let absolute = state.storage.absolute(&path);
    let response = ServeFile::new(&absolute)
        .oneshot(request)
        .await
        .map_err(|err| ApiError::internal(&err))?;
    if response.status() == StatusCode::NOT_FOUND {
        return Err(ApiError::internal(&format!(
            "stored file is missing at {}",
            absolute.display()
        )));
    }
    let mut response = response.map(axum::body::Body::new);
    let headers = response.headers_mut();
    if let Ok(mime) = HeaderValue::from_str(mime) {
        headers.insert(header::CONTENT_TYPE, mime);
    }
    if let Some(filename) = filename
        && let Ok(disposition) = HeaderValue::from_str(&content_disposition(filename))
    {
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    Ok(response)
}

/// Delete an asset, its derived files and its bytes. Projects that still
/// reference it will show it as missing.
#[utoipa::path(
    delete,
    path = "/assets/{id}",
    tag = "assets",
    operation_id = "deleteAsset",
    params(("id" = AssetId, Path, description = "Asset id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    )
)]
async fn delete_asset(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<AssetId>,
) -> Result<StatusCode, ApiError> {
    let paths = assets::delete(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("asset not found"))?;
    // The rows are gone; bytes are best-effort (an orphan file is harmless).
    for path in paths {
        match RelPath::new(path) {
            Ok(path) => {
                if let Err(err) = state.storage.delete(&path).await {
                    warn!(%path, error = %err, "could not delete asset file");
                }
            }
            Err(err) => warn!(error = %err, "asset had an invalid storage path"),
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `inline` with an RFC 6266 UTF-8 filename, so non-ASCII names survive.
fn content_disposition(filename: &str) -> String {
    let encoded: String = filename
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("inline; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_filenames_for_content_disposition() {
        assert_eq!(
            content_disposition("beach.mp4"),
            "inline; filename*=UTF-8''beach.mp4"
        );
        assert_eq!(
            content_disposition("Hari Raya 2026.mov"),
            "inline; filename*=UTF-8''Hari%20Raya%202026.mov"
        );
        assert_eq!(
            content_disposition("a\"b.mp4"),
            "inline; filename*=UTF-8''a%22b.mp4"
        );
    }
}
