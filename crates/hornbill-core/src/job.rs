use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::CoreError;

/// Which process a binary runs as. Selected by `HORNBILL_ROLE` in the
/// container image; each role has its own binary (`hornbill-<role>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerRole {
    /// The HTTP API.
    Server,
    /// CPU media work: probe, proxies, thumbnails, waveforms.
    Media,
    /// GPU export.
    Render,
    /// GPU machine learning (captions). Runs in the separate Python image.
    Ml,
}

impl WorkerRole {
    pub const ALL: [Self; 4] = [Self::Server, Self::Media, Self::Render, Self::Ml];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Media => "media",
            Self::Render => "render",
            Self::Ml => "ml",
        }
    }
}

impl fmt::Display for WorkerRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WorkerRole {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|role| role.as_str() == s)
            .ok_or_else(|| CoreError::UnknownWorkerRole(s.to_owned()))
    }
}

/// Every kind of background job. Stored in `jobs.kind` as [`JobKind::as_str`],
/// a stable dotted name that the Python ml-worker also uses.
/// Concurrency key for jobs that need the GPU.
pub const GPU_CONCURRENCY_KEY: &str = "gpu";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JobKind {
    #[serde(rename = "media.probe")]
    MediaProbe,
    #[serde(rename = "media.proxy")]
    MediaProxy,
    #[serde(rename = "media.thumbnail")]
    MediaThumbnail,
    #[serde(rename = "media.waveform")]
    MediaWaveform,
    #[serde(rename = "ml.transcribe")]
    MlTranscribe,
    #[serde(rename = "render.export")]
    RenderExport,
}

impl JobKind {
    pub const ALL: [Self; 6] = [
        Self::MediaProbe,
        Self::MediaProxy,
        Self::MediaThumbnail,
        Self::MediaWaveform,
        Self::MlTranscribe,
        Self::RenderExport,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MediaProbe => "media.probe",
            Self::MediaProxy => "media.proxy",
            Self::MediaThumbnail => "media.thumbnail",
            Self::MediaWaveform => "media.waveform",
            Self::MlTranscribe => "ml.transcribe",
            Self::RenderExport => "render.export",
        }
    }

    /// The worker role that processes this kind of job.
    #[must_use]
    pub const fn role(self) -> WorkerRole {
        match self {
            Self::MediaProbe | Self::MediaProxy | Self::MediaThumbnail | Self::MediaWaveform => {
                WorkerRole::Media
            }
            Self::MlTranscribe => WorkerRole::Ml,
            Self::RenderExport => WorkerRole::Render,
        }
    }

    /// Queue priority (higher runs first). Quick jobs that make an asset
    /// usable (probe, thumbnail) go ahead of long proxy transcodes.
    #[must_use]
    pub const fn default_priority(self) -> i32 {
        match self {
            Self::MediaProbe => 10,
            Self::MediaThumbnail => 5,
            Self::MediaWaveform => 3,
            Self::MediaProxy | Self::MlTranscribe | Self::RenderExport => 0,
        }
    }

    /// The resource a job of this kind occupies while it runs. GPU jobs
    /// (render, transcription) share one slot per GPU node; see
    /// `concurrency_limits`.
    #[must_use]
    pub const fn concurrency_key(self) -> Option<&'static str> {
        match self {
            Self::RenderExport | Self::MlTranscribe => Some(GPU_CONCURRENCY_KEY),
            Self::MediaProbe | Self::MediaProxy | Self::MediaThumbnail | Self::MediaWaveform => {
                None
            }
        }
    }

    /// All job kinds handled by `role`.
    pub fn for_role(role: WorkerRole) -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(move |kind| kind.role() == role)
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobKind {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == s)
            .ok_or_else(|| CoreError::UnknownJobKind(s.to_owned()))
    }
}

/// Lifecycle of a job row. Mirrors the Postgres enum `job_status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(
    feature = "sqlx",
    sqlx(type_name = "job_status", rename_all = "lowercase")
)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_kind_names_round_trip() {
        for kind in JobKind::ALL {
            assert_eq!(kind.as_str().parse::<JobKind>().unwrap(), kind);
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{}\"", kind.as_str()));
        }
        assert!("media.unknown".parse::<JobKind>().is_err());
    }

    #[test]
    fn every_kind_belongs_to_a_worker_role() {
        let media: Vec<_> = JobKind::for_role(WorkerRole::Media).collect();
        assert_eq!(
            media,
            [
                JobKind::MediaProbe,
                JobKind::MediaProxy,
                JobKind::MediaThumbnail,
                JobKind::MediaWaveform
            ]
        );
        assert_eq!(JobKind::for_role(WorkerRole::Server).count(), 0);
        let total: usize = WorkerRole::ALL
            .into_iter()
            .map(|role| JobKind::for_role(role).count())
            .sum();
        assert_eq!(total, JobKind::ALL.len());
    }

    #[test]
    fn quick_media_jobs_outrank_transcodes() {
        assert!(
            JobKind::MediaProbe.default_priority() > JobKind::MediaThumbnail.default_priority()
        );
        assert!(
            JobKind::MediaThumbnail.default_priority() > JobKind::MediaProxy.default_priority()
        );
    }

    #[test]
    fn worker_role_parses_env_values() {
        assert_eq!("media".parse::<WorkerRole>().unwrap(), WorkerRole::Media);
        assert_eq!(
            "gpu".parse::<WorkerRole>(),
            Err(CoreError::UnknownWorkerRole("gpu".into()))
        );
    }
}
