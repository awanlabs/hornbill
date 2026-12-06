//! Hornbill render worker: server-side export.
//!
//! `render.export` jobs carry an export id. The worker picks an engine
//! (`chrome`, `native`, `auto`; see [`engine`]) and an encoder (NVENC or
//! x264; see [`encoder`]), renders into `exports/.staging/`, and publishes
//! `exports/{id}.mp4`. GPU jobs run one at a time per machine through the
//! queue's concurrency slots, shared with the ML worker.

pub mod capabilities;
pub mod chrome;
pub mod config;
pub mod encoder;
pub mod engine;
pub mod handler;
pub mod selftest;
