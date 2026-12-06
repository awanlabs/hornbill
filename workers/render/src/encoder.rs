//! Encoding raw RGBA frames to H.264/MP4 with ffmpeg (ADR-009: the CLI as a
//! subprocess). Two steps:
//!
//! 1. video: frames on stdin → `h264_nvenc` or `libx264` → `<out>.video.mp4`
//! 2. finish: remux (video copied) plus the optional audio mix (AAC), with
//!    `+faststart`, → `<out>`
//!
//! Audio only exists once an engine has rendered the whole timeline, so it
//! can't be an input of step 1. The remux costs seconds, not a re-encode.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;

use hornbill_core::ExportPreset;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::task::JoinHandle;

/// Lines of ffmpeg stderr kept for error messages.
const STDERR_TAIL: usize = 20;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The encoder actually used (after resolving `auto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Nvenc,
    X264,
}

impl Codec {
    #[must_use]
    pub const fn as_video_encoder(self) -> hornbill_core::VideoEncoder {
        match self {
            Self::Nvenc => hornbill_core::VideoEncoder::Nvenc,
            Self::X264 => hornbill_core::VideoEncoder::Cpu,
        }
    }
}

#[derive(Debug, Error)]
pub enum EncodeError {
    #[error("frame is {got} bytes, expected {expected} ({width}x{height} RGBA)")]
    FrameSize {
        got: usize,
        expected: usize,
        width: u32,
        height: u32,
    },
    #[error("could not start ffmpeg ({program}): {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("ffmpeg failed: {0}")]
    Ffmpeg(String),
    #[error("I/O error while encoding: {0}")]
    Io(#[from] std::io::Error),
}

/// Somewhere frames go: the encoder in production, a counter in tests.
pub trait FrameSink: Send {
    /// One RGBA frame of the preset's size.
    fn frame<'a>(&'a mut self, rgba: &'a [u8]) -> BoxFuture<'a, Result<(), EncodeError>>;
}

/// A running encode.
pub trait EncodeSession: FrameSink {
    /// Close the video stream, mux `audio` (a WAV) if given, and write the
    /// final MP4. Returns its size in bytes.
    fn finish(
        self: Box<Self>,
        audio: Option<PathBuf>,
    ) -> BoxFuture<'static, Result<u64, EncodeError>>;
}

/// Starts encode sessions (injected so the handler is testable without ffmpeg).
pub trait Encoder: Send + Sync {
    fn start(
        &self,
        codec: Codec,
        preset: &ExportPreset,
        output: &Path,
    ) -> Result<Box<dyn EncodeSession>, EncodeError>;
}

fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// Arguments for step 1 (raw RGBA on stdin → H.264 video-only MP4).
#[must_use]
pub fn video_args(codec: Codec, preset: &ExportPreset, output: &Path) -> Vec<OsString> {
    let size = format!("{}x{}", preset.width, preset.height);
    let rate = format!("{}/{}", preset.fps_numerator, preset.fps_denominator);
    let bitrate = preset.video_bitrate_kbps;
    // Keyframe every ~2 s, for seeking in players.
    let gop = (2 * preset.fps_numerator)
        .div_ceil(preset.fps_denominator.max(1))
        .max(1);
    let mut args = os(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
    ]);
    args.extend(os(&[
        "-s",
        &size,
        "-framerate",
        &rate,
        "-i",
        "pipe:0",
        "-an",
    ]));
    match codec {
        // p5 = good quality on Pascal and newer; VBR towards the target.
        Codec::Nvenc => args.extend(os(&["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr"])),
        Codec::X264 => args.extend(os(&["-c:v", "libx264", "-preset", "medium"])),
    }
    args.extend(os(&[
        "-b:v",
        &format!("{bitrate}k"),
        "-maxrate",
        &format!("{}k", bitrate.saturating_mul(3) / 2),
        "-bufsize",
        &format!("{}k", bitrate.saturating_mul(2)),
        "-g",
        &gop.to_string(),
        "-pix_fmt",
        "yuv420p",
        "-y",
    ]));
    args.push(output.as_os_str().to_owned());
    args
}

/// Arguments for step 2 (copy video, add AAC audio, faststart).
#[must_use]
pub fn finish_args(video: &Path, audio: Option<&Path>, output: &Path) -> Vec<OsString> {
    let mut args = os(&["-hide_banner", "-loglevel", "error", "-i"]);
    args.push(video.as_os_str().to_owned());
    if let Some(audio) = audio {
        args.push("-i".into());
        args.push(audio.as_os_str().to_owned());
        args.extend(os(&[
            "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac", "-b:a", "192k",
        ]));
        // The video defines the length; trailing silence is cut.
        args.extend(os(&["-shortest"]));
    } else {
        args.extend(os(&["-map", "0:v:0", "-c:v", "copy"]));
    }
    args.extend(os(&["-movflags", "+faststart", "-y"]));
    args.push(output.as_os_str().to_owned());
    args
}

fn video_path(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_owned();
    name.push(".video.mp4");
    PathBuf::from(name)
}

/// Collect the last lines of a child's stderr.
fn collect_stderr(child: &mut Child) -> JoinHandle<String> {
    let stderr = child.stderr.take();
    tokio::spawn(async move {
        let Some(stderr) = stderr else {
            return String::new();
        };
        let mut lines = BufReader::new(stderr).lines();
        let mut tail = VecDeque::with_capacity(STDERR_TAIL);
        while let Ok(Some(line)) = lines.next_line().await {
            if tail.len() == STDERR_TAIL {
                tail.pop_front();
            }
            tail.push_back(line);
        }
        Vec::from(tail).join("\n")
    })
}

/// The real encoder: ffmpeg subprocesses.
#[derive(Debug, Clone)]
pub struct FfmpegEncoder {
    pub program: String,
}

impl FfmpegEncoder {
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
        }
    }
}

impl Encoder for FfmpegEncoder {
    fn start(
        &self,
        codec: Codec,
        preset: &ExportPreset,
        output: &Path,
    ) -> Result<Box<dyn EncodeSession>, EncodeError> {
        let video = video_path(output);
        let mut child = Command::new(&self.program)
            .args(video_args(codec, preset, &video))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| EncodeError::Spawn {
                program: self.program.clone(),
                source,
            })?;
        let stdin = child.stdin.take();
        let stderr = collect_stderr(&mut child);
        Ok(Box::new(FfmpegSession {
            program: self.program.clone(),
            child,
            stdin,
            stderr,
            frame_bytes: preset.rgba_frame_bytes(),
            size: (preset.width, preset.height),
            video,
            output: output.to_owned(),
        }))
    }
}

struct FfmpegSession {
    program: String,
    child: Child,
    stdin: Option<ChildStdin>,
    stderr: JoinHandle<String>,
    frame_bytes: usize,
    size: (u32, u32),
    video: PathBuf,
    output: PathBuf,
}

impl FfmpegSession {
    /// ffmpeg's own error, once it has exited.
    async fn failure(&mut self) -> EncodeError {
        self.stdin = None;
        if let Err(err) = self.child.wait().await {
            tracing::warn!(error = %err, "could not reap ffmpeg");
        }
        let stderr = (&mut self.stderr).await.unwrap_or_default();
        EncodeError::Ffmpeg(if stderr.is_empty() {
            "ffmpeg exited while receiving frames".into()
        } else {
            stderr
        })
    }
}

impl FrameSink for FfmpegSession {
    fn frame<'a>(&'a mut self, rgba: &'a [u8]) -> BoxFuture<'a, Result<(), EncodeError>> {
        Box::pin(async move {
            if rgba.len() != self.frame_bytes {
                return Err(EncodeError::FrameSize {
                    got: rgba.len(),
                    expected: self.frame_bytes,
                    width: self.size.0,
                    height: self.size.1,
                });
            }
            let Some(stdin) = self.stdin.as_mut() else {
                return Err(EncodeError::Ffmpeg("encoder already closed".into()));
            };
            match stdin.write_all(rgba).await {
                Ok(()) => Ok(()),
                // Broken pipe: ffmpeg died; report why.
                Err(_) => Err(self.failure().await),
            }
        })
    }
}

impl EncodeSession for FfmpegSession {
    fn finish(
        mut self: Box<Self>,
        audio: Option<PathBuf>,
    ) -> BoxFuture<'static, Result<u64, EncodeError>> {
        Box::pin(async move {
            if let Some(mut stdin) = self.stdin.take() {
                stdin.shutdown().await?;
            }
            let status = self.child.wait().await?;
            let stderr = (&mut self.stderr).await.unwrap_or_default();
            if !status.success() {
                return Err(EncodeError::Ffmpeg(stderr));
            }

            let output = Command::new(&self.program)
                .args(finish_args(&self.video, audio.as_deref(), &self.output))
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .output()
                .await
                .map_err(|source| EncodeError::Spawn {
                    program: self.program.clone(),
                    source,
                })?;
            if let Err(err) = tokio::fs::remove_file(&self.video).await {
                tracing::warn!(error = %err, "could not remove the intermediate video file");
            }
            if !output.status.success() {
                return Err(EncodeError::Ffmpeg(
                    String::from_utf8_lossy(&output.stderr).into_owned(),
                ));
            }
            Ok(tokio::fs::metadata(&self.output).await?.len())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(args: &[OsString]) -> String {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn video_args_pick_the_codec_and_rate_control() {
        let preset = ExportPreset {
            fps_numerator: 30000,
            fps_denominator: 1001,
            ..ExportPreset::default()
        };
        let nvenc = joined(&video_args(
            Codec::Nvenc,
            &preset,
            Path::new("/tmp/o.video.mp4"),
        ));
        assert!(
            nvenc
                .contains("-f rawvideo -pix_fmt rgba -s 1920x1080 -framerate 30000/1001 -i pipe:0"),
            "{nvenc}"
        );
        assert!(nvenc.contains("-c:v h264_nvenc -preset p5 -rc vbr"));
        assert!(nvenc.contains("-b:v 12000k -maxrate 18000k -bufsize 24000k -g 60"));
        assert!(nvenc.ends_with("-pix_fmt yuv420p -y /tmp/o.video.mp4"));

        let cpu = joined(&video_args(
            Codec::X264,
            &ExportPreset::default(),
            Path::new("o.mp4"),
        ));
        assert!(cpu.contains("-c:v libx264 -preset medium"));
        assert!(!cpu.contains("nvenc"));
    }

    #[test]
    fn finish_args_mux_audio_only_when_present() {
        let with_audio = joined(&finish_args(
            Path::new("v.mp4"),
            Some(Path::new("a.wav")),
            Path::new("o.mp4"),
        ));
        assert_eq!(
            with_audio,
            "-hide_banner -loglevel error -i v.mp4 -i a.wav -map 0:v:0 -map 1:a:0 -c:v copy -c:a aac -b:a 192k -shortest -movflags +faststart -y o.mp4"
        );
        let silent = joined(&finish_args(Path::new("v.mp4"), None, Path::new("o.mp4")));
        assert_eq!(
            silent,
            "-hide_banner -loglevel error -i v.mp4 -map 0:v:0 -c:v copy -movflags +faststart -y o.mp4"
        );
    }
}
