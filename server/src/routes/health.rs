use axum::Json;
use axum::extract::State;
use std::time::Duration;

use axum::http::StatusCode;
use hornbill_core::{MlCapabilities, RenderCapabilities, RenderEngine, VideoEncoder, WorkerRole};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(health))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    /// Everything needed to serve requests is up.
    Ok,
    /// A dependency is down; clients should fall back to in-browser work.
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ComponentStatus {
    Up,
    Down,
}

/// Render workers count as live if they reported within this window.
const WORKER_TTL: Duration = Duration::from_secs(90);

/// GPU availability for server-side export and captions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum GpuStatus {
    /// No render worker is running (server export unavailable).
    Unknown,
    /// A GPU with a working NVENC encoder has a free slot.
    Available,
    /// Every GPU slot is in use; new GPU jobs wait in the queue.
    Busy,
    /// Render workers run, but none has a usable GPU (CPU encoding only).
    Unavailable,
}

/// A GPU a render worker uses, and how busy its slot is.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GpuHealth {
    pub name: String,
    pub memory_mb: Option<u32>,
    pub nvenc: bool,
    /// Concurrency slot (one per GPU node).
    pub slot: Option<String>,
    /// GPU jobs running in the slot now.
    pub running: i64,
    /// GPU jobs the slot allows at once.
    pub limit: i32,
}

/// What server export can do right now.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenderHealth {
    /// Live render workers.
    pub workers: usize,
    /// Engines at least one worker can run.
    pub engines: Vec<RenderEngine>,
    /// Encoders at least one worker can use.
    pub encoders: Vec<VideoEncoder>,
    pub gpus: Vec<GpuHealth>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct QueueHealth {
    /// Jobs waiting to run; `null` when the database is down.
    pub depth: Option<i64>,
}

/// A speech-to-text backend, as the ml workers report it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AsrBackendHealth {
    pub name: String,
    pub available: bool,
    /// `cuda` or `cpu`.
    pub device: Option<String>,
    pub word_timestamps: bool,
    pub experimental: bool,
}

/// What server transcription can do right now.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionHealth {
    /// Live ml workers (each with its machine-learning service).
    pub workers: usize,
    /// At least one backend is ready to take jobs.
    pub available: bool,
    pub default_backend: Option<String>,
    pub backends: Vec<AsrBackendHealth>,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HealthResponse {
    pub status: HealthStatus,
    /// Server version (crate version).
    pub version: String,
    pub database: ComponentStatus,
    pub queue: QueueHealth,
    pub gpu: GpuStatus,
    /// `null` when the database is down.
    pub render: Option<RenderHealth>,
    /// `null` when the database is down.
    pub transcription: Option<TranscriptionHealth>,
}

/// Summarise live ml workers. Pure, so it's unit tested.
fn summarise_ml(capabilities: &[MlCapabilities]) -> TranscriptionHealth {
    let mut backends: Vec<AsrBackendHealth> = Vec::new();
    let mut models: Vec<String> = Vec::new();
    for caps in capabilities {
        for backend in &caps.backends {
            match backends.iter_mut().find(|known| known.name == backend.name) {
                Some(known) => {
                    known.available |= backend.available;
                    // Prefer reporting a GPU when any worker has one.
                    if backend.available && backend.device.as_deref() == Some("cuda") {
                        known.device = Some("cuda".into());
                    }
                }
                None => backends.push(AsrBackendHealth {
                    name: backend.name.clone(),
                    available: backend.available,
                    device: backend.device.clone(),
                    word_timestamps: backend.word_timestamps,
                    experimental: backend.experimental,
                }),
            }
        }
        for model in &caps.models {
            if !models.contains(model) {
                models.push(model.clone());
            }
        }
    }
    TranscriptionHealth {
        workers: capabilities.len(),
        available: backends.iter().any(|backend| backend.available),
        default_backend: capabilities
            .first()
            .map(|caps| caps.default_backend.clone()),
        backends,
        models,
    }
}

