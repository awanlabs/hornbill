//! Job handlers: the I/O shell around the pure modules. Each handler loads
//! the asset, runs one tool, stores the result, and records it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use hornbill_core::payloads::{MediaProbe, MediaProxy, MediaThumbnail, MediaWaveform};
use hornbill_core::{AssetId, AssetKind, JobKind};
use hornbill_db::assets::{self, AssetRow, MediaInfoUpdate, NewAssetFile};
use hornbill_queue::{EnqueueOptions, JobContext, JobError, JobHandler, enqueue_payload};
use hornbill_storage::{LocalFs, RelPath, Storage};
use tracing::{info, warn};

use crate::ffmpeg::{ToolError, Tools};
use crate::probe::{self, MediaInfo};
use crate::waveform::Peaks;
use crate::{commands, progress};

/// Height of edit proxies.
pub const PROXY_HEIGHT: u32 = 720;
const PROBE_TIMEOUT: Duration = Duration::from_secs(120);
const THUMBNAIL_TIMEOUT: Duration = Duration::from_secs(300);
const MIN_LONG_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Longest error message stored on an asset.
const MAX_ERROR_CHARS: usize = 500;

/// A finished output, before it is moved into place and recorded.
#[derive(Debug, Clone, Copy)]
struct DerivedFile<'a> {
    /// File name under `derived/{asset}/`.
    name: &'a str,
    /// `asset_files.kind`.
    kind: &'a str,
    mime: &'a str,
    dimensions: (Option<i32>, Option<i32>),
}

/// What every media handler needs.
#[derive(Debug, Clone)]
pub struct Media {
    pub storage: LocalFs,
    pub tools: Tools,
}

impl Media {
    fn absolute(&self, path: &str) -> Result<std::path::PathBuf, JobError> {
        let rel = RelPath::new(path).map_err(JobError::permanent)?;
        Ok(self.storage.absolute(&rel))
    }

    /// Run a short ffprobe on a file we produced, to record its exact size.
    async fn dimensions(
        &self,
        ctx: &JobContext,
        file: &std::path::Path,
    ) -> (Option<i32>, Option<i32>) {
        let output = self
            .tools
            .ffprobe(commands::probe(file), PROBE_TIMEOUT, ctx.cancellation())
            .await;
        output
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|json| probe::parse(&json, AssetKind::Image).ok())
            .map_or((None, None), |info| (info.width, info.height))
    }

    /// Move a finished temp file into `derived/{asset}/{name}` and record it.
    async fn store_derived(
        &self,
        ctx: &JobContext,
        asset_id: AssetId,
        temp: &std::path::Path,
        file: DerivedFile<'_>,
    ) -> Result<(), JobError> {
        let dest = derived_path(asset_id, file.name)?;
        self.storage
            .ingest(temp, &dest)
            .await
            .map_err(JobError::retryable)?;
        let size_bytes = tokio::fs::metadata(self.storage.absolute(&dest))
            .await
            .map_err(JobError::retryable)?
            .len();
        let recorded = assets::upsert_file(
            ctx.pool(),
            &NewAssetFile {
                asset_id,
                kind: file.kind,
                path: dest.as_str(),
                mime: file.mime,
                size_bytes: i64::try_from(size_bytes).unwrap_or(i64::MAX),
                width: file.dimensions.0,
                height: file.dimensions.1,
            },
        )
        .await
        .map_err(JobError::retryable)?;
        if !recorded {
            // The asset was deleted while we worked: don't leave the file behind.
            let _ = self.storage.delete(&dest).await;
        }
        Ok(())
    }
}

/// `derived/{asset}/{name}` under the storage root.
pub fn derived_path(asset_id: AssetId, name: &str) -> Result<RelPath, JobError> {
    RelPath::new(format!("derived/{asset_id}/{name}")).map_err(JobError::permanent)
}

