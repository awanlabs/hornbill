//! Resumable uploads: a minimal [tus 1.0.0](https://tus.io/protocols/resumable-upload)
//! server (core + creation, termination and expiration extensions).
//!
//! Standard tus clients (tus-js-client, Uppy, TUSKit, tus-android-client)
//! work against `/api/uploads`. When an upload completes, the server hashes
//! it, deduplicates it per owner, moves it to content-addressed storage and
//! creates the asset plus its `media.probe` job in one transaction. The asset
//! id is returned in the `Hornbill-Asset-Id` header.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::Path as FsPath;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{DateTime, Duration, Utc};
use hornbill_core::payloads::MediaProbe;
use hornbill_core::{AssetId, AssetKind, UploadId};
use hornbill_db::assets::{self, NewAsset};
use hornbill_db::uploads::{self, UploadRow};
use hornbill_queue::EnqueueOptions;
use hornbill_storage::{Checksum, Storage, content_path, extension_for, staging_path};
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tracing::{info, warn};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, Problem};
use crate::extract::Path;
use crate::upload_registry::{UploadSession, to_hex};

pub const TUS_VERSION: &str = "1.0.0";
const TUS_EXTENSIONS: &str = "creation,termination,expiration";
/// Response header carrying the asset a finished upload became.
pub const ASSET_ID_HEADER: &str = "hornbill-asset-id";
const OFFSET_OCTET_STREAM: &str = "application/offset+octet-stream";
const MAX_FILENAME_CHARS: usize = 255;

/// Uploads expire this long after their last activity.
fn expiry() -> Duration {
    Duration::hours(24)
}

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(upload_options, create_upload))
        .routes(routes!(upload_status, append_upload, terminate_upload))
        // tus: every response (including errors) carries Tus-Resumable.
        .layer(axum::middleware::map_response(add_tus_resumable))
}

async fn add_tus_resumable(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert("tus-resumable", HeaderValue::from_static(TUS_VERSION));
    response
}

/// Discover the server's tus capabilities.
#[utoipa::path(
    options,
    path = "/uploads",
    tag = "uploads",
    operation_id = "uploadOptions",
    security(()),
    responses((
        status = 204,
        description = "tus capabilities",
        headers(
            ("Tus-Version" = String, description = "Supported tus versions"),
            ("Tus-Extension" = String, description = "Supported tus extensions"),
            ("Tus-Max-Size" = u64, description = "Largest accepted upload in bytes"),
        )
    ))
)]
async fn upload_options(State(state): State<AppState>) -> Response {
    (
        StatusCode::NO_CONTENT,
        [
            ("tus-version", TUS_VERSION.to_owned()),
            ("tus-extension", TUS_EXTENSIONS.to_owned()),
            ("tus-max-size", state.max_upload_bytes.to_string()),
        ],
    )
        .into_response()
}

