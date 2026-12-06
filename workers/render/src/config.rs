//! Render worker settings (environment), on top of the shared `Config`.
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `HORNBILL_RENDER_ENGINE` | `chrome` | Engine for exports that don't ask for one (`chrome`, `native`, `auto`) |
//! | `HORNBILL_RENDER_ENCODER` | `auto` | Encoder for exports that don't ask for one (`auto`, `nvenc`, `cpu`) |
//! | `HORNBILL_GPU_SLOT` | `gpu:<node>` (or `cpu:<node>` without NVENC) | Concurrency slot shared with other GPU workers on this machine |
//! | `HORNBILL_NODE_NAME` | hostname | Machine name used in the default slot (set from the Kubernetes node name) |
//! | `HORNBILL_FFMPEG` | `ffmpeg` | ffmpeg binary |
//! | `HORNBILL_WEB_URL` | unset | Where this worker reaches the web app; the chrome engine needs it |
//! | `HORNBILL_CHROME` | `chromium` | Chromium binary for the chrome engine |
//! | `HORNBILL_CHROME_GL` | `swiftshader` | WebGL in Chromium: `swiftshader` (CPU) or `gpu` (Vulkan) |
//! | `HORNBILL_CHROME_FLAGS` | empty | Extra Chromium flags, space separated |

use hornbill_core::{RenderEngine, VideoEncoder};

use crate::chrome::browser::ChromeGl;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
#[error("invalid {name}: {reason}")]
pub struct RenderConfigError {
    pub name: &'static str,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderConfig {
    pub default_engine: RenderEngine,
    pub default_encoder: VideoEncoder,
    /// Explicit slot; `None` derives `gpu:<node>` / `cpu:<node>`.
    pub slot_override: Option<String>,
    pub node_name: String,
    pub ffmpeg: String,
    pub web_url: Option<String>,
    pub chrome: String,
    pub chrome_gl: ChromeGl,
    pub chrome_flags: Vec<String>,
}

impl RenderConfig {
    pub fn from_env() -> Result<Self, RenderConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Testable: reads variables through `get`.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, RenderConfigError> {
        let non_empty = |name: &str| get(name).filter(|value| !value.trim().is_empty());
        let default_engine = match non_empty("HORNBILL_RENDER_ENGINE") {
            Some(value) => value.parse().map_err(|_| RenderConfigError {
                name: "HORNBILL_RENDER_ENGINE",
                reason: format!("{value:?} (expected chrome, native or auto)"),
            })?,
            None => RenderEngine::default(),
        };
        let default_encoder = match non_empty("HORNBILL_RENDER_ENCODER") {
            Some(value) => value.parse().map_err(|_| RenderConfigError {
                name: "HORNBILL_RENDER_ENCODER",
                reason: format!("{value:?} (expected auto, nvenc or cpu)"),
            })?,
            None => VideoEncoder::default(),
        };
        let node_name = non_empty("HORNBILL_NODE_NAME")
            .or_else(|| non_empty("HOSTNAME"))
            .unwrap_or_else(|| "local".to_owned());
        let chrome_gl = match non_empty("HORNBILL_CHROME_GL") {
            Some(value) => value.parse().map_err(|reason| RenderConfigError {
                name: "HORNBILL_CHROME_GL",
                reason,
            })?,
            None => ChromeGl::Swiftshader,
        };
        Ok(Self {
            default_engine,
            default_encoder,
            slot_override: non_empty("HORNBILL_GPU_SLOT"),
            node_name,
            ffmpeg: non_empty("HORNBILL_FFMPEG").unwrap_or_else(|| "ffmpeg".to_owned()),
            web_url: non_empty("HORNBILL_WEB_URL").map(|url| url.trim_end_matches('/').to_owned()),
            chrome: non_empty("HORNBILL_CHROME").unwrap_or_else(|| "chromium".to_owned()),
            chrome_gl,
            chrome_flags: non_empty("HORNBILL_CHROME_FLAGS")
                .map(|flags| flags.split_whitespace().map(str::to_owned).collect())
                .unwrap_or_default(),
        })
    }

    /// The concurrency slot this worker claims GPU-keyed jobs in. Workers on
    /// one machine share it, so render and ML never use the GPU at once.
    #[must_use]
    pub fn slot(&self, has_gpu: bool) -> String {
        self.slot_override.clone().unwrap_or_else(|| {
            let kind = if has_gpu { "gpu" } else { "cpu" };
            format!("{kind}:{}", self.node_name)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn config(vars: &[(&str, &str)]) -> Result<RenderConfig, RenderConfigError> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        RenderConfig::from_lookup(|name| vars.get(name).cloned())
    }

    #[test]
    fn defaults_are_chrome_auto_and_a_node_slot() {
        let config = config(&[("HOSTNAME", "hornbill-render-abc")]).unwrap();
        assert_eq!(config.default_engine, RenderEngine::Chrome);
        assert_eq!(config.default_encoder, VideoEncoder::Auto);
        assert_eq!(config.slot(true), "gpu:hornbill-render-abc");
        assert_eq!(config.slot(false), "cpu:hornbill-render-abc");
    }

    #[test]
    fn node_name_and_override_win() {
        let config = config(&[
            ("HOSTNAME", "pod-xyz"),
            ("HORNBILL_NODE_NAME", "haziq-homelab"),
            ("HORNBILL_RENDER_ENGINE", "Auto"),
            ("HORNBILL_RENDER_ENCODER", "nvenc"),
        ])
        .unwrap();
        assert_eq!(config.slot(true), "gpu:haziq-homelab");
        assert_eq!(
            (config.default_engine, config.default_encoder),
            (RenderEngine::Auto, VideoEncoder::Nvenc)
        );
        let pinned = super::RenderConfig {
            slot_override: Some("gpu:shared".into()),
            ..config
        };
        assert_eq!(pinned.slot(false), "gpu:shared");
    }

    #[test]
    fn chrome_settings() {
        let config = config(&[
            ("HORNBILL_WEB_URL", "http://hornbill-web:3000/"),
            ("HORNBILL_CHROME_GL", "gpu"),
            ("HORNBILL_CHROME_FLAGS", "--foo  --bar=1"),
        ])
        .unwrap();
        assert_eq!(config.web_url.as_deref(), Some("http://hornbill-web:3000"));
        assert_eq!(config.chrome, "chromium");
        assert_eq!(config.chrome_gl, ChromeGl::Gpu);
        assert_eq!(config.chrome_flags, vec!["--foo", "--bar=1"]);
        assert_eq!(
            super::RenderConfig::from_lookup(|_| None)
                .unwrap()
                .chrome_gl,
            ChromeGl::Swiftshader
        );
        assert_eq!(
            config_err("HORNBILL_CHROME_GL", "opengl"),
            "HORNBILL_CHROME_GL"
        );
    }

    fn config_err(name: &str, value: &str) -> &'static str {
        config(&[(name, value)]).unwrap_err().name
    }

    #[test]
    fn rejects_unknown_values() {
        assert_eq!(
            config(&[("HORNBILL_RENDER_ENGINE", "blender")])
                .unwrap_err()
                .name,
            "HORNBILL_RENDER_ENGINE"
        );
        assert_eq!(
            config(&[("HORNBILL_RENDER_ENCODER", "gpu")])
                .unwrap_err()
                .name,
            "HORNBILL_RENDER_ENCODER"
        );
    }
}
