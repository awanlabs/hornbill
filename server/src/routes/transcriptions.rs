//! Server transcription (captions): the editor uploads its timeline mix as a
//! 16 kHz WAV; an ml worker transcribes it with the machine-learning service.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use chrono::{DateTime, Utc};
use hornbill_core::payloads::MlTranscribe;
use hornbill_core::{
    AsrBackend, AsrModel, JobKind, ProjectId, TranscriptSegment, TranscriptionId,
    TranscriptionStatus,
};
use hornbill_db::transcriptions::{self, NewTranscription, TranscriptionRow};
use hornbill_queue::EnqueueOptions;
use hornbill_storage::{RelPath, Storage, transcription_audio_path};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tracing::warn;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::{ApiError, Problem};
use crate::extract::Path;

/// Largest accepted upload: a little over 4 hours of 16 kHz mono 16-bit audio.
pub const MAX_AUDIO_BYTES: usize = 512 * 1024 * 1024;
/// Longest accepted audio, in seconds.
pub const MAX_AUDIO_SECONDS: f64 = 4.0 * 60.0 * 60.0;
const LIST_LIMIT: i64 = 100;
const REQUIRED_SAMPLE_RATE: u32 = 16_000;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(create_transcription, list_transcriptions))
        .routes(routes!(get_transcription, delete_transcription))
        .routes(routes!(cancel_transcription))
        .layer(DefaultBodyLimit::max(MAX_AUDIO_BYTES))
}

/// What a WAV header says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub seconds: f64,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Parse a PCM WAV header (the first few KB of the file). Requires 16 kHz,
/// what the editor and the machine-learning service use.
pub fn parse_wav_header(head: &[u8]) -> Result<WavInfo, String> {
    if head.get(0..4) != Some(b"RIFF".as_slice()) || head.get(8..12) != Some(b"WAVE".as_slice()) {
        return Err("not a WAV file".into());
    }
    let mut at = 12;
    let mut format: Option<(u16, u16, u32, u16)> = None;
    while let (Some(id), Some(size)) = (head.get(at..at + 4), u32_at(head, at + 4)) {
        let body = at + 8;
        match id {
            b"fmt " => {
                let fields = (
                    u16_at(head, body),
                    u16_at(head, body + 2),
                    u32_at(head, body + 4),
                    u16_at(head, body + 14),
                );
                let (Some(audio_format), Some(channels), Some(rate), Some(bits)) = fields else {
                    return Err("truncated fmt chunk".into());
                };
                format = Some((audio_format, channels, rate, bits));
            }
            b"data" => {
                let (audio_format, channels, sample_rate, bits) =
                    format.ok_or("data chunk before fmt chunk")?;
                // 1 = PCM; 0xFFFE = WAVE_FORMAT_EXTENSIBLE (PCM in practice here)
                if audio_format != 1 && audio_format != 0xFFFE {
                    return Err("only PCM WAV is supported".into());
                }
                if sample_rate != REQUIRED_SAMPLE_RATE {
                    return Err(format!(
                        "sample rate must be {REQUIRED_SAMPLE_RATE} Hz, got {sample_rate}"
                    ));
                }
                if channels == 0 || !matches!(bits, 8 | 16 | 32) {
                    return Err("unsupported channel count or sample size".into());
                }
                let bytes_per_second =
                    f64::from(sample_rate) * f64::from(channels) * f64::from(bits / 8);
                return Ok(WavInfo {
                    sample_rate,
                    channels,
                    bits_per_sample: bits,
                    seconds: f64::from(size) / bytes_per_second,
                });
            }
            _ => {}
        }
        // Chunks are padded to an even size.
        at = body + size as usize + (size as usize & 1);
    }
    Err("no data chunk in the first part of the file".into())
}

