//! ml worker settings (environment), on top of the shared `Config`.
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `HORNBILL_ML_URL` | `http://127.0.0.1:3003` | the machine-learning service (a sidecar in Kubernetes) |
//! | `HORNBILL_GPU_SLOT` | `gpu:<node>` (`cpu:<node>` without a GPU) | concurrency slot, shared with the render worker on the same machine |
//! | `HORNBILL_NODE_NAME` | hostname | machine name used in the default slot |

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MlConfig {
    pub service_url: String,
    pub slot_override: Option<String>,
    pub node_name: String,
}

impl MlConfig {
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Self {
        let non_empty = |name: &str| get(name).filter(|value| !value.trim().is_empty());
        Self {
            service_url: non_empty("HORNBILL_ML_URL").map_or_else(
                || "http://127.0.0.1:3003".to_owned(),
                |url| url.trim_end_matches('/').to_owned(),
            ),
            slot_override: non_empty("HORNBILL_GPU_SLOT"),
            node_name: non_empty("HORNBILL_NODE_NAME")
                .or_else(|| non_empty("HOSTNAME"))
                .unwrap_or_else(|| "local".to_owned()),
        }
    }

    /// Same naming as the render worker, so both claim one slot per GPU.
    #[must_use]
    pub fn slot(&self, uses_gpu: bool) -> String {
        self.slot_override.clone().unwrap_or_else(|| {
            let kind = if uses_gpu { "gpu" } else { "cpu" };
            format!("{kind}:{}", self.node_name)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_overrides() {
        let config = MlConfig::from_lookup(|name| (name == "HOSTNAME").then(|| "pod-1".to_owned()));
        assert_eq!(config.service_url, "http://127.0.0.1:3003");
        assert_eq!(config.slot(true), "gpu:pod-1");
        let config = MlConfig::from_lookup(|name| match name {
            "HORNBILL_ML_URL" => Some("http://ml:3003/".into()),
            "HORNBILL_NODE_NAME" => Some("haziq-homelab".into()),
            _ => None,
        });
        assert_eq!(config.service_url, "http://ml:3003");
        assert_eq!(
            config.slot(true),
            "gpu:haziq-homelab",
            "matches the render worker's slot"
        );
        assert_eq!(config.slot(false), "cpu:haziq-homelab");
    }
}
