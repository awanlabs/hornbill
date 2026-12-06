//! What a worker can do, as reported to the `workers` table and read by
//! `/api/health`.

use serde::{Deserialize, Serialize};

use crate::{RenderEngine, VideoEncoder};

/// A GPU a worker can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    pub name: String,
    pub memory_mb: Option<u32>,
    /// `h264_nvenc` encoded a test frame at startup.
    pub nvenc: bool,
}

/// Capabilities of a render worker.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderCapabilities {
    /// Engines this worker can run (its default first).
    pub engines: Vec<RenderEngine>,
    /// Encoders that work on this worker.
    pub encoders: Vec<VideoEncoder>,
    #[serde(default)]
    pub gpu: Option<GpuInfo>,
    /// The GPU concurrency slot it claims in (e.g. `gpu:haziq-homelab`).
    #[serde(default)]
    pub slot: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_round_trip_as_camel_case_json() {
        let caps = RenderCapabilities {
            engines: vec![RenderEngine::Chrome],
            encoders: vec![VideoEncoder::Nvenc, VideoEncoder::Cpu],
            gpu: Some(GpuInfo {
                name: "GTX 1060".into(),
                memory_mb: Some(3072),
                nvenc: true,
            }),
            slot: Some("gpu:node".into()),
        };
        let json = serde_json::to_value(&caps).unwrap();
        assert_eq!(json["gpu"]["memoryMb"], 3072);
        assert_eq!(
            serde_json::from_value::<RenderCapabilities>(json).unwrap(),
            caps
        );
        // Older or partial reports still parse.
        let minimal: RenderCapabilities =
            serde_json::from_value(serde_json::json!({ "engines": [], "encoders": ["cpu"] }))
                .unwrap();
        assert!(minimal.gpu.is_none());
    }
}