/// Start a resumable upload (tus creation).
///
/// Send `Upload-Length` and `Upload-Metadata` with base64 `filename` and
/// `filetype` (a video, image or audio MIME type). The `Location` response
/// header is relative to this endpoint (`uploads/{id}`).
#[utoipa::path(
    post,
    path = "/uploads",
    tag = "uploads",
    operation_id = "createUpload",
    params(
        ("Tus-Resumable" = String, Header, description = "Must be 1.0.0"),
        ("Upload-Length" = i64, Header, description = "Total size in bytes"),
        ("Upload-Metadata" = String, Header, description = "tus metadata: `filename <b64>,filetype <b64>`"),
    ),
    responses(
        (status = 201, description = "Upload created", headers(
            ("Location" = String, description = "Upload URL, relative to this endpoint"),
            ("Upload-Expires" = String, description = "When an idle upload is discarded"),
        )),
        (status = 400, body = Problem),
        (status = 401, body = Problem),
        (status = 412, description = "Missing Tus-Resumable", body = Problem),
        (status = 413, description = "Larger than Tus-Max-Size", body = Problem),
        (status = 415, description = "Not a video, image or audio file", body = Problem),
    )
)]
async fn create_upload(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_tus(&headers)?;
    if headers.contains_key("upload-defer-length") {
        return Err(ApiError::bad_request(
            "Upload-Defer-Length is not supported; send Upload-Length",
        ));
    }
    let length = header_i64(&headers, "upload-length")?
        .ok_or_else(|| ApiError::bad_request("Upload-Length is required"))?;
    if length <= 0 {
        return Err(ApiError::bad_request("Upload-Length must be positive"));
    }
    if u64::try_from(length).unwrap_or(u64::MAX) > state.max_upload_bytes {
        return Err(ApiError::payload_too_large(format!(
            "uploads are limited to {} bytes",
            state.max_upload_bytes
        )));
    }

    let metadata = parse_metadata(headers.get("upload-metadata"))?;
    let filename = metadata
        .get("filename")
        .map(|name| sanitize_filename(name))
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ApiError::bad_request("Upload-Metadata must include filename"))?;
    let mime = metadata
        .get("filetype")
        .map(|mime| mime.trim().to_ascii_lowercase())
        .filter(|mime| !mime.is_empty())
        .ok_or_else(|| ApiError::bad_request("Upload-Metadata must include filetype"))?;
    if AssetKind::from_mime(&mime).is_none() {
        return Err(ApiError::unsupported_media_type(format!(
            "{mime} is not a video, image or audio type"
        )));
    }

    let id = UploadId::generate();
    let expires_at = Utc::now() + expiry();
    uploads::create(&state.db, id, user, length, &filename, &mime, expires_at).await?;
    let staged = staged_file(&state, id)?;
    if let Err(err) = create_empty(&staged).await {
        uploads::delete(&state.db, id).await?;
        return Err(ApiError::internal(&err));
    }
    info!(upload_id = %id, %filename, %mime, length, "upload created");

    Ok((
        StatusCode::CREATED,
        [
            (header::LOCATION, format!("uploads/{id}")),
            (
                header::HeaderName::from_static("upload-expires"),
                http_date(expires_at),
            ),
        ],
    )
        .into_response())
}

/// Where an upload is (tus HEAD): `Upload-Offset` says where to resume.
#[utoipa::path(
    head,
    path = "/uploads/{id}",
    tag = "uploads",
    operation_id = "getUploadOffset",
    params(
        ("id" = UploadId, Path, description = "Upload id"),
        ("Tus-Resumable" = String, Header, description = "Must be 1.0.0"),
    ),
    responses(
        (status = 200, description = "Upload state", headers(
            ("Upload-Offset" = i64, description = "Bytes received so far"),
            ("Upload-Length" = i64, description = "Total size"),
            ("Upload-Expires" = String),
            ("Hornbill-Asset-Id" = String, description = "Present once the upload became an asset"),
        )),
        (status = 404, description = "Unknown or expired upload"),
    )
)]
async fn upload_status(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<UploadId>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_tus(&headers)?;
    let row = uploads::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("upload not found"))?;
    let mut response = upload_headers(
        StatusCode::OK,
        row.received_bytes,
        row.expires_at,
        row.asset_id,
    );
    let headers = response.headers_mut();
    headers.insert("upload-length", HeaderValue::from(row.length));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// Append bytes (tus PATCH). `Upload-Offset` must equal the server's offset.
