//! Media worker job handlers.
//!
//! Handlers are stubs in this scaffold: they prove the queue round trip. The
//! real implementations shell out to `ffprobe`/`ffmpeg` via `tokio::process`
//! (no ffmpeg binding crates, which bring licensing and build friction).

use hornbill_core::payloads::MediaProbe;
use hornbill_db::Pool as PgPool;
use hornbill_queue::{JobContext, JobError, JobHandler, Worker};
use hornbill_storage::LocalFs;
use tracing::info;

/// Reads container, codec, duration and dimensions of an uploaded asset.
#[derive(Debug, Clone)]
pub struct ProbeHandler {
    pub storage: LocalFs,
}

impl JobHandler for ProbeHandler {
    type Payload = MediaProbe;

    async fn handle(&self, ctx: &JobContext, payload: MediaProbe) -> Result<(), JobError> {
        info!(asset_id = %payload.asset_id, root = %self.storage.root().display(), "probing asset (stub)");
        ctx.progress(0.5).await;
        // TODO(roadmap: media worker): run ffprobe on the original, store the
        // metadata on the asset row, then enqueue proxy and thumbnail jobs.
        let found = hornbill_db::assets::mark_ready(ctx.pool(), payload.asset_id)
            .await
            .map_err(JobError::retryable)?;
        if !found {
            // Deleted before it was processed: nothing to do.
            info!(asset_id = %payload.asset_id, "asset no longer exists");
        }
        Ok(())
    }
}

/// A worker with every media handler registered.
pub fn worker(pool: PgPool, worker_id: impl Into<std::sync::Arc<str>>, storage: LocalFs) -> Worker {
    Worker::new(pool, worker_id).register(ProbeHandler { storage })
}
