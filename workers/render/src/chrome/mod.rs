//! The `chrome` render engine: headless Chromium opens the web app's
//! `/render/{exportId}` page, which runs the editor's own renderer (scene
//! builder, WASM compositor, audio mix) and posts raw frames to this worker.
//! Output therefore matches the browser export.
//!
//! ```text
//! worker ──issue render token──▶ Postgres
//! worker ──start bridge (127.0.0.1:port, secret)
//! worker ──launch Chromium──▶ {web}/render/{id}#worker=…&secret=…&token=…
//! page   ──GET /job──▶ bridge            (document snapshot + preset)
//! page   ──GET media with x-render-token──▶ API (read-only, as the owner)
//! page   ──POST /start, /audio, /frame × N, /done──▶ bridge ──▶ encoder
//! ```
//!
//! The URL fragment is never sent to the web server, so the secret and token
//! stay out of its logs.

pub mod bridge;
pub mod browser;

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hornbill_core::RenderEngine;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::time::Instant;
use tracing::{info, warn};

use self::bridge::{Bridge, PageEvent};
use self::browser::Browser;
use crate::encoder::{BoxFuture, FrameSink};
use crate::engine::{Engine, EngineError, RenderInput, RenderOutput};

/// Percent-encode for a URL fragment value.
#[must_use]
pub fn encode_component(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The page URL: `{web}/render/{export}#worker=…&secret=…&token=…`.
#[must_use]
pub fn page_url(web_url: &str, export_id: &str, worker: &str, secret: &str, token: &str) -> String {
    format!(
        "{}/render/{export_id}#worker={}&secret={}&token={}",
        web_url.trim_end_matches('/'),
        encode_component(worker),
        encode_component(secret),
        encode_component(token),
    )
}

fn random_secret() -> Result<String, EngineError> {
    let mut bytes = [0_u8; 24];
    getrandom::fill(&mut bytes)
        .map_err(|err| EngineError::Failed(format!("no randomness: {err}")))?;
    Ok(B64.encode(bytes))
}

pub struct ChromeEngine {
    pub pool: PgPool,
    pub browser: Arc<dyn Browser>,
    /// Where the render worker reaches the web app (e.g. `http://hornbill-web:3000`).
    pub web_url: String,
    /// Fail if the page sends nothing for this long.
    pub stall_timeout: Duration,
    /// Render tokens expire after this (longest expected render).
    pub token_ttl: Duration,
}

impl std::fmt::Debug for ChromeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChromeEngine")
            .field("web_url", &self.web_url)
            .field("stall_timeout", &self.stall_timeout)
            .finish_non_exhaustive()
    }
}

impl Engine for ChromeEngine {
    fn kind(&self) -> RenderEngine {
        RenderEngine::Chrome
    }

    /// The editor's own renderer handles everything the editor can make.
    fn supports(&self, _document: &Value) -> Result<(), Vec<String>> {
        Ok(())
    }

    fn render<'a>(
        &'a self,
        input: RenderInput<'a>,
        sink: &'a mut dyn FrameSink,
    ) -> BoxFuture<'a, Result<RenderOutput, EngineError>> {
        Box::pin(async move {
            let scratch = tempfile::tempdir()
                .map_err(|err| EngineError::Failed(format!("scratch directory: {err}")))?;
            let result = self.run(&input, sink, scratch.path()).await;
            if let Err(err) =
                hornbill_db::render_tokens::revoke_for_export(&self.pool, input.export_id).await
            {
                warn!(export = %input.export_id, error = %err, "could not revoke render tokens");
            }
            // Keep the WAV past the scratch directory's lifetime: the encoder muxes it.
            let mut output = result?;
            if let Some(audio) = output.audio.take() {
                let kept =
                    std::env::temp_dir().join(format!("hornbill-audio-{}.wav", input.export_id));
                tokio::fs::rename(&audio, &kept)
                    .await
                    .or_else(|_| std::fs::copy(&audio, &kept).map(|_| ()))
                    .map_err(|err| EngineError::Failed(format!("keeping the audio mix: {err}")))?;
                output.audio = Some(kept);
            }
            Ok(output)
        })
    }
}

