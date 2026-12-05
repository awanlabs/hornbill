//! Media worker: turns an uploaded asset into something the editor can use.
//!
//! - `media.probe`: duration, size, frame rate, codecs; marks the asset ready
//!   and queues the follow-ups for its kind
//! - `media.thumbnail`: JPEG poster frame
//! - `media.proxy`: ≤720p H.264 for smooth preview and scrubbing
//! - `media.waveform`: peak data for drawing audio
//!
//! Tools run as child processes (`ffmpeg`, `ffprobe`), never linked (ADR-009).
//! The pure parts (parsing, command building, peaks) are separate modules
//! and unit-tested; `handlers` is the thin I/O shell around them.

pub mod commands;
pub mod ffmpeg;
pub mod handlers;
pub mod probe;
pub mod progress;
pub mod waveform;

use hornbill_db::Pool as PgPool;
use hornbill_queue::Worker;

pub use handlers::{Media, ProbeHandler, ProxyHandler, ThumbnailHandler, WaveformHandler};

/// A worker with every media handler registered.
pub fn worker(pool: PgPool, worker_id: impl Into<std::sync::Arc<str>>, media: Media) -> Worker {
    Worker::new(pool, worker_id)
        .register(ProbeHandler {
            media: media.clone(),
        })
        .register(ThumbnailHandler {
            media: media.clone(),
        })
        .register(WaveformHandler {
            media: media.clone(),
        })
        .register(ProxyHandler { media })
}