async fn transcription_health(state: &AppState) -> Option<TranscriptionHealth> {
    let workers =
        hornbill_queue::live_workers(&state.db, Some(WorkerRole::Ml.as_str()), WORKER_TTL)
            .await
            .ok()?;
    let capabilities: Vec<MlCapabilities> = workers
        .into_iter()
        .filter_map(|worker| serde_json::from_value(worker.capabilities).ok())
        .collect();
    Some(summarise_ml(&capabilities))
}

/// Summarise live render workers. Pure, so it's unit tested.
fn summarise(
    capabilities: &[RenderCapabilities],
    usage: &[hornbill_queue::SlotUsage],
) -> (GpuStatus, RenderHealth) {
    let mut engines: Vec<RenderEngine> = Vec::new();
    let mut encoders: Vec<VideoEncoder> = Vec::new();
    let mut gpus: Vec<GpuHealth> = Vec::new();
    for caps in capabilities {
        for engine in &caps.engines {
            if !engines.contains(engine) {
                engines.push(*engine);
            }
        }
        for encoder in &caps.encoders {
            if !encoders.contains(encoder) {
                encoders.push(*encoder);
            }
        }
        if let Some(gpu) = &caps.gpu {
            // Several workers on one node share a slot: list the GPU once.
            if caps.slot.is_some() && gpus.iter().any(|known| known.slot == caps.slot) {
                continue;
            }
            let slot_usage = usage.iter().find(|u| Some(&u.slot) == caps.slot.as_ref());
            gpus.push(GpuHealth {
                name: gpu.name.clone(),
                memory_mb: gpu.memory_mb,
                nvenc: gpu.nvenc,
                slot: caps.slot.clone(),
                running: slot_usage.map_or(0, |u| u.running),
                limit: slot_usage.map_or(1, |u| u.limit),
            });
        }
    }
    let usable: Vec<&GpuHealth> = gpus.iter().filter(|gpu| gpu.nvenc).collect();
    let status = if capabilities.is_empty() {
        GpuStatus::Unknown
    } else if usable.is_empty() {
        GpuStatus::Unavailable
    } else if usable.iter().any(|gpu| gpu.running < i64::from(gpu.limit)) {
        GpuStatus::Available
    } else {
        GpuStatus::Busy
    };
    let render = RenderHealth {
        workers: capabilities.len(),
        engines,
        encoders,
        gpus,
    };
    (status, render)
}

async fn render_health(state: &AppState) -> Option<(GpuStatus, RenderHealth)> {
    let workers =
        hornbill_queue::live_workers(&state.db, Some(WorkerRole::Render.as_str()), WORKER_TTL)
            .await
            .ok()?;
    let capabilities: Vec<RenderCapabilities> = workers
        .into_iter()
        .filter_map(|worker| serde_json::from_value(worker.capabilities).ok())
        .collect();
    let slots: Vec<String> = capabilities
        .iter()
        .filter_map(|caps| caps.slot.clone())
        .collect();
    let usage = hornbill_queue::slot_usage(&state.db, &slots).await.ok()?;
    Some(summarise(&capabilities, &usage))
}

/// Server health and capacity.
///
/// Clients call this before choosing the server or the in-browser path for
/// export and captions. Returns 503 when the server cannot do work.
#[utoipa::path(
    get,
    path = "/health",
    tag = "server",
    operation_id = "getHealth",
    security(()),
    responses(
        (status = 200, description = "Server is healthy", body = HealthResponse),
        (status = 503, description = "Server is degraded", body = HealthResponse),
    )
)]
async fn health(State(state): State<AppState>) -> (StatusCode, Json<HealthResponse>) {
    let database_up = hornbill_db::ping(&state.db).await.is_ok();
    let depth = if database_up {
        hornbill_queue::queue_depth(&state.db).await.ok()
    } else {
        None
    };
    let render = if database_up {
        render_health(&state).await
    } else {
        None
    };
    let transcription = if database_up {
        transcription_health(&state).await
    } else {
        None
    };
    let (status, code) = if database_up {
        (HealthStatus::Ok, StatusCode::OK)
    } else {
        (HealthStatus::Degraded, StatusCode::SERVICE_UNAVAILABLE)
    };
    let body = HealthResponse {
        status,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        database: if database_up {
            ComponentStatus::Up
        } else {
            ComponentStatus::Down
        },
        queue: QueueHealth { depth },
        gpu: render.as_ref().map_or(GpuStatus::Unknown, |(gpu, _)| *gpu),
        render: render.map(|(_, render)| render),
        transcription,
    };
    (code, Json(body))
}

