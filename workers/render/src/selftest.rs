//! `hornbill-render selftest`: encode a test pattern with each available
//! codec and print the speed. A quick check that NVENC works in the
//! container, and a baseline for render-engine timings.

use std::time::Instant;

use hornbill_core::ExportPreset;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::encoder::{Codec, Encoder, FfmpegEncoder};
use crate::engine::{Engine, EngineError, RenderInput, TestPattern};

#[derive(Debug, Serialize)]
pub struct SelftestResult {
    pub codec: &'static str,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub seconds: f64,
    pub fps: f64,
    pub bytes: u64,
    pub error: Option<String>,
}

/// Encode `frames` test-pattern frames at `preset` with `codec`.
pub async fn run(ffmpeg: &str, codec: Codec, preset: ExportPreset, frames: u32) -> SelftestResult {
    let name = match codec {
        Codec::Nvenc => "h264_nvenc",
        Codec::X264 => "libx264",
    };
    let started = Instant::now();
    let outcome = encode(ffmpeg, codec, &preset, frames).await;
    let seconds = started.elapsed().as_secs_f64();
    let (bytes, error) = match outcome {
        Ok(bytes) => (bytes, None),
        Err(err) => (0, Some(err.to_string())),
    };
    SelftestResult {
        codec: name,
        width: preset.width,
        height: preset.height,
        frames,
        seconds,
        fps: if seconds > 0.0 {
            f64::from(frames) / seconds
        } else {
            0.0
        },
        bytes,
        error,
    }
}

async fn encode(
    ffmpeg: &str,
    codec: Codec,
    preset: &ExportPreset,
    frames: u32,
) -> Result<u64, EngineError> {
    let dir = std::env::temp_dir().join(format!("hornbill-selftest-{}", std::process::id()));
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|err| EngineError::Failed(err.to_string()))?;
    let output = dir.join(format!("{codec:?}.mp4"));
    let mut session = FfmpegEncoder::new(ffmpeg).start(codec, preset, &output)?;
    let cancel = CancellationToken::new();
    let engine = TestPattern { frames };
    let rendered = engine
        .render(
            RenderInput {
                export_id: hornbill_core::ExportId::generate(),
                project_id: hornbill_core::ProjectId::generate(),
                owner_id: hornbill_core::UserId::generate(),
                document: &serde_json::Value::Null,
                preset,
                cancel: &cancel,
                progress: &|_| {},
            },
            &mut *session,
        )
        .await?;
    let size = session.finish(rendered.audio).await?;
    if let Err(err) = tokio::fs::remove_dir_all(&dir).await {
        tracing::warn!(error = %err, "could not clean up the selftest directory");
    }
    Ok(size)
}