/// The request that completes the upload creates the asset; its id comes
/// back in `Hornbill-Asset-Id`. An empty PATCH at the final offset retries a
/// failed completion.
#[utoipa::path(
    patch,
    path = "/uploads/{id}",
    tag = "uploads",
    operation_id = "appendUpload",
    params(
        ("id" = UploadId, Path, description = "Upload id"),
        ("Tus-Resumable" = String, Header, description = "Must be 1.0.0"),
        ("Upload-Offset" = i64, Header, description = "Offset these bytes start at"),
    ),
    request_body(content_type = "application/offset+octet-stream", description = "The next bytes of the file"),
    responses(
        (status = 204, description = "Bytes stored", headers(
            ("Upload-Offset" = i64, description = "New offset"),
            ("Upload-Expires" = String),
            ("Hornbill-Asset-Id" = String, description = "Present when this request completed the upload"),
        )),
        (status = 400, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Upload-Offset mismatch", body = Problem),
        (status = 415, description = "Wrong Content-Type", body = Problem),
    )
)]
async fn append_upload(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<UploadId>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    require_tus(&headers)?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if content_type != OFFSET_OCTET_STREAM {
        return Err(ApiError::unsupported_media_type(format!(
            "Content-Type must be {OFFSET_OCTET_STREAM}"
        )));
    }
    let offset = header_i64(&headers, "upload-offset")?
        .ok_or_else(|| ApiError::bad_request("Upload-Offset is required"))?;

    // Serialise requests for the same upload; re-read the row under the lock.
    let session = state.uploads.session(id);
    let mut session = session.lock().await;
    let row = uploads::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("upload not found"))?;

    if let Some(asset_id) = row.asset_id {
        // Already finished: repeat the final answer (idempotent retries).
        if offset == row.length {
            return Ok(upload_headers(
                StatusCode::NO_CONTENT,
                row.length,
                row.expires_at,
                Some(asset_id),
            ));
        }
        return Err(ApiError::offset_mismatch(row.length));
    }
    if offset != row.received_bytes {
        return Err(ApiError::offset_mismatch(row.received_bytes));
    }

    let staged = staged_file(&state, id)?;
    let outcome = append_body(&staged, &row, body, &mut session).await?;
    let expires_at = Utc::now() + expiry();
    uploads::set_received(&state.db, id, outcome.received, expires_at).await?;

    match outcome.stop {
        Some(Stop::TooLong) => {
            return Err(ApiError::bad_request(
                "the request body goes past Upload-Length",
            ));
        }
        Some(Stop::Interrupted) => {
            return Err(ApiError::bad_request(
                "upload interrupted; resume from Upload-Offset",
            ));
        }
        None => {}
    }

    let asset_id = if outcome.received == row.length {
        let asset_id = finalize(&state, &row, &mut session).await?;
        drop(session);
        state.uploads.remove(id);
        Some(asset_id)
    } else {
        None
    };
    Ok(upload_headers(
        StatusCode::NO_CONTENT,
        outcome.received,
        expires_at,
        asset_id,
    ))
}

/// Cancel an upload and discard its bytes (tus termination).
#[utoipa::path(
    delete,
    path = "/uploads/{id}",
    tag = "uploads",
    operation_id = "terminateUpload",
    params(
        ("id" = UploadId, Path, description = "Upload id"),
        ("Tus-Resumable" = String, Header, description = "Must be 1.0.0"),
    ),
    responses(
        (status = 204, description = "Upload discarded"),
        (status = 404, body = Problem),
    )
)]
async fn terminate_upload(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<UploadId>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    require_tus(&headers)?;
    let session = state.uploads.session(id);
    let _guard = session.lock().await;
    uploads::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("upload not found"))?;
    uploads::delete(&state.db, id).await?;
    remove_if_exists(&staged_file(&state, id)?).await;
    state.uploads.remove(id);
    Ok(StatusCode::NO_CONTENT)
}

/// Delete expired uploads and their staged bytes. Run periodically.
pub async fn sweep_expired(state: &AppState) -> Result<usize, ApiError> {
    let expired = uploads::delete_expired(&state.db).await?;
    for id in &expired {
        remove_if_exists(&staged_file(state, *id)?).await;
        state.uploads.remove(*id);
    }
    if !expired.is_empty() {
        info!(count = expired.len(), "swept expired uploads");
    }
    Ok(expired.len())
}

enum Stop {
    TooLong,
    Interrupted,
}

struct AppendOutcome {
    received: i64,
    stop: Option<Stop>,
}

