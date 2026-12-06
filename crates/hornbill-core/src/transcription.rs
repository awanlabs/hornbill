//! Server transcription (speech-to-text for captions): models, backends,
//! status, and what the machine-learning service returns.

use serde::{Deserialize, Serialize};

/// Whisper model sizes. The machine-learning service maps each to the right
/// weights per backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlx", sqlx(type_name = "asr_model"))]
pub enum AsrModel {
    #[serde(rename = "whisper-tiny")]
    #[cfg_attr(feature = "sqlx", sqlx(rename = "whisper-tiny"))]
    WhisperTiny,
    #[default]
    #[serde(rename = "whisper-small")]
    #[cfg_attr(feature = "sqlx", sqlx(rename = "whisper-small"))]
    WhisperSmall,
    #[serde(rename = "whisper-medium")]
    #[cfg_attr(feature = "sqlx", sqlx(rename = "whisper-medium"))]
    WhisperMedium,
    #[serde(rename = "whisper-large-v3-turbo")]
    #[cfg_attr(feature = "sqlx", sqlx(rename = "whisper-large-v3-turbo"))]
    WhisperLargeV3Turbo,
}

impl AsrModel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WhisperTiny => "whisper-tiny",
            Self::WhisperSmall => "whisper-small",
            Self::WhisperMedium => "whisper-medium",
            Self::WhisperLargeV3Turbo => "whisper-large-v3-turbo",
        }
    }
}

/// Speech-to-text runtime in the machine-learning service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlx", sqlx(type_name = "asr_backend"))]
pub enum AsrBackend {
    /// CTranslate2; the default. Segment and word timestamps, language detection.
    #[serde(rename = "faster-whisper")]
    #[cfg_attr(feature = "sqlx", sqlx(rename = "faster-whisper"))]
    FasterWhisper,
    /// ONNX Runtime with the browser's Whisper models. Experimental: no word
    /// timestamps or language detection.
    #[serde(rename = "onnx")]
    #[cfg_attr(feature = "sqlx", sqlx(rename = "onnx"))]
    Onnx,
}

impl AsrBackend {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FasterWhisper => "faster-whisper",
            Self::Onnx => "onnx",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(
    feature = "sqlx",
    sqlx(type_name = "transcription_status", rename_all = "lowercase")
)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptionStatus {
    Queued,
    Running,
    Ready,
    Failed,
    Cancelled,
}

impl TranscriptionStatus {
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

/// A word with its timing (faster-whisper only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TranscriptWord {
    pub start: f64,
    pub end: f64,
    pub word: String,
    #[serde(default)]
    pub probability: Option<f64>,
}

/// A transcribed segment, in seconds from the start of the audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TranscriptSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<TranscriptWord>,
}

/// One backend as the machine-learning service reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrBackendInfo {
    pub name: String,
    pub available: bool,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub word_timestamps: bool,
    #[serde(default)]
    pub experimental: bool,
}

/// Capabilities of an ml worker (from its machine-learning service).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MlCapabilities {
    pub service_version: String,
    pub default_backend: String,
    pub backends: Vec<AsrBackendInfo>,
    pub models: Vec<String>,
    #[serde(default)]
    pub slot: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_machine_learning_service() {
        assert_eq!(
            serde_json::to_value(AsrModel::WhisperLargeV3Turbo).unwrap(),
            "whisper-large-v3-turbo"
        );
        assert_eq!(
            serde_json::from_value::<AsrBackend>("faster-whisper".into()).unwrap(),
            AsrBackend::FasterWhisper
        );
        assert!(serde_json::from_value::<AsrModel>("whisper-huge".into()).is_err());
        assert_eq!(AsrModel::default(), AsrModel::WhisperSmall);
        assert_eq!(AsrBackend::Onnx.as_str(), "onnx");
        assert!(TranscriptionStatus::Running.is_active());
    }

    #[test]
    fn segments_parse_with_or_without_words() {
        let with: TranscriptSegment = serde_json::from_value(serde_json::json!({
            "start": 0.0, "end": 1.5, "text": "Hi.",
            "words": [{ "start": 0.0, "end": 0.5, "word": " Hi.", "probability": 0.9 }]
        }))
        .unwrap();
        assert_eq!(with.words.len(), 1);
        let without: TranscriptSegment =
            serde_json::from_value(serde_json::json!({ "start": 0.0, "end": 1.0, "text": "Hi." }))
                .unwrap();
        assert!(without.words.is_empty());
    }
}
