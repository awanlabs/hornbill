//! Typed job payloads, shared by whoever enqueues a job and the worker that
//! handles it. Stored as JSON in `jobs.payload`.
//!
//! Keep these backwards compatible: a payload enqueued by an older server may
//! be claimed by a newer worker. Add fields with `#[serde(default)]`.

use serde::{Deserialize, Serialize};

use crate::{AssetId, ExportId, JobKind, TranscriptionId};

/// A payload that belongs to exactly one [`JobKind`].
pub trait JobPayload: Serialize + for<'de> Deserialize<'de> + Send + 'static {
    const KIND: JobKind;
}

/// Read container, codec, duration and dimensions of an uploaded asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaProbe {
    pub asset_id: AssetId,
}

impl JobPayload for MediaProbe {
    const KIND: JobKind = JobKind::MediaProbe;
}

/// Generate a poster-frame thumbnail for a video or image asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaThumbnail {
    pub asset_id: AssetId,
}

impl JobPayload for MediaThumbnail {
    const KIND: JobKind = JobKind::MediaThumbnail;
}

/// Compute waveform peaks for an asset with audio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaWaveform {
    pub asset_id: AssetId,
}

impl JobPayload for MediaWaveform {
    const KIND: JobKind = JobKind::MediaWaveform;
}

/// Generate an edit proxy (540p/720p) for an asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaProxy {
    pub asset_id: AssetId,
    /// Target height in pixels.
    pub height: u32,
}

impl JobPayload for MediaProxy {
    const KIND: JobKind = JobKind::MediaProxy;
}

/// Render a server export (`exports` row) to an MP4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderExport {
    pub export_id: ExportId,
}

impl JobPayload for RenderExport {
    const KIND: JobKind = JobKind::RenderExport;
}

/// Transcribe an uploaded audio mix (`transcriptions` row).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MlTranscribe {
    pub transcription_id: TranscriptionId,
}

impl JobPayload for MlTranscribe {
    const KIND: JobKind = JobKind::MlTranscribe;
}