/// Stream the request body onto the staged file. Bytes that arrived before a
/// dropped connection are kept, so the client can resume after them.
async fn append_body(
    staged: &FsPath,
    row: &UploadRow,
    body: Body,
    session: &mut UploadSession,
) -> Result<AppendOutcome, ApiError> {
    let offset = row.received_bytes;
    let start = u64::try_from(offset).unwrap_or(0);
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(staged)
        .await
        .map_err(|err| ApiError::internal(&err))?;
    // Drop bytes written after the last recorded offset (a crash between the
    // write and the database update), then continue from the offset.
    file.set_len(start)
        .await
        .map_err(|err| ApiError::internal(&err))?;
    file.seek(SeekFrom::Start(start))
        .await
        .map_err(|err| ApiError::internal(&err))?;
    let mut file = tokio::io::BufWriter::with_capacity(1 << 20, file);

    session.prepare(offset);
    let mut received = offset;
    let mut stop = None;
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            stop = Some(Stop::Interrupted);
            break;
        };
        let Ok(data) = frame.into_data() else {
            continue; // trailers
        };
        let len = i64::try_from(data.len()).unwrap_or(i64::MAX);
        if len > row.length - received {
            stop = Some(Stop::TooLong);
            break;
        }
        file.write_all(&data)
            .await
            .map_err(|err| ApiError::internal(&err))?;
        session.update(&data);
        received += len;
    }
    file.flush().await.map_err(|err| ApiError::internal(&err))?;
    file.get_ref()
        .sync_data()
        .await
        .map_err(|err| ApiError::internal(&err))?;
    Ok(AppendOutcome { received, stop })
}

/// Turn a complete upload into an asset (or reuse the owner's identical one).
async fn finalize(
    state: &AppState,
    row: &UploadRow,
    session: &mut UploadSession,
) -> Result<AssetId, ApiError> {
    let staged = staged_file(state, row.id)?;
    let checksum = match session.finish(row.length) {
        Some(hex) => hex,
        None => hash_file(&staged).await?,
    };
    let checksum = Checksum::parse(&checksum).map_err(|err| ApiError::internal(&err))?;

    if let Some(existing) =
        assets::find_by_checksum(&state.db, row.owner_id, checksum.as_str()).await?
    {
        remove_if_exists(&staged).await;
        uploads::set_asset(&state.db, row.id, existing).await?;
        info!(upload_id = %row.id, asset_id = %existing, "upload deduplicated");
        return Ok(existing);
    }

    let kind = AssetKind::from_mime(&row.mime)
        .ok_or_else(|| ApiError::internal(&format!("upload {} has mime {}", row.id, row.mime)))?;
    let extension = extension_for(&row.filename, &row.mime);
    let dest = content_path(row.owner_id, &checksum, &extension)
        .map_err(|err| ApiError::internal(&err))?;
    state
        .storage
        .ingest(&staged, &dest)
        .await
        .map_err(|err| ApiError::internal(&err))?;

    let mut tx = state.db.begin().await?;
    let inserted = assets::insert(
        &mut *tx,
        &NewAsset {
            id: AssetId::generate(),
            owner_id: row.owner_id,
            checksum: checksum.as_str(),
            original_path: dest.as_str(),
            original_filename: &row.filename,
            mime: &row.mime,
            kind,
            size_bytes: row.length,
        },
    )
    .await?;
    let asset_id = match inserted {
        Some(asset_id) => {
            hornbill_queue::enqueue_payload(
                &mut tx,
                &MediaProbe { asset_id },
                &EnqueueOptions::for_kind(hornbill_core::JobKind::MediaProbe),
            )
            .await
            .map_err(|err| ApiError::internal(&err))?;
            asset_id
        }
        // An identical upload by the same owner finished concurrently.
        None => assets::find_by_checksum(&mut *tx, row.owner_id, checksum.as_str())
            .await?
            .ok_or_else(|| ApiError::internal(&"deduplicated asset disappeared"))?,
    };
    uploads::set_asset(&mut *tx, row.id, asset_id).await?;
    tx.commit().await?;

    if inserted.is_none() {
        // Our copy is a duplicate; drop it unless it is the winner's file.
        let winner = assets::get(&state.db, row.owner_id, asset_id).await?;
        if winner.is_none_or(|winner| winner.original_path != dest.as_str())
            && let Err(err) = state.storage.delete(&dest).await
        {
            warn!(error = %err, "could not remove duplicate upload");
        }
    }
    info!(upload_id = %row.id, %asset_id, path = %dest, "upload finished");
    Ok(asset_id)
}

