//! Render engines (Strategy): something that turns a project document into
//! RGBA frames (and an optional audio mix) for the encoder.
//!
//! - `chrome`: headless Chromium runs the editor's own exporter (PR 2)
//! - `native`: Rust compositor on wgpu, experimental (PR 4)
//! - `auto`: native when it supports the document, else chrome
//!
//! Until an engine ships, it is registered as [`Unavailable`], which fails the
//! export with a clear message instead of hanging.

use std::path::PathBuf;
use std::sync::Arc;

use hornbill_core::{ExportId, ExportPreset, ProjectId, RenderEngine, UserId, VideoEncoder};
use serde_json::Value;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::encoder::{BoxFuture, Codec, EncodeError, FrameSink};

/// What an engine renders.
pub struct RenderInput<'a> {
    pub export_id: ExportId,
    pub project_id: ProjectId,
    /// Who the export belongs to (engines that read media act as them).
    pub owner_id: UserId,
    pub document: &'a Value,
    pub preset: &'a ExportPreset,
    pub cancel: &'a CancellationToken,
    /// Report progress in `0..=1` (cheap; the caller throttles writes).
    pub progress: &'a (dyn Fn(f32) + Send + Sync),
}

impl std::fmt::Debug for RenderInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderInput")
            .field("export_id", &self.export_id)
            .field("preset", self.preset)
            .finish_non_exhaustive()
    }
}

/// What an engine produced besides the frames.
#[derive(Debug, Default)]
pub struct RenderOutput {
    /// The audio mix as a WAV file, muxed by the encoder.
    pub audio: Option<PathBuf>,
}

#[derive(Debug, Error)]
pub enum EngineError {
    /// This worker can't run the engine (not built yet, not installed).
    #[error("{0}")]
    Unavailable(String),
    /// The document uses features this engine can't render faithfully.
    #[error("the {engine} engine can't render this project yet: {}", features.join(", "))]
    Unsupported {
        engine: RenderEngine,
        features: Vec<String>,
    },
    /// The export was cancelled (or the worker is stopping).
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Encode(#[from] EncodeError),
    /// Anything else, possibly transient (retried).
    #[error("{0}")]
    Failed(String),
    /// The project can't be rendered as it is (fails the same way every time).
    #[error("{0}")]
    Rejected(String),
}

impl EngineError {
    /// Worth retrying on the next attempt.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(self, Self::Failed(_) | Self::Encode(EncodeError::Io(_)))
    }
}

pub trait Engine: Send + Sync {
    fn kind(&self) -> RenderEngine;

    /// Whether this worker can run the engine at all (installed, built).
    fn available(&self) -> bool {
        true
    }

    /// Whether this engine can render `document` faithfully. `Err` lists
    /// what it can't do yet.
    fn supports(&self, document: &Value) -> Result<(), Vec<String>>;

    /// Render every frame into `sink`, in order.
    fn render<'a>(
        &'a self,
        input: RenderInput<'a>,
        sink: &'a mut dyn FrameSink,
    ) -> BoxFuture<'a, Result<RenderOutput, EngineError>>;
}

/// An engine this worker doesn't have (yet).
#[derive(Debug, Clone)]
pub struct Unavailable {
    pub kind: RenderEngine,
    pub reason: String,
}

impl Engine for Unavailable {
    fn kind(&self) -> RenderEngine {
        self.kind
    }

    fn available(&self) -> bool {
        false
    }

    fn supports(&self, _document: &Value) -> Result<(), Vec<String>> {
        Err(vec![self.reason.clone()])
    }

    fn render<'a>(
        &'a self,
        _input: RenderInput<'a>,
        _sink: &'a mut dyn FrameSink,
    ) -> BoxFuture<'a, Result<RenderOutput, EngineError>> {
        let reason = self.reason.clone();
        Box::pin(async move { Err(EngineError::Unavailable(reason)) })
    }
}

/// Moving colour bars, ignoring the document. Used by `hornbill-render
/// selftest` (NVENC smoke test and speed check) and by tests.
#[derive(Debug, Clone)]
pub struct TestPattern {
    pub frames: u32,
}

/// One test-pattern frame: a hue gradient that scrolls with `index`.
#[must_use]
pub fn test_pattern_frame(width: u32, height: u32, index: u32) -> Vec<u8> {
    let mut frame = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            let shift = (x + index * 4) % width.max(1);
            // Values are reduced modulo 256 first, so the casts are exact.
            #[allow(clippy::cast_possible_truncation)]
            {
                frame.push(((shift * 255) / width.max(1)) as u8);
                frame.push(((y * 255) / height.max(1)) as u8);
                frame.push((index % 256) as u8);
            }
            frame.push(255);
        }
    }
    frame
}