/// A server transcription.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Transcription {
    pub id: TranscriptionId,
    pub project_id: Option<ProjectId>,
    pub model: AsrModel,
    /// `null`: the machine-learning service's default.
    pub backend_requested: Option<AsrBackend>,
    pub backend_used: Option<AsrBackend>,
    /// `null`: detect.
    pub language_requested: Option<String>,
    /// Detected (or requested) language, once ready.
    pub language: Option<String>,
    pub word_timestamps: bool,
    pub status: TranscriptionStatus,
    pub progress: Option<f32>,
    pub audio_seconds: f32,
    /// The result, when `status` is `ready` (not included in listings).
    pub segments: Option<Vec<TranscriptSegment>>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl From<TranscriptionRow> for Transcription {
    fn from(row: TranscriptionRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            model: row.model,
            backend_requested: row.backend_requested,
            backend_used: row.backend_used,
            language_requested: row.language_requested,
            language: row.language,
            word_timestamps: row.word_timestamps,
            status: row.status,
            progress: row.progress,
            audio_seconds: row.audio_seconds,
            segments: row.segments.map(|json| json.0),
            error: row.error,
            created_at: row.created_at,
            finished_at: row.finished_at,
        }
    }
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct CreateTranscriptionQuery {
    /// Whisper model (default `whisper-small`).
    #[serde(default)]
    pub model: Option<AsrModel>,
    /// Backend; omit for the service default (`faster-whisper`).
    #[serde(default)]
    pub backend: Option<AsrBackend>,
    /// ISO language code (e.g. `en`, `ms`); omit or `auto` to detect.
    #[serde(default)]
    pub language: Option<String>,
    /// Ask for word timestamps (faster-whisper only).
    #[serde(default)]
    pub word_timestamps: bool,
    /// The project these captions are for.
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ListTranscriptionsQuery {
    pub project_id: Option<ProjectId>,
}

/// `None` for auto-detect; an error for anything that isn't a language code.
fn normalise_language(language: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(language) = language
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "auto")
    else {
        return Ok(None);
    };
    let valid = language.len() <= 12
        && language
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '-')
        && language
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic());
    if valid {
        Ok(Some(language.to_ascii_lowercase()))
    } else {
        Err(ApiError::unprocessable(
            "language must be a code such as en or ms",
            Vec::new(),
        ))
    }
}

async fn remove_quietly(path: &std::path::Path) {
    if let Err(err) = tokio::fs::remove_file(path).await
        && err.kind() != std::io::ErrorKind::NotFound
    {
        warn!(path = %path.display(), error = %err, "could not remove file");
    }
}

/// Stream the request body to `path`, returning the first bytes for the header.
async fn save_body(body: Body, path: &std::path::Path) -> Result<Vec<u8>, ApiError> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| ApiError::internal(&err))?;
    }
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|err| ApiError::internal(&err))?;
    let mut head = Vec::with_capacity(4096);
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let frame =
            frame.map_err(|err| ApiError::payload_too_large(format!("upload failed: {err}")))?;
        if let Some(data) = frame.data_ref() {
            if head.len() < 4096 {
                head.extend_from_slice(&data[..data.len().min(4096 - head.len())]);
            }
            file.write_all(data)
                .await
                .map_err(|err| ApiError::internal(&err))?;
        }
    }
    file.flush().await.map_err(|err| ApiError::internal(&err))?;
    Ok(head)
}

