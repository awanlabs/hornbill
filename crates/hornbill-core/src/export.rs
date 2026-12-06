//! Server export: what to render, with which engine and encoder, and where it
//! is in its lifecycle.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::CoreError;

/// How the render worker turns a project into frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(
    feature = "sqlx",
    sqlx(type_name = "render_engine", rename_all = "lowercase")
)]
#[serde(rename_all = "lowercase")]
pub enum RenderEngine {
    /// Headless Chromium runs the editor's own exporter: output matches the
    /// browser export.
    #[default]
    Chrome,
    /// Rust compositor on wgpu, reading the document directly. Experimental;
    /// only renders documents it fully supports.
    Native,
    /// `Native` when it supports the document, otherwise `Chrome`.
    Auto,
}

/// How frames are encoded to H.264.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(
    feature = "sqlx",
    sqlx(type_name = "video_encoder", rename_all = "lowercase")
)]
#[serde(rename_all = "lowercase")]
pub enum VideoEncoder {
    /// NVENC when the worker has a working GPU encoder, otherwise CPU.
    #[default]
    Auto,
    /// NVIDIA hardware encoder (`h264_nvenc`).
    Nvenc,
    /// Software encoder (`libx264`).
    Cpu,
}

/// Where an export is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(
    feature = "sqlx",
    sqlx(type_name = "export_status", rename_all = "lowercase")
)]
#[serde(rename_all = "lowercase")]
pub enum ExportStatus {
    Queued,
    Rendering,
    Ready,
    Failed,
    Cancelled,
}

impl ExportStatus {
    /// Still queued or running (can be cancelled).
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Rendering)
    }
}

macro_rules! lowercase_enum_str {
    ($ty:ty { $($variant:ident => $text:literal),+ $(,)? }) => {
        impl $ty {
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }

        impl fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $ty {
            type Err = CoreError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value.trim().to_ascii_lowercase().as_str() {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(CoreError::InvalidValue {
                        what: stringify!($ty),
                        value: value.to_owned(),
                    }),
                }
            }
        }
    };
}

lowercase_enum_str!(RenderEngine { Chrome => "chrome", Native => "native", Auto => "auto" });
lowercase_enum_str!(VideoEncoder { Auto => "auto", Nvenc => "nvenc", Cpu => "cpu" });

/// Output settings for an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ExportPreset {
    /// Output width in pixels (even, 16..=7680).
    pub width: u32,
    /// Output height in pixels (even, 16..=7680).
    pub height: u32,
    /// Frames per second numerator (e.g. 30000 for 29.97).
    pub fps_numerator: u32,
    /// Frames per second denominator (e.g. 1001 for 29.97).
    pub fps_denominator: u32,
    /// Target video bitrate in kbit/s (500..=100000).
    pub video_bitrate_kbps: u32,
}

impl Default for ExportPreset {
    /// 1080p30, 12 Mbit/s.
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps_numerator: 30,
            fps_denominator: 1,
            video_bitrate_kbps: 12_000,
        }
    }
}

