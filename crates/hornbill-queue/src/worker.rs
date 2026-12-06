use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use hornbill_core::payloads::JobPayload;
use hornbill_core::{JobId, JobKind};
use serde_json::Value;
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, debug, error, info, info_span, warn};

use crate::ops::{self, ClaimedJob, ConcurrencySlot};
use crate::{NOTIFY_CHANNEL, QueueError};

/// Why a job handler failed. The distinction drives retries: infrastructure
/// hiccups are retried, bad input is not (it would fail the same way again).
#[derive(Debug, Error)]
pub enum JobError {
    /// Transient: retried with backoff while attempts remain.
    #[error("{0}")]
    Retryable(String),
    /// The input can never succeed (corrupt file, unsupported codec, bad
    /// payload). Fails immediately.
    #[error("{0}")]
    Permanent(String),
}

impl JobError {
    pub fn retryable(err: impl std::fmt::Display) -> Self {
        Self::Retryable(err.to_string())
    }

    pub fn permanent(err: impl std::fmt::Display) -> Self {
        Self::Permanent(err.to_string())
    }

    const fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable(_))
    }
}

/// What a handler sees while it runs.
#[derive(Debug, Clone)]
pub struct JobContext {
    pub job_id: JobId,
    /// 1 on the first try.
    pub attempt: i32,
    pub max_attempts: i32,
    pool: PgPool,
    worker_id: Arc<str>,
    cancel: CancellationToken,
}

impl JobContext {
    /// Report progress in `0.0..=1.0`. Errors are logged, not returned:
    /// progress is best-effort and must not fail the job.
    pub async fn progress(&self, progress: f32) {
        if let Err(err) =
            ops::set_progress(&self.pool, self.job_id, &self.worker_id, progress).await
        {
            warn!(job_id = %self.job_id, error = %err, "could not record progress");
        }
    }

    /// Cancelled when the worker is shutting down or the lease was lost.
    /// Long-running handlers should stop at the next safe point.
    #[must_use]
    pub fn cancellation(&self) -> &CancellationToken {
        &self.cancel
    }

    /// Database pool, for handlers that record results.
    #[must_use]
    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }
}

/// Processes one kind of job. The kind comes from the payload type.
pub trait JobHandler: Send + Sync + 'static {
    type Payload: JobPayload;

    fn handle(
        &self,
        ctx: &JobContext,
        payload: Self::Payload,
    ) -> impl Future<Output = Result<(), JobError>> + Send;
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Object-safe adapter so one worker can hold handlers of different types.
trait ErasedHandler: Send + Sync {
    fn handle<'a>(
        &'a self,
        ctx: &'a JobContext,
        payload: Value,
    ) -> BoxFuture<'a, Result<(), JobError>>;
}

impl<H: JobHandler> ErasedHandler for H {
    fn handle<'a>(
        &'a self,
        ctx: &'a JobContext,
        payload: Value,
    ) -> BoxFuture<'a, Result<(), JobError>> {
        Box::pin(async move {
            let payload = serde_json::from_value::<H::Payload>(payload)
                .map_err(|err| JobError::permanent(format!("invalid payload: {err}")))?;
            JobHandler::handle(self, ctx, payload).await
        })
    }
}

/// Timing knobs. Defaults suit production; tests shorten them.
#[derive(Debug, Clone)]
pub struct WorkerOptions {
    /// How long a claim is valid without a heartbeat.
    pub lease: Duration,
    /// How often to extend the lease while a job runs.
    pub heartbeat_interval: Duration,
    /// Fallback poll when no NOTIFY arrives.
    pub poll_interval: Duration,
    /// How often to return expired leases to the queue.
    pub reap_interval: Duration,
}

impl Default for WorkerOptions {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(60),
            heartbeat_interval: Duration::from_secs(20),
            poll_interval: Duration::from_secs(5),
            reap_interval: Duration::from_secs(30),
        }
    }
}