async fn hash_file(path: &FsPath) -> Result<String, ApiError> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|err| ApiError::internal(&err))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file
            .read(&mut buffer)
            .await
            .map_err(|err| ApiError::internal(&err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

fn staged_file(state: &AppState, id: UploadId) -> Result<std::path::PathBuf, ApiError> {
    let rel = staging_path(id).map_err(|err| ApiError::internal(&err))?;
    Ok(state.storage.absolute(&rel))
}

async fn create_empty(path: &FsPath) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::File::create(path).await.map(|_| ())
}

async fn remove_if_exists(path: &FsPath) {
    if let Err(err) = tokio::fs::remove_file(path).await
        && err.kind() != std::io::ErrorKind::NotFound
    {
        warn!(path = %path.display(), error = %err, "could not remove staged upload");
    }
}

fn upload_headers(
    status: StatusCode,
    offset: i64,
    expires_at: DateTime<Utc>,
    asset_id: Option<AssetId>,
) -> Response {
    let mut response = status.into_response();
    let headers = response.headers_mut();
    headers.insert("upload-offset", HeaderValue::from(offset));
    if let Ok(value) = HeaderValue::from_str(&http_date(expires_at)) {
        headers.insert("upload-expires", value);
    }
    if let Some(asset_id) = asset_id
        && let Ok(value) = HeaderValue::from_str(&asset_id.to_string())
    {
        headers.insert(ASSET_ID_HEADER, value);
    }
    response
}

fn require_tus(headers: &HeaderMap) -> Result<(), ApiError> {
    match headers.get("tus-resumable").and_then(|v| v.to_str().ok()) {
        Some(TUS_VERSION) => Ok(()),
        _ => Err(ApiError::precondition_failed(format!(
            "Tus-Resumable: {TUS_VERSION} is required"
        ))),
    }
}

fn header_i64(headers: &HeaderMap, name: &str) -> Result<Option<i64>, ApiError> {
    headers
        .get(name)
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|text| text.trim().parse::<i64>().ok())
                .ok_or_else(|| ApiError::bad_request(format!("{name} must be an integer")))
        })
        .transpose()
}

/// Parse tus `Upload-Metadata`: comma-separated `key base64value` pairs.
fn parse_metadata(value: Option<&HeaderValue>) -> Result<HashMap<String, String>, ApiError> {
    let Some(value) = value else {
        return Ok(HashMap::new());
    };
    let text = value
        .to_str()
        .map_err(|_| ApiError::bad_request("Upload-Metadata must be ASCII"))?;
    let mut out = HashMap::new();
    for pair in text
        .split(',')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
    {
        let (key, encoded) = pair.split_once(' ').unwrap_or((pair, ""));
        let decoded = BASE64
            .decode(encoded.trim())
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(|| {
                ApiError::bad_request(format!(
                    "Upload-Metadata value for {key} is not base64 UTF-8"
                ))
            })?;
        out.insert(key.to_owned(), decoded);
    }
    Ok(out)
}

/// Keep only the final path component, drop control characters, cap length.
fn sanitize_filename(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_FILENAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// RFC 9110 HTTP-date, e.g. `Sun, 06 Nov 1994 08:49:37 GMT`.
fn http_date(time: DateTime<Utc>) -> String {
    time.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tus_metadata() {
        let value =
            HeaderValue::from_static("filename YmVhY2gubXA0,filetype dmlkZW8vbXA0,is_confidential");
        let metadata = parse_metadata(Some(&value)).unwrap();
        assert_eq!(metadata["filename"], "beach.mp4");
        assert_eq!(metadata["filetype"], "video/mp4");
        assert_eq!(metadata["is_confidential"], "");
        assert!(parse_metadata(Some(&HeaderValue::from_static("filename !!!"))).is_err());
    }

    #[test]
    fn sanitizes_filenames() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("C:\\Users\\me\\clip.MOV"), "clip.MOV");
        assert_eq!(sanitize_filename("bad\u{0}name.mp4"), "badname.mp4");
        assert_eq!(
            sanitize_filename(&"x".repeat(400)).len(),
            MAX_FILENAME_CHARS
        );
    }

    #[test]
    fn formats_http_dates() {
        let time = DateTime::parse_from_rfc3339("1994-11-06T08:49:37Z")
            .unwrap()
            .to_utc();
        assert_eq!(http_date(time), "Sun, 06 Nov 1994 08:49:37 GMT");
    }
}
