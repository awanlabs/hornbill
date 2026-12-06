//! Hornbill domain types shared by the API server and the workers.
//!
//! This crate is pure: no I/O, no async runtime. Optional features add derives
//! for the API schema (`openapi`) and database binding (`sqlx`).

mod asset;
mod capabilities;
mod error;
mod export;
mod ids;
mod job;
pub mod payloads;

pub use asset::{AssetKind, AssetStatus};
pub use capabilities::{GpuInfo, RenderCapabilities};
pub use error::CoreError;
pub use export::{ExportPreset, ExportStatus, RenderEngine, VideoEncoder};
pub use ids::{AssetId, ExportId, JobId, ProjectId, UploadId, UserId};
pub use job::{GPU_CONCURRENCY_KEY, JobKind, JobStatus, WorkerRole};
