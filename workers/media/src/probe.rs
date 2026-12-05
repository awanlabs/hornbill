//! Turning `ffprobe -print_format json -show_format -show_streams` output
//! into the facts the editor needs. Pure: no I/O.

use hornbill_core::AssetKind;
use serde::Deserialize;
use thiserror::Error;

/// What ffprobe told us about a file, normalised for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaInfo {
    pub duration_ms: Option<i64>,
    /// Display size: already swapped for portrait (rotated) video.
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// Frame rate as a reduced fraction.
    pub fps: Option<(i32, i32)>,
    /// Main stream codec: video codec, or the audio codec for audio assets.
    pub codec: Option<String>,
    pub has_audio: bool,
    pub has_video: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProbeError {
    #[error("ffprobe output is not valid JSON: {0}")]
    InvalidJson(String),
    #[error("no usable {0} stream found")]
    NoUsableStream(&'static str),
}

#[derive(Debug, Deserialize)]
struct Output {
    #[serde(default)]
    streams: Vec<Stream>,
    format: Option<Format>,
}

#[derive(Debug, Deserialize)]
struct Format {
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Stream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<i32>,
    height: Option<i32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    duration: Option<String>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    side_data_list: Vec<SideData>,
    #[serde(default)]
    tags: Tags,
}

#[derive(Debug, Default, Deserialize)]
struct Disposition {
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Debug, Deserialize)]
struct SideData {
    rotation: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
struct Tags {
    rotate: Option<String>,
}

impl Stream {
    fn is(&self, kind: &str) -> bool {
        self.codec_type.as_deref() == Some(kind)
    }

    /// Real video, not album art embedded in an audio file.
    fn is_video(&self) -> bool {
        self.is("video") && self.disposition.attached_pic == 0
    }

    /// Rotation in degrees from the display matrix (newer ffmpeg) or the
    /// legacy `rotate` tag.
    fn rotation(&self) -> i64 {
        let degrees = self
            .side_data_list
            .iter()
            .find_map(|side| side.rotation)
            .or_else(|| self.tags.rotate.as_deref().and_then(|r| r.parse().ok()))
            .unwrap_or(0.0);
        #[allow(clippy::cast_possible_truncation)]
        let degrees = degrees.round() as i64;
        degrees.rem_euclid(360)
    }
}

/// Interpret ffprobe JSON for an asset of `kind`.
pub fn parse(json: &str, kind: AssetKind) -> Result<MediaInfo, ProbeError> {
    let output: Output =
        serde_json::from_str(json).map_err(|err| ProbeError::InvalidJson(err.to_string()))?;
    let video = output.streams.iter().find(|s| s.is_video());
    let audio = output.streams.iter().find(|s| s.is("audio"));

    match kind {
        AssetKind::Video if video.is_none() => return Err(ProbeError::NoUsableStream("video")),
        AssetKind::Image if video.is_none() => return Err(ProbeError::NoUsableStream("image")),
        AssetKind::Audio if audio.is_none() => return Err(ProbeError::NoUsableStream("audio")),
        _ => {}
    }

    let (width, height) = match (kind, video) {
        (AssetKind::Video | AssetKind::Image, Some(stream)) => {
            let (w, h) = (stream.width, stream.height);
            if matches!(stream.rotation(), 90 | 270) {
                (h, w)
            } else {
                (w, h)
            }
        }
        _ => (None, None),
    };

    // Images report a nominal duration/frame rate (one frame at 25 fps): ignore.
    let (duration_ms, fps) = match kind {
        AssetKind::Image => (None, None),
        AssetKind::Video => (
            duration_ms(&output, video),
            video.and_then(|s| {
                s.avg_frame_rate
                    .as_deref()
                    .and_then(parse_rate)
                    .or_else(|| s.r_frame_rate.as_deref().and_then(parse_rate))
            }),
        ),
        AssetKind::Audio => (duration_ms(&output, audio), None),
    };

    let codec = match kind {
        AssetKind::Audio => audio,
        AssetKind::Video | AssetKind::Image => video,
    }
    .and_then(|s| s.codec_name.clone());

    Ok(MediaInfo {
        duration_ms,
        width,
        height,
        fps,
        codec,
        has_audio: audio.is_some(),
        has_video: kind != AssetKind::Audio && video.is_some(),
    })
}

/// Container duration, falling back to the main stream's.
fn duration_ms(output: &Output, stream: Option<&Stream>) -> Option<i64> {
    let seconds = output
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .or_else(|| stream.and_then(|s| s.duration.as_deref()))
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)?;
    #[allow(clippy::cast_possible_truncation)]
    Some((seconds * 1000.0).round() as i64)
}

/// `"30000/1001"` → `(30000, 1001)`, reduced. `"0/0"` and malformed → `None`.
fn parse_rate(rate: &str) -> Option<(i32, i32)> {
    let (num, den) = rate.split_once('/')?;
    let (num, den): (i32, i32) = (num.trim().parse().ok()?, den.trim().parse().ok()?);
    if num <= 0 || den <= 0 {
        return None;
    }
    let divisor = gcd(num, den);
    Some((num / divisor, den / divisor))
}

const fn gcd(mut a: i32, mut b: i32) -> i32 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/ffprobe/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn landscape_video_with_audio() {
        let info = parse(&fixture("landscape"), AssetKind::Video).unwrap();
        assert_eq!(
            info,
            MediaInfo {
                duration_ms: Some(2000),
                width: Some(1920),
                height: Some(1080),
                fps: Some((30000, 1001)),
                codec: Some("h264".into()),
                has_audio: true,
                has_video: true,
            }
        );
    }

    #[test]
    fn rotated_phone_video_reports_portrait_size() {
        let info = parse(&fixture("portrait_rotated"), AssetKind::Video).unwrap();
        assert_eq!((info.width, info.height), (Some(1080), Some(1920)));
        assert_eq!(info.fps, Some((30, 1)));
    }

    #[test]
    fn image_has_size_but_no_duration_or_fps() {
        let info = parse(&fixture("photo"), AssetKind::Image).unwrap();
        assert_eq!((info.width, info.height), (Some(1280), Some(720)));
        assert_eq!((info.duration_ms, info.fps), (None, None));
        assert_eq!(info.codec.as_deref(), Some("mjpeg"));
        assert!(!info.has_audio);
    }

    #[test]
    fn audio_with_cover_art_is_audio_only() {
        let info = parse(&fixture("song"), AssetKind::Audio).unwrap();
        assert_eq!(info.duration_ms, Some(3000));
        assert_eq!(info.codec.as_deref(), Some("mp3"));
        assert!(info.has_audio);
        assert!(!info.has_video, "attached cover art is not a video stream");
        assert_eq!((info.width, info.height, info.fps), (None, None, None));
    }

    #[test]
    fn rejects_garbage_and_files_without_the_expected_stream() {
        assert!(matches!(
            parse("not json", AssetKind::Video),
            Err(ProbeError::InvalidJson(_))
        ));
        // A video upload whose file only contains audio is not a usable video.
        assert_eq!(
            parse(&fixture("song"), AssetKind::Video),
            Err(ProbeError::NoUsableStream("video"))
        );
        assert_eq!(
            parse(&fixture("photo"), AssetKind::Audio),
            Err(ProbeError::NoUsableStream("audio"))
        );
    }

    #[test]
    fn frame_rate_parsing() {
        assert_eq!(parse_rate("30000/1001"), Some((30000, 1001)));
        assert_eq!(parse_rate("60/2"), Some((30, 1)), "reduced");
        assert_eq!(parse_rate("0/0"), None);
        assert_eq!(parse_rate("25"), None);
    }
}
