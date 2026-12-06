//! `render.export` jobs: render an export with the chosen engine, encode it,
//! publish the MP4, and keep the `exports` row in step with the job.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use hornbill_core::payloads::RenderExport;
use hornbill_core::{RenderEngine, VideoEncoder};
use hornbill_db::exports::{self, ExportRow};
use hornbill_queue::{JobContext, JobError, JobHandler};
use hornbill_storage::{LocalFs, Storage, export_path, export_staging_path};
use serde_json::Value;
use sqlx::PgPool;
use tracing::{info, warn};

use crate::encoder::{Codec, Encoder};
use crate::engine::{Engine, EngineError, Engines, RenderInput, resolve_codec};

/// How often progress is written to the database while rendering.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(2);

pub struct RenderExportHandler {
    pub engines: Engines,
    pub encoder: Arc<dyn Encoder>,
    pub storage: LocalFs,
    pub default_engine: RenderEngine,
    pub default_encoder: VideoEncoder,
    pub nvenc_available: bool,
}

impl std::fmt::Debug for RenderExportHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderExportHandler")
            .field("engines", &self.engines)
            .field("default_engine", &self.default_engine)
            .field("default_encoder", &self.default_encoder)
            .field("nvenc_available", &self.nvenc_available)
            .finish_non_exhaustive()
    }
}

fn database(err: sqlx::Error) -> JobError {
    JobError::retryable(format!("database error: {err}"))
}

impl JobHandler for RenderExportHandler {
    type Payload = RenderExport;

    async fn handle(&self, ctx: &JobContext, payload: RenderExport) -> Result<(), JobError> {
        let pool = ctx.pool();
        let Some((export, document)) = exports::get_for_render(pool, payload.export_id)
            .await
            .map_err(database)?
        else {
            info!(export = %payload.export_id, "export was deleted; nothing to do");
            return Ok(());
        };
        if !export.status.is_active() {
            info!(export = %export.id, status = ?export.status, "export is no longer active");
            return Ok(());
        }

        let chosen = self
            .engines
            .resolve(export.engine_requested, self.default_engine, &document)
            .and_then(|engine| {
                resolve_codec(
                    export.encoder_requested,
                    self.default_encoder,
                    self.nvenc_available,
                )
                .map(|codec| (engine, codec))
            });
        let (engine, codec) = match chosen {
            Ok(chosen) => chosen,
            Err(err) => return give_up(pool, &export, &err).await,
        };

        if !exports::start(pool, export.id, engine.kind(), codec.as_video_encoder())
            .await
            .map_err(database)?
        {
            return Ok(()); // cancelled between claim and start
        }
        info!(export = %export.id, engine = %engine.kind(), ?codec, "rendering");

        match self
            .render(ctx, &export, &document, engine.as_ref(), codec)
            .await
        {
            Ok(size) => {
                let path = export_path(export.id).map_err(JobError::permanent)?;
                let size = i64::try_from(size).unwrap_or(i64::MAX);
                if !exports::finish(pool, export.id, path.as_str(), size)
                    .await
                    .map_err(database)?
                {
                    // Cancelled while finishing: don't keep the file.
                    remove_quietly(&self.storage.absolute(&path)).await;
                }
                info!(export = %export.id, size, "export ready");
                Ok(())
            }
            // Cancelled by the user (the export is already `cancelled`, so the
            // requeue changes nothing) or the worker is stopping (the job is
            // retried, so the export goes back to `queued`). Never `Ok`: that
            // would mark the job done with the export stuck in `rendering`.
            Err(_) if ctx.cancellation().is_cancelled() => {
                exports::requeue(pool, export.id, "interrupted (worker stopped)")
                    .await
                    .map_err(database)?;
                Err(JobError::retryable("interrupted (worker stopped)"))
            }
            Err(EngineError::Cancelled) => {
                exports::requeue(pool, export.id, "interrupted")
                    .await
                    .map_err(database)?;
                Err(JobError::retryable("interrupted"))
            }
            Err(err) if err.is_retryable() && ctx.attempt < ctx.max_attempts => {
                warn!(export = %export.id, error = %err, "render failed; will retry");
                exports::requeue(pool, export.id, &err.to_string())
                    .await
                    .map_err(database)?;
                Err(JobError::retryable(err))
            }
            Err(err) => give_up(pool, &export, &err).await,
        }
    }
}

