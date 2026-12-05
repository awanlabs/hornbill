//! ffmpeg / ffprobe argument lists. Pure: the same inputs always give the
//! same command, so these are unit-tested without running anything.

use std::ffi::OsString;
use std::path::Path;

/// Longest side of thumbnails, in pixels (height; width keeps aspect).
pub const THUMBNAIL_HEIGHT: u32 = 360;
/// Frames between keyframes in proxies: short and fixed so the editor can
/// seek/scrub without decoding long runs of frames.
pub const PROXY_GOP: u32 = 30;
/// Waveform analysis sample rate (mono).
pub const WAVEFORM_SAMPLE_RATE: u32 = 8000;

fn args(parts: &[&str]) -> Vec<OsString> {
    parts.iter().map(OsString::from).collect()
}

pub fn probe(input: &Path) -> Vec<OsString> {
    let mut out = args(&[
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ]);
    out.push(input.into());
    out
}

/// Where to grab a video poster frame: 1 s in, or 10 % for short clips.
/// `None` for images (no seeking).
#[must_use]
pub fn thumbnail_seek_seconds(duration_ms: Option<i64>) -> Option<f64> {
    #[allow(clippy::cast_precision_loss)]
    duration_ms.map(|ms| (ms as f64 / 1000.0 * 0.1).min(1.0))
}

pub fn thumbnail(input: &Path, output: &Path, seek_seconds: Option<f64>) -> Vec<OsString> {
    let mut out = args(&["-hide_banner", "-nostdin", "-y", "-v", "error"]);
    if let Some(seek) = seek_seconds {
        out.extend(args(&["-ss", &format!("{seek:.3}")]));
    }
    out.push("-i".into());
    out.push(input.into());
    out.extend(args(&[
        "-frames:v",
        "1",
        "-vf",
        &format!("scale=-2:'min({THUMBNAIL_HEIGHT},ih)'"),
        "-q:v",
        "4",
        "-f",
        "image2",
    ]));
    out.push(output.into());
    out
}

pub fn proxy(input: &Path, output: &Path, max_height: u32) -> Vec<OsString> {
    let mut out = args(&["-hide_banner", "-nostdin", "-y", "-v", "error", "-i"]);
    out.push(input.into());
    out.extend(args(&[
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
        "-vf",
        &format!("scale=-2:'min({max_height},ih)'"),
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "23",
        "-pix_fmt",
        "yuv420p",
        "-g",
        &PROXY_GOP.to_string(),
        "-keyint_min",
        &PROXY_GOP.to_string(),
        "-sc_threshold",
        "0",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        "-ac",
        "2",
        "-movflags",
        "+faststart",
        "-f",
        "mp4",
        "-progress",
        "pipe:1",
        "-nostats",
    ]));
    out.push(output.into());
    out
}

/// Decode the first audio stream to mono 16-bit PCM on stdout.
pub fn waveform(input: &Path) -> Vec<OsString> {
    let mut out = args(&["-hide_banner", "-nostdin", "-v", "error", "-i"]);
    out.push(input.into());
    out.extend(args(&[
        "-map",
        "0:a:0",
        "-vn",
        "-ac",
        "1",
        "-ar",
        &WAVEFORM_SAMPLE_RATE.to_string(),
        "-f",
        "s16le",
        "-acodec",
        "pcm_s16le",
        "pipe:1",
    ]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(args: &[OsString]) -> String {
        args.iter()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn thumbnail_seeks_for_video_not_images() {
        assert_eq!(thumbnail_seek_seconds(Some(60_000)), Some(1.0));
        assert_eq!(thumbnail_seek_seconds(Some(2_000)), Some(0.2));
        assert_eq!(thumbnail_seek_seconds(None), None);

        let video = joined(&thumbnail(
            Path::new("in.mp4"),
            Path::new("t.jpg"),
            Some(1.0),
        ));
        assert!(video.contains("-ss 1.000 -i in.mp4"), "{video}");
        let image = joined(&thumbnail(Path::new("in.jpg"), Path::new("t.jpg"), None));
        assert!(!image.contains("-ss"), "{image}");
        assert!(image.ends_with("-f image2 t.jpg"));
    }

    #[test]
    fn proxy_is_streamable_h264_with_short_gop() {
        let cmd = joined(&proxy(Path::new("in.mov"), Path::new("p.mp4"), 720));
        for expected in [
            "-i in.mov",
            "-map 0:a:0?",
            "scale=-2:'min(720,ih)'",
            "-c:v libx264",
            "-pix_fmt yuv420p",
            "-g 30 -keyint_min 30 -sc_threshold 0",
            "-movflags +faststart",
            "-progress pipe:1",
        ] {
            assert!(cmd.contains(expected), "missing {expected:?} in {cmd}");
        }
        assert!(cmd.ends_with("p.mp4"));
    }

    #[test]
    fn waveform_decodes_mono_pcm_to_stdout() {
        let cmd = joined(&waveform(Path::new("in.mp4")));
        assert!(cmd.contains("-ac 1 -ar 8000 -f s16le"), "{cmd}");
        assert!(cmd.ends_with("pipe:1"));
    }
}