impl Engine for TestPattern {
    fn kind(&self) -> RenderEngine {
        RenderEngine::Native
    }

    fn supports(&self, _document: &Value) -> Result<(), Vec<String>> {
        Ok(())
    }

    fn render<'a>(
        &'a self,
        input: RenderInput<'a>,
        sink: &'a mut dyn FrameSink,
    ) -> BoxFuture<'a, Result<RenderOutput, EngineError>> {
        Box::pin(async move {
            for index in 0..self.frames {
                if input.cancel.is_cancelled() {
                    return Err(EngineError::Cancelled);
                }
                let frame = test_pattern_frame(input.preset.width, input.preset.height, index);
                sink.frame(&frame).await?;
                #[allow(clippy::cast_precision_loss)]
                (input.progress)((index + 1) as f32 / self.frames.max(1) as f32);
            }
            Ok(RenderOutput::default())
        })
    }
}

/// The engines a worker has, one per kind.
#[derive(Clone)]
pub struct Engines {
    pub chrome: Arc<dyn Engine>,
    pub native: Arc<dyn Engine>,
}

impl std::fmt::Debug for Engines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engines")
            .field("chrome", &self.chrome.kind())
            .field("native", &self.native.kind())
            .finish()
    }
}

impl Engines {
    /// Engines of this release: neither ships yet (PR 2: chrome, PR 4: native).
    #[must_use]
    pub fn current() -> Self {
        Self {
            chrome: Arc::new(Unavailable {
                kind: RenderEngine::Chrome,
                reason: "the chrome render engine isn't available on this worker yet".into(),
            }),
            native: Arc::new(Unavailable {
                kind: RenderEngine::Native,
                reason: "the native render engine isn't available on this worker yet".into(),
            }),
        }
    }

    /// The engines for this worker: chrome when the web app URL is set and
    /// Chromium runs here; native isn't available yet (PR 4).
    pub async fn build(config: &crate::config::RenderConfig, pool: &sqlx::PgPool) -> Self {
        let native = Self::current().native;
        let unavailable = |reason: String| -> Arc<dyn Engine> {
            Arc::new(Unavailable {
                kind: RenderEngine::Chrome,
                reason,
            })
        };
        let Some(web_url) = config.web_url.clone() else {
            return Self {
                chrome: unavailable(
                    "the chrome render engine needs HORNBILL_WEB_URL (the web app's address)"
                        .into(),
                ),
                native,
            };
        };
        let Some(version) = crate::chrome::browser::version(&config.chrome).await else {
            return Self {
                chrome: unavailable(format!(
                    "the chrome render engine needs Chromium ({} wasn't found)",
                    config.chrome
                )),
                native,
            };
        };
        tracing::info!(%version, gl = ?config.chrome_gl, "chrome render engine ready");
        Self {
            chrome: Arc::new(crate::chrome::ChromeEngine {
                pool: pool.clone(),
                browser: Arc::new(crate::chrome::browser::Chromium {
                    program: config.chrome.clone(),
                    gl: config.chrome_gl,
                    extra_flags: config.chrome_flags.clone(),
                }),
                web_url,
                stall_timeout: std::time::Duration::from_secs(120),
                token_ttl: std::time::Duration::from_secs(6 * 60 * 60),
            }),
            native,
        }
    }

    /// Engines this worker can actually run (for the capability report).
    #[must_use]
    pub fn runnable(&self) -> Vec<RenderEngine> {
        [&self.chrome, &self.native]
            .into_iter()
            .filter(|engine| engine.available())
            .map(|engine| engine.kind())
            .collect()
    }

    /// Pick the engine for an export: the one requested, else the worker's
    /// default. `auto` takes native when it supports the document, else chrome.
    pub fn resolve(
        &self,
        requested: Option<RenderEngine>,
        default: RenderEngine,
        document: &Value,
    ) -> Result<Arc<dyn Engine>, EngineError> {
        match requested.unwrap_or(default) {
            RenderEngine::Chrome => Ok(self.chrome.clone()),
            RenderEngine::Native => match self.native.supports(document) {
                Ok(()) => Ok(self.native.clone()),
                Err(features) if !self.native.available() => {
                    Err(EngineError::Unavailable(features.join(", ")))
                }
                Err(features) => Err(EngineError::Unsupported {
                    engine: RenderEngine::Native,
                    features,
                }),
            },
            RenderEngine::Auto => {
                if self.native.available() && self.native.supports(document).is_ok() {
                    Ok(self.native.clone())
                } else {
                    Ok(self.chrome.clone())
                }
            }
        }
    }
}