/// Mark the export failed and fail the job for good.
async fn give_up(pool: &PgPool, export: &ExportRow, err: &EngineError) -> Result<(), JobError> {
    warn!(export = %export.id, error = %err, "export failed");
    exports::fail(pool, export.id, &err.to_string())
        .await
        .map_err(database)?;
    Err(JobError::permanent(err))
}

async fn remove_quietly(path: &Path) {
    if let Err(err) = tokio::fs::remove_file(path).await
        && err.kind() != std::io::ErrorKind::NotFound
    {
        warn!(path = %path.display(), error = %err, "could not remove file");
    }
}

impl RenderExportHandler {
    /// Render and encode into the staging file, then publish it. Returns the
    /// size of the published MP4.
    async fn render(
        &self,
        ctx: &JobContext,
        export: &ExportRow,
        document: &Value,
        engine: &dyn Engine,
        codec: Codec,
    ) -> Result<u64, EngineError> {
        let staging =
            export_staging_path(export.id).map_err(|err| EngineError::Failed(err.to_string()))?;
        let staging_abs = self.storage.absolute(&staging);
        if let Some(parent) = staging_abs.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|err| {
                EngineError::Failed(format!("creating {}: {err}", parent.display()))
            })?;
        }

        let progress = Arc::new(AtomicU32::new(0_f32.to_bits()));
        let reporter = spawn_progress_reporter(ctx.clone(), export.id, progress.clone());
        let report = {
            let progress = progress.clone();
            move |fraction: f32| {
                progress.store(fraction.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed)
            }
        };

        let preset = export.preset.0;
        let result = async {
            let mut session = self.encoder.start(codec, &preset, &staging_abs)?;
            let output = engine
                .render(
                    RenderInput {
                        export_id: export.id,
                        project_id: export.project_id,
                        owner_id: export.owner_id,
                        document,
                        preset: &preset,
                        cancel: ctx.cancellation(),
                        progress: &report,
                    },
                    &mut *session,
                )
                .await?;
            let audio = output.audio.clone();
            let size = session.finish(output.audio).await?;
            if let Some(audio) = audio {
                remove_quietly(&audio).await;
            }
            Ok::<u64, EngineError>(size)
        }
        .await;
        reporter.abort();

        match result {
            Ok(size) => {
                let published =
                    export_path(export.id).map_err(|err| EngineError::Failed(err.to_string()))?;
                self.storage
                    .ingest(&staging_abs, &published)
                    .await
                    .map_err(|err| EngineError::Failed(format!("publishing the export: {err}")))?;
                Ok(size)
            }
            Err(err) => {
                remove_quietly(&staging_abs).await;
                Err(err)
            }
        }
    }
}

/// Write the latest progress every [`PROGRESS_INTERVAL`] until aborted.
fn spawn_progress_reporter(
    ctx: JobContext,
    export_id: hornbill_core::ExportId,
    progress: Arc<AtomicU32>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(PROGRESS_INTERVAL);
        ticker.tick().await;
        let mut last = -1.0_f32;
        loop {
            ticker.tick().await;
            let current = f32::from_bits(progress.load(Ordering::Relaxed));
            if (current - last).abs() < f32::EPSILON {
                continue;
            }
            last = current;
            if let Err(err) = exports::set_progress(ctx.pool(), export_id, current).await {
                warn!(export = %export_id, error = %err, "could not record progress");
            }
            ctx.progress(current).await;
        }
    })
}
