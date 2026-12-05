//! Hornbill domain types shared by the API server and the workers.
//!
//! This crate is pure: no I/O, no async runtime. Optional features add derives
//! for the API schema (`openapi`) and database binding (`sqlx`).

mod error;
mod ids;
mod job;
pub mod payloads;

pub use error::CoreError;
pub use ids::{AssetId, JobId, ProjectId, UserId};
pub use job::{JobKind, JobStatus, WorkerRole};