impl ExportPreset {
    /// Why this preset can't be rendered, if anything.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [("width", self.width), ("height", self.height)] {
            if !(16..=7680).contains(&value) || value % 2 != 0 {
                return Err(format!("{name} must be an even number between 16 and 7680"));
            }
        }
        if self.fps_numerator == 0 || self.fps_denominator == 0 {
            return Err("frame rate must be positive".into());
        }
        let fps = f64::from(self.fps_numerator) / f64::from(self.fps_denominator);
        if !(1.0..=120.0).contains(&fps) {
            return Err("frame rate must be between 1 and 120 fps".into());
        }
        if !(500..=100_000).contains(&self.video_bitrate_kbps) {
            return Err("video bitrate must be between 500 and 100000 kbit/s".into());
        }
        Ok(())
    }

    /// A preset for a project canvas: same size (made even, scaled down to
    /// fit 7680 px) and frame rate, bitrate scaled with pixels per second
    /// (about 12 Mbit/s for 1080p30).
    #[must_use]
    pub fn for_canvas(width: u32, height: u32, fps_numerator: u32, fps_denominator: u32) -> Self {
        let longest = width.max(height).max(1);
        let scale = if longest > 7680 {
            7680.0 / f64::from(longest)
        } else {
            1.0
        };
        let even = |value: u32| -> u32 {
            let scaled = (f64::from(value) * scale).floor();
            // Bounded to 16..=7680 above, so the cast can't truncate.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let scaled = scaled.clamp(16.0, 7680.0) as u32;
            scaled - scaled % 2
        };
        let (width, height) = (even(width), even(height));
        let (fps_numerator, fps_denominator) = if fps_numerator == 0 || fps_denominator == 0 {
            (30, 1)
        } else {
            (fps_numerator, fps_denominator)
        };
        let fps = (f64::from(fps_numerator) / f64::from(fps_denominator)).clamp(1.0, 120.0);
        let kbps = (f64::from(width) * f64::from(height) * fps * 0.19 / 1000.0).round();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let video_bitrate_kbps = (kbps.clamp(2_000.0, 60_000.0) as u32).div_ceil(500) * 500;
        Self {
            width,
            height,
            fps_numerator,
            fps_denominator,
            video_bitrate_kbps,
        }
    }

    /// Bytes in one RGBA frame at this size.
    #[must_use]
    pub fn rgba_frame_bytes(&self) -> usize {
        // Bounded by validate(): at most 7680 * 7680 * 4, well inside usize.
        (self.width as usize) * (self.height as usize) * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_round_trip_through_strings_and_json() {
        for engine in [
            RenderEngine::Chrome,
            RenderEngine::Native,
            RenderEngine::Auto,
        ] {
            assert_eq!(engine.as_str().parse::<RenderEngine>().unwrap(), engine);
            assert_eq!(serde_json::to_value(engine).unwrap(), engine.as_str());
        }
        assert_eq!(
            " NVENC ".parse::<VideoEncoder>().unwrap(),
            VideoEncoder::Nvenc
        );
        assert!("gpu".parse::<VideoEncoder>().is_err());
        assert_eq!(RenderEngine::default(), RenderEngine::Chrome);
        assert!(ExportStatus::Rendering.is_active());
        assert!(!ExportStatus::Ready.is_active());
    }

    #[test]
    fn presets_are_validated() {
        assert!(ExportPreset::default().validate().is_ok());
        let odd = ExportPreset {
            width: 1921,
            ..ExportPreset::default()
        };
        assert!(odd.validate().unwrap_err().contains("width"));
        let fast = ExportPreset {
            fps_numerator: 240,
            ..ExportPreset::default()
        };
        assert!(fast.validate().is_err());
        let ntsc = ExportPreset {
            fps_numerator: 30000,
            fps_denominator: 1001,
            ..ExportPreset::default()
        };
        assert!(ntsc.validate().is_ok());
        assert_eq!(ExportPreset::default().rgba_frame_bytes(), 1920 * 1080 * 4);
        let json = serde_json::to_value(ExportPreset::default()).unwrap();
        assert_eq!(json["videoBitrateKbps"], 12_000);
    }

    #[test]
    fn presets_follow_the_canvas() {
        let hd = ExportPreset::for_canvas(1920, 1080, 30, 1);
        assert_eq!(
            (hd.width, hd.height, hd.video_bitrate_kbps),
            (1920, 1080, 12_000)
        );
        let vertical = ExportPreset::for_canvas(1081, 1921, 30000, 1001);
        assert_eq!((vertical.width, vertical.height), (1080, 1920), "made even");
        assert_eq!(
            (vertical.fps_numerator, vertical.fps_denominator),
            (30000, 1001)
        );
        let huge = ExportPreset::for_canvas(15360, 8640, 60, 1);
        assert_eq!((huge.width, huge.height), (7680, 4320));
        assert_eq!(huge.video_bitrate_kbps, 60_000, "capped");
        assert!(ExportPreset::for_canvas(0, 0, 0, 0).validate().is_ok());
        for preset in [hd, vertical, huge] {
            assert!(preset.validate().is_ok(), "{preset:?}");
        }
    }
}