/// Runs handlers for the job kinds registered on it, one job at a time.
pub struct Worker {
    pool: PgPool,
    worker_id: Arc<str>,
    options: WorkerOptions,
    handlers: HashMap<JobKind, Box<dyn ErasedHandler>>,
    slots: Vec<ConcurrencySlot>,
    /// Reported to the `workers` table while running (role, capabilities).
    report: Option<(String, Value)>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker")
            .field("worker_id", &self.worker_id)
            .field("kinds", &self.kinds())
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl Worker {
    #[must_use]
    pub fn new(pool: PgPool, worker_id: impl Into<Arc<str>>) -> Self {
        Self {
            pool,
            worker_id: worker_id.into(),
            options: WorkerOptions::default(),
            handlers: HashMap::new(),
            slots: Vec::new(),
            report: None,
        }
    }

    /// Let this worker claim jobs with concurrency key `slot.key`, running
    /// them in `slot.slot` (shared with other workers using the same slot).
    #[must_use]
    pub fn with_slot(mut self, slot: ConcurrencySlot) -> Self {
        self.slots.retain(|existing| existing.key != slot.key);
        self.slots.push(slot);
        self
    }

    /// Report this worker's role and capabilities to the `workers` table
    /// while it runs (refreshed on every heartbeat interval).
    #[must_use]
    pub fn with_capabilities(mut self, role: impl Into<String>, capabilities: Value) -> Self {
        self.report = Some((role.into(), capabilities));
        self
    }

    #[must_use]
    pub fn with_options(mut self, options: WorkerOptions) -> Self {
        self.options = options;
        self
    }

    /// Register a handler. A later handler for the same kind replaces the
    /// earlier one.
    #[must_use]
    pub fn register<H: JobHandler>(mut self, handler: H) -> Self {
        self.handlers.insert(H::Payload::KIND, Box::new(handler));
        self
    }

    #[must_use]
    pub fn kinds(&self) -> Vec<JobKind> {
        let mut kinds: Vec<_> = self.handlers.keys().copied().collect();
        kinds.sort_by_key(|kind| kind.as_str());
        kinds
    }

    /// Process jobs until `shutdown` is cancelled. A job in progress is
    /// allowed to finish (or observe cancellation) before this returns.
    pub async fn run(self, shutdown: CancellationToken) -> Result<(), QueueError> {
        let kinds = self.kinds();
        info!(worker_id = %self.worker_id, kinds = ?kinds, "worker started");
        if kinds.is_empty() {
            warn!("no job handlers registered; idling until shutdown");
            shutdown.cancelled().await;
            return Ok(());
        }

        let reporter = self.spawn_reporter(shutdown.clone());

        let mut listener = PgListener::connect_with(&self.pool).await?;
        listener.listen(NOTIFY_CHANNEL).await?;
        let mut last_reap = tokio::time::Instant::now() - self.options.reap_interval;

        while !shutdown.is_cancelled() {
            if last_reap.elapsed() >= self.options.reap_interval {
                match ops::requeue_expired(&self.pool).await {
                    Ok(0) => {}
                    Ok(n) => warn!(count = n, "re-queued jobs with expired leases"),
                    Err(err) => error!(error = %err, "reaper failed"),
                }
                last_reap = tokio::time::Instant::now();
            }

            match ops::claim(
                &self.pool,
                &self.worker_id,
                self.options.lease,
                &kinds,
                &self.slots,
            )
            .await
            {
                Ok(Some(job)) => self.process(job, &shutdown).await,
                Ok(None) => {
                    // Idle: wait for a NOTIFY, the poll interval, or shutdown.
                    tokio::select! {
                        () = shutdown.cancelled() => {}
                        notification = tokio::time::timeout(self.options.poll_interval, listener.recv()) => {
                            if let Ok(Err(err)) = notification {
                                warn!(error = %err, "notification listener error; falling back to polling");
                                tokio::time::sleep(self.options.poll_interval).await;
                            }
                        }
                    }
                }
                Err(err) => {
                    error!(error = %err, "claim failed; retrying");
                    tokio::select! {
                        () = shutdown.cancelled() => {}
                        () = tokio::time::sleep(self.options.poll_interval) => {}
                    }
                }
            }
        }
        if let Some(reporter) = reporter {
            reporter.abort();
            if let Err(err) = ops::forget_worker(&self.pool, &self.worker_id).await {
                warn!(error = %err, "could not deregister worker");
            }
        }
        info!(worker_id = %self.worker_id, "worker stopped");
        Ok(())
    }

    /// Keep this worker's `workers` row fresh until shutdown.
    fn spawn_reporter(&self, shutdown: CancellationToken) -> Option<tokio::task::JoinHandle<()>> {
        let (role, capabilities) = self.report.clone()?;
        let pool = self.pool.clone();
        let worker_id = self.worker_id.clone();
        let interval = self.options.heartbeat_interval;
        Some(tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            loop {
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    _ = ticker.tick() => {}
                }
                if let Err(err) = ops::report_worker(&pool, &worker_id, &role, &capabilities).await
                {
                    warn!(error = %err, "could not report worker capabilities");
                }
            }
        }))
    }

    async fn process(&self, job: ClaimedJob, shutdown: &CancellationToken) {
        let span = info_span!("job", job_id = %job.id, kind = %job.kind, attempt = job.attempt);
        async {
            let Some(handler) = self.handlers.get(&job.kind) else {
                // Claim only asks for registered kinds, so this is a bug.
                error!("claimed a job with no handler");
                return;
            };
            let ctx = JobContext {
                job_id: job.id,
                attempt: job.attempt,
                max_attempts: job.max_attempts,
                pool: self.pool.clone(),
                worker_id: self.worker_id.clone(),
                cancel: shutdown.child_token(),
            };

            let heartbeat = self.spawn_heartbeat(job.id, ctx.cancel.clone());
            debug!("running");
            let result = handler.handle(&ctx, job.payload).await;
            heartbeat.abort();

            let recorded = match &result {
                Ok(()) => ops::complete(&self.pool, job.id, &self.worker_id)
                    .await
                    .map(|owned| owned.then_some(())),
                Err(err) => ops::fail(
                    &self.pool,
                    job.id,
                    &self.worker_id,
                    &err.to_string(),
                    err.is_retryable(),
                )
                .await
                .map(|status| status.map(|_| ())),
            };
            match (&result, recorded) {
                (Ok(()), Ok(Some(()))) => info!("succeeded"),
                (Err(err), Ok(Some(()))) => {
                    warn!(error = %err, retryable = err.is_retryable(), "failed")
                }
                (_, Ok(None)) => warn!("lease was lost before the result could be recorded"),
                (_, Err(err)) => error!(error = %err, "could not record job result"),
            }
        }
        .instrument(span)
        .await;
    }

    /// Extend the lease periodically; cancel the job if the lease is lost.
    fn spawn_heartbeat(
        &self,
        job_id: JobId,
        job_cancel: CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        let pool = self.pool.clone();
        let worker_id = self.worker_id.clone();
        let interval = self.options.heartbeat_interval;
        let lease = self.options.lease;
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.tick().await; // first tick is immediate
            loop {
                ticker.tick().await;
                match ops::heartbeat(&pool, job_id, &worker_id, lease).await {
                    Ok(true) => {}
                    Ok(false) => {
                        warn!(%job_id, "lease lost; cancelling job");
                        job_cancel.cancel();
                        return;
                    }
                    Err(err) => warn!(%job_id, error = %err, "heartbeat failed"),
                }
            }
        })
    }
}
