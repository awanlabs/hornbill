//! Hornbill ml worker: claims `ml.transcribe` jobs, holds the GPU slot it
//! shares with the render worker, and calls the machine-learning service
//! (`machine-learning/`, ADR-014). Inference lives in Python; the queue,
//! slots and storage stay here.

pub mod client;
pub mod config;
pub mod handler;