/// A temp output path next to the final one (same filesystem → rename).
async fn temp_output(
    media: &Media,
    asset_id: AssetId,
    name: &str,
) -> Result<std::path::PathBuf, JobError> {
    let rel = derived_path(asset_id, &format!(".tmp-{name}"))?;
    let path = media.storage.absolute(&rel);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(JobError::retryable)?;
    }
    Ok(path)
}

/// Load the asset; `None` (job succeeds as a no-op) if it was deleted.
async fn load(ctx: &JobContext, asset_id: AssetId) -> Result<Option<AssetRow>, JobError> {
    let asset = assets::get_by_id(ctx.pool(), asset_id)
        .await
        .map_err(JobError::retryable)?;
    if asset.is_none() {
        info!(%asset_id, "asset no longer exists; skipping");
    }
    Ok(asset)
}

/// Timeout for jobs that scale with media length.
fn long_timeout(duration_ms: Option<i64>, factor: u64) -> Duration {
    let media = Duration::from_millis(u64::try_from(duration_ms.unwrap_or(0)).unwrap_or(0));
    (media * u32::try_from(factor).unwrap_or(1)).max(MIN_LONG_TIMEOUT)
}

fn truncate(message: &str) -> String {
    message.chars().take(MAX_ERROR_CHARS).collect()
}

// ---------------------------------------------------------------- probe ---

/// Reads duration, size, frame rate and codecs, marks the asset ready, and
/// queues the follow-up jobs for its kind.
#[derive(Debug, Clone)]
pub struct ProbeHandler {
    pub media: Media,
}

impl JobHandler for ProbeHandler {
    type Payload = MediaProbe;

    async fn handle(&self, ctx: &JobContext, payload: MediaProbe) -> Result<(), JobError> {
        let Some(asset) = load(ctx, payload.asset_id).await? else {
            return Ok(());
        };
        let original = self.media.absolute(&asset.original_path)?;

        let stdout = match self
            .media
            .tools
            .ffprobe(
                commands::probe(&original),
                PROBE_TIMEOUT,
                ctx.cancellation(),
            )
            .await
        {
            Ok(stdout) => stdout,
            Err(err) if err.is_input_error() => {
                return fail_asset(ctx, &asset, &err.to_string()).await;
            }
            Err(err) => return Err(err.into_job_error()),
        };
        let json = String::from_utf8_lossy(&stdout);
        let info = match probe::parse(&json, asset.kind) {
            Ok(info) => info,
            Err(err) => return fail_asset(ctx, &asset, &format!("unsupported file: {err}")).await,
        };

        let mut tx = ctx.pool().begin().await.map_err(JobError::retryable)?;
        if !assets::set_media_info(&mut *tx, asset.id, &to_update(&info))
            .await
            .map_err(JobError::retryable)?
        {
            return Ok(()); // deleted meanwhile
        }
        enqueue_follow_ups(&mut tx, asset.id, asset.kind, &info).await?;
        tx.commit().await.map_err(JobError::retryable)?;
        info!(asset_id = %asset.id, duration_ms = ?info.duration_ms, width = ?info.width, height = ?info.height, "probed");
        Ok(())
    }
}

/// Mark the asset failed with a readable reason; the job fails permanently.
async fn fail_asset(ctx: &JobContext, asset: &AssetRow, reason: &str) -> Result<(), JobError> {
    let reason = truncate(reason);
    assets::mark_failed(ctx.pool(), asset.id, &reason)
        .await
        .map_err(JobError::retryable)?;
    warn!(asset_id = %asset.id, %reason, "asset failed processing");
    Err(JobError::permanent(reason))
}

fn to_update(info: &MediaInfo) -> MediaInfoUpdate {
    MediaInfoUpdate {
        duration_ms: info.duration_ms,
        width: info.width,
        height: info.height,
        fps_num: info.fps.map(|(num, _)| num),
        fps_den: info.fps.map(|(_, den)| den),
        codec: info.codec.clone(),
        has_audio: info.has_audio,
    }
}