#[cfg(test)]
mod tests {
    use hornbill_core::GpuInfo;
    use hornbill_queue::SlotUsage;

    use super::*;

    fn gpu_worker(slot: &str, nvenc: bool) -> RenderCapabilities {
        RenderCapabilities {
            engines: vec![RenderEngine::Chrome],
            encoders: if nvenc {
                vec![VideoEncoder::Nvenc, VideoEncoder::Cpu]
            } else {
                vec![VideoEncoder::Cpu]
            },
            gpu: Some(GpuInfo {
                name: "GTX 1060".into(),
                memory_mb: Some(3072),
                nvenc,
            }),
            slot: Some(slot.into()),
        }
    }

    fn usage(slot: &str, running: i64) -> SlotUsage {
        SlotUsage {
            slot: slot.into(),
            running,
            limit: 1,
        }
    }

    #[test]
    fn gpu_status_reflects_workers_and_slots() {
        assert_eq!(summarise(&[], &[]).0, GpuStatus::Unknown);

        let cpu_only = RenderCapabilities {
            engines: vec![RenderEngine::Chrome],
            encoders: vec![VideoEncoder::Cpu],
            gpu: None,
            slot: None,
        };
        assert_eq!(
            summarise(std::slice::from_ref(&cpu_only), &[]).0,
            GpuStatus::Unavailable
        );
        assert_eq!(
            summarise(&[gpu_worker("gpu:a", false)], &[usage("gpu:a", 0)]).0,
            GpuStatus::Unavailable
        );

        let (status, render) =
            summarise(&[gpu_worker("gpu:a", true), cpu_only], &[usage("gpu:a", 0)]);
        assert_eq!(status, GpuStatus::Available);
        assert_eq!(render.workers, 2);
        assert_eq!(
            render.encoders,
            vec![VideoEncoder::Nvenc, VideoEncoder::Cpu]
        );

        assert_eq!(
            summarise(&[gpu_worker("gpu:a", true)], &[usage("gpu:a", 1)]).0,
            GpuStatus::Busy
        );
    }

    #[test]
    fn transcription_health_merges_ml_workers() {
        use hornbill_core::AsrBackendInfo;
        assert!(!summarise_ml(&[]).available);
        let backend = |name: &str, available: bool, device: &str| AsrBackendInfo {
            name: name.into(),
            available,
            device: Some(device.into()),
            word_timestamps: name == "faster-whisper",
            experimental: name == "onnx",
        };
        let cpu = MlCapabilities {
            service_version: "0.1.0".into(),
            default_backend: "faster-whisper".into(),
            backends: vec![
                backend("faster-whisper", true, "cpu"),
                backend("onnx", false, "cpu"),
            ],
            models: vec!["whisper-small".into()],
            slot: Some("cpu:a".into()),
        };
        let gpu = MlCapabilities {
            backends: vec![
                backend("faster-whisper", true, "cuda"),
                backend("onnx", true, "cuda"),
            ],
            models: vec!["whisper-small".into(), "whisper-large-v3-turbo".into()],
            ..cpu.clone()
        };
        let health = summarise_ml(&[cpu, gpu]);
        assert!(health.available);
        assert_eq!(health.workers, 2);
        assert_eq!(health.backends.len(), 2);
        assert_eq!(health.backends[0].device.as_deref(), Some("cuda"));
        assert!(
            health.backends[1].available,
            "onnx available on the GPU worker"
        );
        assert_eq!(
            health.models,
            vec!["whisper-small", "whisper-large-v3-turbo"]
        );
        assert_eq!(health.default_backend.as_deref(), Some("faster-whisper"));
    }

    #[test]
    fn workers_sharing_a_gpu_list_it_once() {
        let (_, render) = summarise(
            &[gpu_worker("gpu:a", true), gpu_worker("gpu:a", true)],
            &[usage("gpu:a", 1)],
        );
        assert_eq!(render.gpus.len(), 1);
        assert_eq!(render.gpus[0].running, 1);
    }
}
