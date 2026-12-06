//! A small job queue on Postgres.
//!
//! - **Enqueue** inside the caller's transaction ([`enqueue`]), so "insert an
//!   asset" and "probe it" commit or roll back together.
//! - **Claim** with `FOR UPDATE SKIP LOCKED` ([`claim`]): concurrent workers
//!   never get the same job and never block each other.
//! - **Lease**: a claimed job is owned until `locked_until`. Workers extend it
//!   with [`heartbeat`]; [`requeue_expired`] returns jobs whose worker died.
//! - **Retry** with exponential backoff ([`fail`]); permanent errors (bad
//!   input) fail immediately.
//! - **Wake-up** through `NOTIFY hornbill_jobs` (a trigger in the schema),
//!   with polling as a fallback.
//!
//! The SQL is plain enough that the Python ml-worker claims jobs with the same
//! statements (see `docs/architecture/03_job_queue.md`).
//!
//! [`Worker`] is the runtime that ties this together for a set of
//! [`JobHandler`]s.

mod ops;
mod worker;

pub use ops::{
    ClaimedJob, ConcurrencySlot, EnqueueOptions, QueueError, SlotUsage, WorkerInfo, backoff,
    cancel, claim, complete, enqueue, enqueue_payload, fail, forget_worker, heartbeat,
    live_workers, queue_depth, report_worker, requeue_expired, set_progress, slot_usage,
};
pub use worker::{JobContext, JobError, JobHandler, Worker, WorkerOptions};

/// The `LISTEN`/`NOTIFY` channel the schema trigger publishes on.
pub const NOTIFY_CHANNEL: &str = "hornbill_jobs";