/// The jobs an asset needs after probing, by kind.
pub fn follow_ups(kind: AssetKind, info: &MediaInfo) -> Vec<JobKind> {
    let mut jobs = Vec::new();
    if matches!(kind, AssetKind::Video | AssetKind::Image) {
        jobs.push(JobKind::MediaThumbnail);
    }
    if kind != AssetKind::Image && info.has_audio {
        jobs.push(JobKind::MediaWaveform);
    }
    if kind == AssetKind::Video {
        jobs.push(JobKind::MediaProxy);
    }
    jobs
}

async fn enqueue_follow_ups(
    tx: &mut sqlx::PgConnection,
    asset_id: AssetId,
    kind: AssetKind,
    info: &MediaInfo,
) -> Result<(), JobError> {
    for job in follow_ups(kind, info) {
        let options = EnqueueOptions::for_kind(job);
        let enqueued = match job {
            JobKind::MediaThumbnail => {
                enqueue_payload(tx, &MediaThumbnail { asset_id }, &options).await
            }
            JobKind::MediaWaveform => {
                enqueue_payload(tx, &MediaWaveform { asset_id }, &options).await
            }
            JobKind::MediaProxy => {
                enqueue_payload(
                    tx,
                    &MediaProxy {
                        asset_id,
                        height: PROXY_HEIGHT,
                    },
                    &options,
                )
                .await
            }
            _ => continue,
        };
        enqueued.map_err(JobError::retryable)?;
    }
    Ok(())
}

// ------------------------------------------------------------ thumbnail ---

/// A JPEG poster frame (≤360 px tall) for videos and images.
#[derive(Debug, Clone)]
pub struct ThumbnailHandler {
    pub media: Media,
}

impl JobHandler for ThumbnailHandler {
    type Payload = MediaThumbnail;

    async fn handle(&self, ctx: &JobContext, payload: MediaThumbnail) -> Result<(), JobError> {
        let Some(asset) = load(ctx, payload.asset_id).await? else {
            return Ok(());
        };
        if asset.kind == AssetKind::Audio {
            return Ok(());
        }
        let original = self.media.absolute(&asset.original_path)?;
        let temp = temp_output(&self.media, asset.id, "thumbnail.jpg").await?;
        let seek = match asset.kind {
            AssetKind::Video => commands::thumbnail_seek_seconds(asset.duration_ms),
            _ => None,
        };
        self.media
            .tools
            .ffmpeg(
                commands::thumbnail(&original, &temp, seek),
                THUMBNAIL_TIMEOUT,
                ctx.cancellation(),
                |_| {},
            )
            .await
            .map_err(ToolError::into_job_error)?;
        let dimensions = self.media.dimensions(ctx, &temp).await;
        self.media
            .store_derived(
                ctx,
                asset.id,
                &temp,
                DerivedFile {
                    name: "thumbnail.jpg",
                    kind: "thumbnail",
                    mime: "image/jpeg",
                    dimensions,
                },
            )
            .await
    }
}

// ---------------------------------------------------------------- proxy ---

/// A ≤720p H.264/AAC MP4 with short GOPs, for smooth preview and scrubbing.
#[derive(Debug, Clone)]
pub struct ProxyHandler {
    pub media: Media,
}

impl JobHandler for ProxyHandler {
    type Payload = MediaProxy;

