//! Talking to the machine-learning service (`machine-learning/`):
//! `GET /info` and `POST /transcribe`, whose NDJSON stream is parsed here.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use hornbill_core::{AsrBackend, AsrBackendInfo, TranscriptSegment};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One line of the `/transcribe` stream.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum MlEvent {
    Started {
        backend: AsrBackend,
        model: String,
        duration: f64,
    },
    Progress {
        seconds: f64,
        duration: f64,
    },
    Heartbeat,
    Result {
        language: Option<String>,
        duration: f64,
        segments: Vec<TranscriptSegment>,
    },
    Error {
        message: String,
        #[serde(default)]
        retryable: bool,
    },
}

/// Parse one NDJSON line. Unknown event types are skipped (`Ok(None)`), so a
/// newer service can add events without breaking older workers.
pub fn parse_event(line: &str) -> Result<Option<MlEvent>, serde_json::Error> {
    let line = line.trim();
    if line.is_empty() {
        return Ok(None);
    }
    match serde_json::from_str::<MlEvent>(line) {
        Ok(event) => Ok(Some(event)),
        Err(err) => {
            // A well-formed object of a type we don't know: skip it.
            let value: serde_json::Value = serde_json::from_str(line)?;
            if value
                .get("type")
                .and_then(serde_json::Value::as_str)
                .is_some()
            {
                Ok(None)
            } else {
                Err(err)
            }
        }
    }
}

/// Splits a byte stream into lines across chunk boundaries.
#[derive(Debug, Default)]
pub struct LineBuffer {
    pending: Vec<u8>,
}

impl LineBuffer {
    /// Add a chunk; returns the complete lines it finished.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            lines.push(String::from_utf8_lossy(&line).trim_end().to_owned());
        }
        lines
    }

    /// Whatever is left when the stream ends (a final line without `\n`).
    pub fn finish(&mut self) -> Option<String> {
        let rest = String::from_utf8_lossy(&std::mem::take(&mut self.pending))
            .trim()
            .to_owned();
        (!rest.is_empty()).then_some(rest)
    }
}

/// What `/info` returns (the parts the worker uses).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub version: String,
    pub default_backend: String,
    pub backends: Vec<AsrBackendInfo>,
    pub models: Vec<ServiceModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ServiceModel {
    pub id: String,
}

impl ServiceInfo {
    /// Whether any available backend runs on a GPU.
    #[must_use]
    pub fn uses_gpu(&self) -> bool {
        self.backends
            .iter()
            .any(|backend| backend.available && backend.device.as_deref() == Some("cuda"))
    }
}

/// Options sent with the audio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscribeOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<AsrBackend>,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub word_timestamps: bool,
}

#[derive(Debug, Error)]
pub enum ServiceError {
    /// The service can't be reached or broke the connection (retry later).
    #[error("machine-learning service unreachable: {0}")]
    Unreachable(String),
    /// The service refused the request (bad audio, unknown model, backend
    /// not installed): retrying won't help.
    #[error("machine-learning service refused the request ({status}): {detail}")]
    Rejected { status: u16, detail: String },
    /// The stream ended without a result.
    #[error("machine-learning service: {0}")]
    Protocol(String),
}

impl ServiceError {
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        !matches!(self, Self::Rejected { .. })
    }
}

/// The machine-learning service, behind a trait so the handler is testable.
pub trait SpeechService: Send + Sync {
    fn info(&self) -> BoxFuture<'_, Result<ServiceInfo, ServiceError>>;

    /// Send `audio` (a WAV file) and feed every event to `on_event` until the
    /// stream ends. Dropping the future closes the connection, which stops
    /// the service's decoding.
    fn transcribe<'a>(
        &'a self,
        audio: &'a Path,
        options: &'a TranscribeOptions,
        on_event: &'a mut (dyn FnMut(MlEvent) + Send),
    ) -> BoxFuture<'a, Result<(), ServiceError>>;
}

/// The real client.
#[derive(Debug, Clone)]
pub struct HttpSpeechService {
    base: String,
    http: reqwest::Client,
}

impl HttpSpeechService {
    pub fn new(base: impl Into<String>) -> Result<Self, ServiceError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            // The service sends a heartbeat every 15 s while working.
            .read_timeout(Duration::from_secs(90))
            .build()
            .map_err(|err| ServiceError::Unreachable(err.to_string()))?;
        Ok(Self {
            base: base.into(),
            http,
        })
    }
}

fn unreachable(err: &reqwest::Error) -> ServiceError {
    ServiceError::Unreachable(err.to_string())
}