/// Pick the codec: the encoder requested, else the worker's default. `auto`
/// uses NVENC when it works here.
pub fn resolve_codec(
    requested: Option<VideoEncoder>,
    default: VideoEncoder,
    nvenc_available: bool,
) -> Result<Codec, EngineError> {
    match requested.unwrap_or(default) {
        VideoEncoder::Auto if nvenc_available => Ok(Codec::Nvenc),
        VideoEncoder::Auto | VideoEncoder::Cpu => Ok(Codec::X264),
        VideoEncoder::Nvenc if nvenc_available => Ok(Codec::Nvenc),
        VideoEncoder::Nvenc => Err(EngineError::Unavailable(
            "NVENC isn't available on this render worker (no working NVIDIA GPU)".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A real-ish engine that only accepts documents without "effects".
    struct Picky(RenderEngine);

    impl Engine for Picky {
        fn kind(&self) -> RenderEngine {
            self.0
        }
        fn supports(&self, document: &Value) -> Result<(), Vec<String>> {
            if document.get("effects").is_some() {
                Err(vec!["effects".into()])
            } else {
                Ok(())
            }
        }
        fn render<'a>(
            &'a self,
            _input: RenderInput<'a>,
            _sink: &'a mut dyn FrameSink,
        ) -> BoxFuture<'a, Result<RenderOutput, EngineError>> {
            Box::pin(async { Ok(RenderOutput::default()) })
        }
    }

    fn engines_with_native() -> Engines {
        Engines {
            chrome: Arc::new(Picky(RenderEngine::Chrome)),
            native: Arc::new(Picky(RenderEngine::Native)),
        }
    }

    #[test]
    fn requested_engine_wins_over_the_default() {
        let engines = engines_with_native();
        let doc = json!({});
        assert_eq!(
            engines
                .resolve(None, RenderEngine::Chrome, &doc)
                .unwrap()
                .kind(),
            RenderEngine::Chrome
        );
        assert_eq!(
            engines
                .resolve(Some(RenderEngine::Native), RenderEngine::Chrome, &doc)
                .unwrap()
                .kind(),
            RenderEngine::Native
        );
    }

    #[test]
    fn auto_uses_native_only_for_supported_documents() {
        let engines = engines_with_native();
        assert_eq!(
            engines
                .resolve(Some(RenderEngine::Auto), RenderEngine::Chrome, &json!({}))
                .unwrap()
                .kind(),
            RenderEngine::Native
        );
        assert_eq!(
            engines
                .resolve(
                    Some(RenderEngine::Auto),
                    RenderEngine::Chrome,
                    &json!({ "effects": [] })
                )
                .unwrap()
                .kind(),
            RenderEngine::Chrome
        );
    }

    #[test]
    fn explicit_native_refuses_what_it_cant_render() {
        let engines = engines_with_native();
        let err = engines
            .resolve(
                Some(RenderEngine::Native),
                RenderEngine::Chrome,
                &json!({ "effects": [] }),
            )
            .err()
            .unwrap();
        assert!(matches!(err, EngineError::Unsupported { .. }));
        assert!(err.to_string().contains("effects"));
        assert!(!err.is_retryable());
    }

    #[test]
    fn placeholders_are_unavailable_not_unsupported() {
        let engines = Engines::current();
        assert!(engines.runnable().is_empty());
        let err = engines
            .resolve(Some(RenderEngine::Native), RenderEngine::Chrome, &json!({}))
            .err()
            .unwrap();
        assert!(matches!(err, EngineError::Unavailable(_)), "{err:?}");
        // auto falls back to chrome, which then reports itself unavailable when rendering.
        assert_eq!(
            engines
                .resolve(Some(RenderEngine::Auto), RenderEngine::Chrome, &json!({}))
                .unwrap()
                .kind(),
            RenderEngine::Chrome
        );
        assert_eq!(
            engines_with_native().runnable(),
            vec![RenderEngine::Chrome, RenderEngine::Native]
        );
    }

    #[test]
    fn codec_follows_request_default_and_hardware() {
        assert_eq!(
            resolve_codec(None, VideoEncoder::Auto, true).unwrap(),
            Codec::Nvenc
        );
        assert_eq!(
            resolve_codec(None, VideoEncoder::Auto, false).unwrap(),
            Codec::X264
        );
        assert_eq!(
            resolve_codec(Some(VideoEncoder::Cpu), VideoEncoder::Nvenc, true).unwrap(),
            Codec::X264
        );
        assert!(matches!(
            resolve_codec(Some(VideoEncoder::Nvenc), VideoEncoder::Auto, false),
            Err(EngineError::Unavailable(_))
        ));
    }

    #[test]
    fn test_pattern_frames_have_the_right_size_and_move() {
        let a = test_pattern_frame(64, 32, 0);
        let b = test_pattern_frame(64, 32, 1);
        assert_eq!(a.len(), 64 * 32 * 4);
        assert_ne!(a, b);
    }
}