/// Transcribe audio on the server. The body is a 16 kHz PCM WAV (the
/// editor's timeline mix); an ml worker picks it up.
#[utoipa::path(
    post,
    path = "/transcriptions",
    tag = "transcriptions",
    operation_id = "createTranscription",
    params(CreateTranscriptionQuery),
    request_body(content = Vec<u8>, content_type = "audio/wav", description = "16 kHz PCM WAV"),
    responses(
        (status = 201, body = Transcription),
        (status = 401, body = Problem),
        (status = 404, description = "Project not found", body = Problem),
        (status = 413, description = "Too large", body = Problem),
        (status = 415, description = "Not audio/wav", body = Problem),
        (status = 422, description = "Not a 16 kHz PCM WAV, too long, or bad options", body = Problem),
    )
)]
async fn create_transcription(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<CreateTranscriptionQuery>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, axum::Json<Transcription>), ApiError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !matches!(
        content_type.split(';').next().unwrap_or_default().trim(),
        "audio/wav" | "audio/x-wav" | "audio/wave"
    ) {
        return Err(ApiError::unsupported_media_type(
            "send the audio as audio/wav",
        ));
    }
    let language = normalise_language(query.language.as_deref())?;
    if let Some(project_id) = query.project_id
        && hornbill_db::projects::get(&state.db, user, project_id)
            .await?
            .is_none()
    {
        return Err(ApiError::not_found("project not found"));
    }

    let id = TranscriptionId::generate();
    let path = transcription_audio_path(id).map_err(|err| ApiError::internal(&err))?;
    let absolute = state.storage.absolute(&path);
    let head = match save_body(body, &absolute).await {
        Ok(head) => head,
        Err(err) => {
            remove_quietly(&absolute).await;
            return Err(err);
        }
    };
    let info = match parse_wav_header(&head) {
        Ok(info) if info.seconds > 0.0 && info.seconds <= MAX_AUDIO_SECONDS => info,
        Ok(info) => {
            remove_quietly(&absolute).await;
            return Err(ApiError::unprocessable(
                format!(
                    "audio must be between 0 and {MAX_AUDIO_SECONDS} s, got {:.0} s",
                    info.seconds
                ),
                Vec::new(),
            ));
        }
        Err(reason) => {
            remove_quietly(&absolute).await;
            return Err(ApiError::unprocessable(reason, Vec::new()));
        }
    };

    #[allow(clippy::cast_possible_truncation)]
    let audio_seconds = info.seconds as f32;
    let mut tx = state.db.begin().await?;
    let mut row = transcriptions::insert(
        &mut *tx,
        &NewTranscription {
            id,
            owner_id: user,
            project_id: query.project_id,
            audio_path: path.as_str(),
            audio_seconds,
            model: query.model.unwrap_or_default(),
            backend: query.backend,
            language: language.as_deref(),
            word_timestamps: query.word_timestamps,
        },
    )
    .await?;
    let job_id = hornbill_queue::enqueue_payload(
        &mut tx,
        &MlTranscribe {
            transcription_id: id,
        },
        &EnqueueOptions::for_kind(JobKind::MlTranscribe),
    )
    .await
    .map_err(|err| ApiError::internal(&err))?;
    transcriptions::set_job(&mut *tx, id, job_id).await?;
    tx.commit().await?;
    row.job_id = Some(job_id);
    Ok((StatusCode::CREATED, axum::Json(row.into())))
}

/// Your transcriptions, newest first (up to 100; without segments).
#[utoipa::path(
    get,
    path = "/transcriptions",
    tag = "transcriptions",
    operation_id = "listTranscriptions",
    params(ListTranscriptionsQuery),
    responses((status = 200, body = Vec<Transcription>), (status = 401, body = Problem))
)]
async fn list_transcriptions(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<ListTranscriptionsQuery>,
) -> Result<axum::Json<Vec<Transcription>>, ApiError> {
    let rows = transcriptions::list(&state.db, user, query.project_id, LIST_LIMIT).await?;
    Ok(axum::Json(
        rows.into_iter().map(Transcription::from).collect(),
    ))
}

/// A transcription, with its segments once ready.
#[utoipa::path(
    get,
    path = "/transcriptions/{id}",
    tag = "transcriptions",
    operation_id = "getTranscription",
    params(("id" = TranscriptionId, Path, description = "Transcription id")),
    responses((status = 200, body = Transcription), (status = 401, body = Problem), (status = 404, body = Problem))
)]
async fn get_transcription(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<TranscriptionId>,
) -> Result<axum::Json<Transcription>, ApiError> {
    let row = transcriptions::get(&state.db, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("transcription not found"))?;
    Ok(axum::Json(row.into()))
}