impl SpeechService for HttpSpeechService {
    fn info(&self) -> BoxFuture<'_, Result<ServiceInfo, ServiceError>> {
        Box::pin(async move {
            let response = self
                .http
                .get(format!("{}/info", self.base))
                .send()
                .await
                .map_err(|err| unreachable(&err))?;
            if !response.status().is_success() {
                return Err(ServiceError::Unreachable(format!(
                    "/info answered {}",
                    response.status()
                )));
            }
            response
                .json()
                .await
                .map_err(|err| ServiceError::Protocol(format!("bad /info: {err}")))
        })
    }

    fn transcribe<'a>(
        &'a self,
        audio: &'a Path,
        options: &'a TranscribeOptions,
        on_event: &'a mut (dyn FnMut(MlEvent) + Send),
    ) -> BoxFuture<'a, Result<(), ServiceError>> {
        Box::pin(async move {
            let file = tokio::fs::File::open(audio).await.map_err(|err| {
                ServiceError::Protocol(format!("reading {}: {err}", audio.display()))
            })?;
            let length = file
                .metadata()
                .await
                .map_err(|err| ServiceError::Protocol(err.to_string()))?
                .len();
            let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file));
            let audio_part = reqwest::multipart::Part::stream_with_length(body, length)
                .file_name("audio.wav")
                .mime_str("audio/wav")
                .map_err(|err| ServiceError::Protocol(err.to_string()))?;
            let options_json = serde_json::to_string(options)
                .map_err(|err| ServiceError::Protocol(err.to_string()))?;
            let form = reqwest::multipart::Form::new()
                .part("audio", audio_part)
                .text("options", options_json);

            let mut response = self
                .http
                .post(format!("{}/transcribe", self.base))
                .multipart(form)
                .send()
                .await
                .map_err(|err| unreachable(&err))?;
            let status = response.status();
            if status.is_client_error() || status == reqwest::StatusCode::SERVICE_UNAVAILABLE {
                let detail = response.text().await.unwrap_or_default();
                return Err(ServiceError::Rejected {
                    status: status.as_u16(),
                    detail,
                });
            }
            if !status.is_success() {
                return Err(ServiceError::Unreachable(format!(
                    "/transcribe answered {status}"
                )));
            }

            let mut lines = LineBuffer::default();
            let mut finished = false;
            let mut handle = |line: &str, finished: &mut bool| -> Result<(), ServiceError> {
                match parse_event(line) {
                    Ok(Some(event)) => {
                        *finished |=
                            matches!(event, MlEvent::Result { .. } | MlEvent::Error { .. });
                        on_event(event);
                        Ok(())
                    }
                    Ok(None) => Ok(()),
                    Err(err) => Err(ServiceError::Protocol(format!("bad event {line:?}: {err}"))),
                }
            };
            while let Some(chunk) = response.chunk().await.map_err(|err| unreachable(&err))? {
                for line in lines.push(&chunk) {
                    handle(&line, &mut finished)?;
                }
            }
            if let Some(line) = lines.finish() {
                handle(&line, &mut finished)?;
            }
            if finished {
                Ok(())
            } else {
                Err(ServiceError::Unreachable(
                    "the stream ended without a result".into(),
                ))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_event_type() {
        assert_eq!(
            parse_event(r#"{"type":"started","backend":"faster-whisper","model":"whisper-small","duration":31.5}"#).unwrap(),
            Some(MlEvent::Started { backend: AsrBackend::FasterWhisper, model: "whisper-small".into(), duration: 31.5 })
        );
        assert_eq!(
            parse_event(r#"{"type":"progress","seconds":4.0,"duration":31.5}"#).unwrap(),
            Some(MlEvent::Progress {
                seconds: 4.0,
                duration: 31.5
            })
        );
        assert_eq!(
            parse_event(r#"{"type":"heartbeat"}"#).unwrap(),
            Some(MlEvent::Heartbeat)
        );
        let result = parse_event(
            r#"{"type":"result","backend":"onnx","model":"whisper-tiny","language":null,"duration":3.0,
                "segments":[{"start":0.0,"end":1.0,"text":"Hi.","words":[]}]}"#,
        )
        .unwrap()
        .unwrap();
        assert!(
            matches!(result, MlEvent::Result { ref segments, .. } if segments[0].text == "Hi.")
        );
        assert_eq!(
            parse_event(r#"{"type":"error","message":"CUDA out of memory","retryable":true}"#)
                .unwrap(),
            Some(MlEvent::Error {
                message: "CUDA out of memory".into(),
                retryable: true
            })
        );
    }

    #[test]
    fn unknown_events_are_skipped_but_garbage_is_an_error() {
        assert_eq!(
            parse_event(r#"{"type":"diagnostics","gpuMemory":123}"#).unwrap(),
            None
        );
        assert_eq!(parse_event("   ").unwrap(), None);
        assert!(parse_event("not json").is_err());
        assert!(parse_event(r#"{"no":"type"}"#).is_err());
    }

    #[test]
    fn lines_survive_chunk_boundaries() {
        let mut buffer = LineBuffer::default();
        assert!(buffer.push(b"{\"type\":\"heart").is_empty());
        assert_eq!(
            buffer.push(b"beat\"}\n{\"type\""),
            vec![r#"{"type":"heartbeat"}"#]
        );
        assert_eq!(
            buffer.push(b":\"heartbeat\"}\r\n"),
            vec![r#"{"type":"heartbeat"}"#]
        );
        assert!(buffer.push(b"{\"tail\":1}").is_empty());
        assert_eq!(buffer.finish().as_deref(), Some(r#"{"tail":1}"#));
        assert_eq!(buffer.finish(), None);
    }

    #[test]
    fn options_leave_out_defaults() {
        let options = TranscribeOptions {
            backend: None,
            model: "whisper-small".into(),
            language: Some("ms".into()),
            word_timestamps: true,
        };
        assert_eq!(
            serde_json::to_value(&options).unwrap(),
            serde_json::json!({ "model": "whisper-small", "language": "ms", "wordTimestamps": true })
        );
        assert!(ServiceError::Unreachable("x".into()).is_retryable());
        assert!(
            !ServiceError::Rejected {
                status: 422,
                detail: "x".into()
            }
            .is_retryable()
        );
    }
}