impl ChromeEngine {
    async fn run(
        &self,
        input: &RenderInput<'_>,
        sink: &mut dyn FrameSink,
        scratch: &std::path::Path,
    ) -> Result<RenderOutput, EngineError> {
        let secret = random_secret()?;
        let job = json!({
            "exportId": input.export_id.to_string(),
            "projectId": input.project_id.to_string(),
            "document": input.document,
            "preset": input.preset,
        });
        let mut bridge = Bridge::start(
            &secret,
            job,
            input.preset.rgba_frame_bytes(),
            scratch.join("audio.wav"),
        )
        .await
        .map_err(|err| EngineError::Failed(format!("starting the render bridge: {err}")))?;

        let expires_at = chrono::Utc::now()
            + chrono::Duration::from_std(self.token_ttl)
                .unwrap_or_else(|_| chrono::Duration::hours(6));
        let token = hornbill_db::render_tokens::issue(
            &self.pool,
            input.export_id,
            input.owner_id,
            expires_at,
        )
        .await
        .map_err(|err| EngineError::Failed(format!("issuing a render token: {err}")))?;

        let url = page_url(
            &self.web_url,
            &input.export_id.to_string(),
            &bridge.url(),
            &secret,
            &token,
        );
        let profile = scratch.join("chrome-profile");
        let mut browser = self
            .browser
            .open(&url, &profile)
            .map_err(EngineError::Unavailable)?;
        info!(export = %input.export_id, "render page opened");

        let mut expected: Option<u32> = None;
        let mut received: u32 = 0;
        let mut audio = None;
        let mut last_activity = Instant::now();
        loop {
            tokio::select! {
                biased;
                () = input.cancel.cancelled() => return Err(EngineError::Cancelled),
                Some(frame) = bridge.frames.recv() => {
                    sink.frame(&frame).await?;
                    received += 1;
                    last_activity = Instant::now();
                    if let Some(total) = expected.filter(|total| *total > 0) {
                        #[allow(clippy::cast_precision_loss)]
                        (input.progress)(received as f32 / total as f32);
                    }
                }
                Some(event) = bridge.events.recv() => {
                    last_activity = Instant::now();
                    match event {
                        PageEvent::Started { frame_count } => expected = Some(frame_count),
                        PageEvent::Audio(path) => audio = Some(path),
                        PageEvent::Done => break,
                        PageEvent::Failed { message, retryable } => {
                            let message = format!("render page: {message}");
                            return Err(if retryable {
                                EngineError::Failed(message)
                            } else {
                                EngineError::Rejected(message)
                            });
                        }
                    }
                }
                reason = browser.exited() => {
                    return Err(EngineError::Failed(format!("Chromium exited before finishing: {reason}")));
                }
                () = tokio::time::sleep_until(last_activity + self.stall_timeout) => {
                    return Err(EngineError::Failed(format!(
                        "the render page sent nothing for {}s (stuck loading media?)",
                        self.stall_timeout.as_secs()
                    )));
                }
            }
        }
        // Frames posted just before "done" may still be queued.
        while let Ok(frame) = bridge.frames.try_recv() {
            sink.frame(&frame).await?;
            received += 1;
        }
        match expected {
            Some(total) if total == received => {}
            Some(total) => {
                return Err(EngineError::Failed(format!(
                    "the render page sent {received} of {total} frames"
                )));
            }
            None => {
                return Err(EngineError::Failed(
                    "the render page never reported a frame count".into(),
                ));
            }
        }
        (input.progress)(1.0);
        Ok(RenderOutput { audio })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_url_keeps_secrets_in_the_fragment() {
        let url = page_url(
            "http://hornbill-web:3000/",
            "e1",
            "http://127.0.0.1:4100",
            "s/+=",
            "hbr_x",
        );
        assert_eq!(
            url,
            "http://hornbill-web:3000/render/e1#worker=http%3A%2F%2F127.0.0.1%3A4100&secret=s%2F%2B%3D&token=hbr_x"
        );
    }
}