/// Stop a queued or running transcription.
#[utoipa::path(
    post,
    path = "/transcriptions/{id}/cancel",
    tag = "transcriptions",
    operation_id = "cancelTranscription",
    params(("id" = TranscriptionId, Path, description = "Transcription id")),
    responses(
        (status = 200, body = Transcription),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Already finished", body = Problem),
    )
)]
async fn cancel_transcription(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<TranscriptionId>,
) -> Result<axum::Json<Transcription>, ApiError> {
    let mut tx = state.db.begin().await?;
    let Some(row) = transcriptions::cancel(&mut *tx, user, id).await? else {
        return match transcriptions::get(&mut *tx, user, id).await? {
            Some(_) => Err(ApiError::already_exists("transcription already finished")),
            None => Err(ApiError::not_found("transcription not found")),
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

/// Delete a transcription (cancelling it first if active) and its audio.
#[utoipa::path(
    delete,
    path = "/transcriptions/{id}",
    tag = "transcriptions",
    operation_id = "deleteTranscription",
    params(("id" = TranscriptionId, Path, description = "Transcription id")),
    responses((status = 204, description = "Deleted"), (status = 401, body = Problem), (status = 404, body = Problem))
)]
async fn delete_transcription(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<TranscriptionId>,
) -> Result<StatusCode, ApiError> {
    let mut tx = state.db.begin().await?;
    let row = transcriptions::delete(&mut *tx, user, id)
        .await?
        .ok_or_else(|| ApiError::not_found("transcription not found"))?;
    if let (true, Some(job_id)) = (row.status.is_active(), row.job_id) {
        hornbill_queue::cancel(&mut *tx, job_id)
            .await
            .map_err(|err| ApiError::internal(&err))?;
    }
    tx.commit().await?;
    if let Ok(path) = RelPath::new(row.audio_path.as_str())
        && let Err(err) = state.storage.delete(&path).await
    {
        warn!(transcription = %id, error = %err, "could not delete transcription audio");
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal PCM WAV header (+ `data_bytes` of silence).
    pub fn wav(rate: u32, channels: u16, bits: u16, data_bytes: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(channels) * u32::from(bits / 8)).to_le_bytes());
        out.extend_from_slice(&(channels * bits / 8).to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.resize(out.len() + data_bytes as usize, 0);
        out
    }

    #[test]
    fn parses_16khz_pcm_and_computes_duration() {
        let info = parse_wav_header(&wav(16_000, 1, 16, 64_000)).unwrap();
        assert_eq!(
            (info.sample_rate, info.channels, info.bits_per_sample),
            (16_000, 1, 16)
        );
        assert!((info.seconds - 2.0).abs() < 1e-9);
        let stereo = parse_wav_header(&wav(16_000, 2, 16, 64_000)).unwrap();
        assert!((stereo.seconds - 1.0).abs() < 1e-9);
    }

    #[test]
    fn skips_extra_chunks_and_rejects_wrong_audio() {
        // A LIST chunk before fmt, as some encoders write.
        let mut with_list = b"RIFF\0\0\0\0WAVELIST\x04\0\0\0abcd".to_vec();
        with_list.extend_from_slice(&wav(16_000, 1, 16, 32_000)[12..]);
        assert!((parse_wav_header(&with_list).unwrap().seconds - 1.0).abs() < 1e-9);

        assert!(
            parse_wav_header(b"ID3 not a wav at all")
                .unwrap_err()
                .contains("not a WAV")
        );
        assert!(
            parse_wav_header(&wav(44_100, 1, 16, 100))
                .unwrap_err()
                .contains("16000")
        );
        assert!(parse_wav_header(&wav(16_000, 1, 24, 100)).is_err());
    }

    #[test]
    fn languages() {
        assert_eq!(normalise_language(None).unwrap(), None);
        assert_eq!(normalise_language(Some("auto")).unwrap(), None);
        assert_eq!(
            normalise_language(Some(" MS ")).unwrap().as_deref(),
            Some("ms")
        );
        assert_eq!(
            normalise_language(Some("zh-Hant")).unwrap().as_deref(),
            Some("zh-hant")
        );
        assert!(normalise_language(Some("en; drop table")).is_err());
    }
}
