//! Running ffmpeg/ffprobe as child processes (never linked; see ADR-009).
//!
//! The async layer only: spawn, stream stdout to a callback, keep the tail
//! of stderr for error messages, enforce a timeout, and kill the process on
//! cancellation. Everything about *what* to run lives in `commands`.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use hornbill_queue::JobError;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// Bytes of stderr kept for error messages.
const STDERR_TAIL: usize = 4096;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ToolError {
    #[error("{tool} was not found; install ffmpeg or set HORNBILL_FFMPEG/HORNBILL_FFPROBE")]
    NotFound { tool: String },
    #[error("{tool} timed out after {seconds} s")]
    Timeout { tool: String, seconds: u64 },
    #[error("cancelled (worker shutting down or lease lost)")]
    Cancelled,
    #[error("I/O error running {tool}: {message}")]
    Io { tool: String, message: String },
    #[error("{tool} failed ({status}): {stderr}")]
    Failed {
        tool: String,
        status: String,
        stderr: String,
    },
}

impl ToolError {
    /// Map onto the queue's retry semantics. Infrastructure problems are
    /// retryable; a tool rejecting the input is not (it would fail again).
    #[must_use]
    pub fn into_job_error(self) -> JobError {
        match self {
            Self::Failed { .. } => JobError::permanent(self),
            Self::NotFound { .. } | Self::Timeout { .. } | Self::Cancelled | Self::Io { .. } => {
                JobError::retryable(self)
            }
        }
    }

    #[must_use]
    pub const fn is_input_error(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }
}

/// Locations of the ffmpeg binaries.
#[derive(Debug, Clone)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
        }
    }
}

impl Tools {
    /// Read `HORNBILL_FFMPEG` / `HORNBILL_FFPROBE`, defaulting to `$PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        let get = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let defaults = Self::default();
        Self {
            ffmpeg: get("HORNBILL_FFMPEG").map_or(defaults.ffmpeg, PathBuf::from),
            ffprobe: get("HORNBILL_FFPROBE").map_or(defaults.ffprobe, PathBuf::from),
        }
    }

    /// Run `ffprobe` and return its stdout.
    pub async fn ffprobe(
        &self,
        args: Vec<OsString>,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, ToolError> {
        let mut stdout = Vec::new();
        run(&self.ffprobe, args, timeout, cancel, |chunk| {
            stdout.extend_from_slice(chunk)
        })
        .await?;
        Ok(stdout)
    }

    /// Run `ffmpeg`, handing each stdout chunk to `on_stdout`.
    pub async fn ffmpeg(
        &self,
        args: Vec<OsString>,
        timeout: Duration,
        cancel: &CancellationToken,
        on_stdout: impl FnMut(&[u8]),
    ) -> Result<(), ToolError> {
        run(&self.ffmpeg, args, timeout, cancel, on_stdout).await
    }
}

async fn run(
    program: &PathBuf,
    args: Vec<OsString>,
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_stdout: impl FnMut(&[u8]),
) -> Result<(), ToolError> {
    let tool = program.file_name().map_or_else(
        || program.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let io = |err: std::io::Error| ToolError::Io {
        tool: tool.clone(),
        message: err.to_string(),
    };

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                ToolError::NotFound { tool: tool.clone() }
            } else {
                io(err)
            }
        })?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io(std::io::Error::other("no stdout")))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| io(std::io::Error::other("no stderr")))?;
    let stderr_task = tokio::spawn(read_tail(stderr));

    let work = async {
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let read = stdout.read(&mut buffer).await.map_err(io)?;
            if read == 0 {
                break;
            }
            on_stdout(&buffer[..read]);
        }
        child.wait().await.map_err(io)
    };

    let status = tokio::select! {
        status = work => status?,
        () = cancel.cancelled() => return Err(ToolError::Cancelled),
        () = tokio::time::sleep(timeout) => {
            return Err(ToolError::Timeout { tool, seconds: timeout.as_secs() });
        }
    };
    // `child` is dropped on the early returns above, which kills it.

    let stderr = stderr_task.await.unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(ToolError::Failed {
            tool,
            status: status.to_string(),
            stderr: stderr.trim().to_owned(),
        })
    }
}

/// Read a stream to the end, keeping only the last `STDERR_TAIL` bytes.
async fn read_tail(mut reader: impl AsyncRead + Unpin) -> String {
    let mut tail: VecDeque<u8> = VecDeque::with_capacity(STDERR_TAIL);
    let mut buffer = [0_u8; 4096];
    while let Ok(read) = reader.read(&mut buffer).await {
        if read == 0 {
            break;
        }
        for &byte in &buffer[..read] {
            if tail.len() == STDERR_TAIL {
                tail.pop_front();
            }
            tail.push_back(byte);
        }
    }
    String::from_utf8_lossy(tail.make_contiguous()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_errors_are_permanent_infrastructure_errors_retry() {
        let failed = ToolError::Failed {
            tool: "ffprobe".into(),
            status: "exit status: 1".into(),
            stderr: "Invalid data found when processing input".into(),
        };
        assert!(failed.is_input_error());
        assert!(matches!(failed.into_job_error(), JobError::Permanent(_)));

        for transient in [
            ToolError::NotFound {
                tool: "ffmpeg".into(),
            },
            ToolError::Timeout {
                tool: "ffmpeg".into(),
                seconds: 60,
            },
            ToolError::Cancelled,
            ToolError::Io {
                tool: "ffmpeg".into(),
                message: "broken pipe".into(),
            },
        ] {
            assert!(!transient.is_input_error());
            assert!(matches!(transient.into_job_error(), JobError::Retryable(_)));
        }
    }

    #[tokio::test]
    async fn keeps_only_the_tail_of_stderr() {
        let long = vec![b'x'; STDERR_TAIL * 3];
        let mut input = long.clone();
        input.extend_from_slice(b"the real error");
        let tail = read_tail(&input[..]).await;
        assert_eq!(tail.len(), STDERR_TAIL);
        assert!(tail.ends_with("the real error"));
    }
}
