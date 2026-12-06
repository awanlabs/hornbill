//! `ml.transcribe` jobs: send the uploaded audio to the machine-learning
//! service, follow its stream, and store the segments.

use std::sync::Arc;
use std::time::Duration;

use hornbill_core::payloads::MlTranscribe;
use hornbill_core::{AsrBackend, TranscriptSegment};
use hornbill_db::transcriptions::{self, TranscriptionRow};
use hornbill_queue::{JobContext, JobError, JobHandler};
use hornbill_storage::{LocalFs, RelPath};
use sqlx::PgPool;
use tracing::{info, warn};

use crate::client::{MlEvent, SpeechService, TranscribeOptions};

/// How often progress is written while transcribing.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(2);

pub struct TranscribeHandler {
    pub service: Arc<dyn SpeechService>,
    pub storage: LocalFs,
}

impl std::fmt::Debug for TranscribeHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscribeHandler").finish_non_exhaustive()
    }
}

fn database(err: sqlx::Error) -> JobError {
    JobError::retryable(format!("database error: {err}"))
}

/// The outcome of following one stream.
enum Outcome {
    Done {
        language: Option<String>,
        segments: Vec<TranscriptSegment>,
    },
    Failed {
        message: String,
        retryable: bool,
    },
}

/// What happened during the stream, collected by the event callback.
#[derive(Default)]
struct StreamState {
    backend: Option<AsrBackend>,
    progress: Option<f32>,
    outcome: Option<Outcome>,
}

impl JobHandler for TranscribeHandler {
    type Payload = MlTranscribe;

    async fn handle(&self, ctx: &JobContext, payload: MlTranscribe) -> Result<(), JobError> {
        let pool = ctx.pool();
        let Some(row) = transcriptions::get_for_worker(pool, payload.transcription_id)
            .await
            .map_err(database)?
        else {
            info!(transcription = %payload.transcription_id, "transcription was deleted");
            return Ok(());
        };
        if !row.status.is_active() {
            return Ok(());
        }
        if !transcriptions::start(pool, row.id)
            .await
            .map_err(database)?
        {
            return Ok(());
        }
        let audio = match RelPath::new(row.audio_path.as_str()) {
            Ok(path) => self.storage.absolute(&path),
            Err(err) => {
                return self
                    .give_up(pool, &row, &format!("bad audio path: {err}"))
                    .await;
            }
        };
        let options = TranscribeOptions {
            backend: row.backend_requested,
            model: row.model.as_str().to_owned(),
            language: row.language_requested.clone(),
            word_timestamps: row.word_timestamps,
        };
        info!(transcription = %row.id, model = %options.model, "transcribing");

        let state = std::sync::Mutex::new(StreamState::default());
        let mut on_event = |event: MlEvent| {
            let mut state = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match event {
                MlEvent::Started { backend, .. } => state.backend = Some(backend),
                MlEvent::Progress { seconds, duration } if duration > 0.0 => {
                    #[allow(clippy::cast_possible_truncation)]
                    let fraction = (seconds / duration).clamp(0.0, 1.0) as f32;
                    state.progress = Some(fraction);
                }
                MlEvent::Progress { .. } | MlEvent::Heartbeat => {}
                MlEvent::Result {
                    language, segments, ..
                } => {
                    state.outcome = Some(Outcome::Done { language, segments });
                }
                MlEvent::Error { message, retryable } => {
                    state.outcome = Some(Outcome::Failed { message, retryable });
                }
            }
        };

        let stream = self.service.transcribe(&audio, &options, &mut on_event);
        tokio::pin!(stream);
        let mut ticker = tokio::time::interval(PROGRESS_INTERVAL);
        let mut written_backend = false;
        let mut last_progress = -1.0_f32;
        let result = loop {
            tokio::select! {
                // Dropping the stream closes the connection: the service stops.
                // Cancelled by the user: the row is already `cancelled` and the
                // requeue below changes nothing. Worker stopping: the job is
                // retried, so put the row back in the queue.
                () = ctx.cancellation().cancelled() => {
                    transcriptions::requeue(pool, row.id, "interrupted (worker stopped)")
                        .await
                        .map_err(database)?;
                    return Err(JobError::retryable("interrupted (worker stopped)"));
                }
                result = &mut stream => break result,
                _ = ticker.tick() => {
                    let (backend, progress) = {
                        let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        (state.backend, state.progress)
                    };
                    if let (false, Some(backend)) = (written_backend, backend) {
                        transcriptions::set_backend(pool, row.id, backend).await.map_err(database)?;
                        written_backend = true;
                    }
                    if let Some(progress) = progress.filter(|p| (p - last_progress).abs() > f32::EPSILON) {
                        if let Err(err) = transcriptions::set_progress(pool, row.id, progress).await {
                            warn!(transcription = %row.id, error = %err, "could not record progress");
                        }
                        ctx.progress(progress).await;
                        last_progress = progress;
                    }
                }
            }
        };

        let state = std::mem::take(
            &mut *state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if let Some(backend) = state.backend.filter(|_| !written_backend) {
            transcriptions::set_backend(pool, row.id, backend)
                .await
                .map_err(database)?;
        }
        match (result, state.outcome) {
            (Ok(()), Some(Outcome::Done { language, segments })) => {
                if transcriptions::finish(pool, row.id, language.as_deref(), &segments)
                    .await
                    .map_err(database)?
                {
                    info!(transcription = %row.id, segments = segments.len(), "transcription ready");
                }
                self.remove_audio(&row).await;
                Ok(())
            }
            (Ok(()), Some(Outcome::Failed { message, retryable })) => {
                self.failed(ctx, &row, &message, retryable).await
            }
            (Ok(()), None) => {
                self.failed(ctx, &row, "the service sent no result", true)
                    .await
            }
            (Err(err), _) => {
                let retryable = err.is_retryable();
                self.failed(ctx, &row, &err.to_string(), retryable).await
            }
        }
    }
}

impl TranscribeHandler {
    async fn failed(
        &self,
        ctx: &JobContext,
        row: &TranscriptionRow,
        message: &str,
        retryable: bool,
    ) -> Result<(), JobError> {
        if retryable && ctx.attempt < ctx.max_attempts {
            warn!(transcription = %row.id, error = %message, "transcription failed; will retry");
            transcriptions::requeue(ctx.pool(), row.id, message)
                .await
                .map_err(database)?;
            return Err(JobError::retryable(message));
        }
        self.give_up(ctx.pool(), row, message).await
    }

    async fn give_up(
        &self,
        pool: &PgPool,
        row: &TranscriptionRow,
        message: &str,
    ) -> Result<(), JobError> {
        warn!(transcription = %row.id, error = %message, "transcription failed");
        transcriptions::fail(pool, row.id, message)
            .await
            .map_err(database)?;
        self.remove_audio(row).await;
        Err(JobError::permanent(message))
    }

    async fn remove_audio(&self, row: &TranscriptionRow) {
        let Ok(path) = RelPath::new(row.audio_path.as_str()) else {
            return;
        };
        let absolute = self.storage.absolute(&path);
        if let Err(err) = tokio::fs::remove_file(&absolute).await
            && err.kind() != std::io::ErrorKind::NotFound
        {
            warn!(transcription = %row.id, error = %err, "could not remove transcription audio");
        }
    }
}