    async fn handle(&self, ctx: &JobContext, payload: MediaProxy) -> Result<(), JobError> {
        let Some(asset) = load(ctx, payload.asset_id).await? else {
            return Ok(());
        };
        if asset.kind != AssetKind::Video {
            return Ok(());
        }
        let original = self.media.absolute(&asset.original_path)?;
        let name = format!("proxy-{}.mp4", payload.height);
        let temp = temp_output(&self.media, asset.id, &name).await?;
        let duration_ms = asset.duration_ms.unwrap_or(0);

        // ffmpeg reports progress on stdout; forward it to the job every
        // couple of seconds without blocking the read loop.
        let latest = Arc::new(AtomicU32::new(0));
        let reporter = {
            let latest = Arc::clone(&latest);
            let ctx = ctx.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(2));
                loop {
                    ticker.tick().await;
                    ctx.progress(f32::from_bits(latest.load(Ordering::Relaxed)))
                        .await;
                }
            })
        };
        let mut pending = String::new();
        let result = self
            .media
            .tools
            .ffmpeg(
                commands::proxy(&original, &temp, payload.height),
                long_timeout(asset.duration_ms, 5),
                ctx.cancellation(),
                |chunk| {
                    pending.push_str(&String::from_utf8_lossy(chunk));
                    while let Some(newline) = pending.find('\n') {
                        let line: String = pending.drain(..=newline).collect();
                        if let Some(fraction) = progress::fraction(&line, duration_ms) {
                            latest.store(fraction.to_bits(), Ordering::Relaxed);
                        }
                    }
                },
            )
            .await;
        reporter.abort();
        result.map_err(ToolError::into_job_error)?;

        let dimensions = self.media.dimensions(ctx, &temp).await;
        self.media
            .store_derived(
                ctx,
                asset.id,
                &temp,
                DerivedFile {
                    name: &name,
                    kind: "proxy",
                    mime: "video/mp4",
                    dimensions,
                },
            )
            .await
    }
}

// ------------------------------------------------------------- waveform ---

/// Peak data for drawing the audio waveform (audiowaveform JSON).
#[derive(Debug, Clone)]
pub struct WaveformHandler {
    pub media: Media,
}

impl JobHandler for WaveformHandler {
    type Payload = MediaWaveform;

    async fn handle(&self, ctx: &JobContext, payload: MediaWaveform) -> Result<(), JobError> {
        let Some(asset) = load(ctx, payload.asset_id).await? else {
            return Ok(());
        };
        if asset.kind == AssetKind::Image || asset.has_audio == Some(false) {
            return Ok(());
        }
        let original = self.media.absolute(&asset.original_path)?;
        let mut peaks = Peaks::default();
        self.media
            .tools
            .ffmpeg(
                commands::waveform(&original),
                long_timeout(asset.duration_ms, 2),
                ctx.cancellation(),
                |chunk| peaks.push_bytes(chunk),
            )
            .await
            .map_err(ToolError::into_job_error)?;

        let json = serde_json::to_vec(&peaks.finish()).map_err(JobError::permanent)?;
        let temp = temp_output(&self.media, asset.id, "waveform.json").await?;
        tokio::fs::write(&temp, &json)
            .await
            .map_err(JobError::retryable)?;
        self.media
            .store_derived(
                ctx,
                asset.id,
                &temp,
                DerivedFile {
                    name: "waveform.json",
                    kind: "waveform",
                    mime: "application/json",
                    dimensions: (None, None),
                },
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(has_audio: bool) -> MediaInfo {
        MediaInfo {
            duration_ms: Some(1000),
            width: None,
            height: None,
            fps: None,
            codec: None,
            has_audio,
            has_video: true,
        }
    }

    #[test]
    fn follow_up_jobs_by_kind() {
        use JobKind::{MediaProxy as Proxy, MediaThumbnail as Thumb, MediaWaveform as Wave};
        assert_eq!(
            follow_ups(AssetKind::Video, &info(true)),
            [Thumb, Wave, Proxy]
        );
        assert_eq!(follow_ups(AssetKind::Video, &info(false)), [Thumb, Proxy]);
        assert_eq!(follow_ups(AssetKind::Image, &info(false)), [Thumb]);
        assert_eq!(follow_ups(AssetKind::Audio, &info(true)), [Wave]);
    }

    #[test]
    fn long_timeouts_scale_with_duration() {
        assert_eq!(long_timeout(None, 5), MIN_LONG_TIMEOUT);
        assert_eq!(
            long_timeout(Some(60 * 60 * 1000), 5),
            Duration::from_secs(5 * 3600)
        );
    }
}
