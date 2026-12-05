use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::{FrameRate, MediaTime};

use crate::element::TimelineElement;
use crate::serde_helpers::double_option;

/// Unknown keys preserved verbatim so saves never drop data written by a
/// newer editor.
pub type Extra = BTreeMap<String, Value>;

/// A saved editor project. Mirrors `SerializedProject` in the web editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProjectDocument {
    pub metadata: ProjectMetadata,
    pub scenes: Vec<Scene>,
    pub current_scene_id: String,
    pub settings: ProjectSettings,
    /// Editor document version (see `SUPPORTED_DOCUMENT_VERSION`).
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_view_state: Option<TimelineViewState>,
    #[serde(flatten)]
    #[cfg_attr(feature = "openapi", schema(ignore))]
    pub extra: Extra,
}

impl ProjectDocument {
    /// The scene marked `isMain`, if exactly one exists.
    #[must_use]
    pub fn main_scene(&self) -> Option<&Scene> {
        let mut mains = self.scenes.iter().filter(|scene| scene.is_main);
        match (mains.next(), mains.next()) {
            (Some(scene), None) => Some(scene),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProjectMetadata {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    #[cfg_attr(feature = "openapi", schema(value_type = i64))]
    pub duration: MediaTime,
    /// ISO-8601 timestamp, kept as written by the editor.
    pub created_at: String,
    /// ISO-8601 timestamp, kept as written by the editor.
    pub updated_at: String,
    #[serde(flatten)]
    #[cfg_attr(feature = "openapi", schema(ignore))]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ProjectSettings {
    #[cfg_attr(feature = "openapi", schema(value_type = crate::schema::FrameRateSchema))]
    pub fps: FrameRate,
    pub canvas_size: CanvasSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas_size_mode: Option<CanvasSizeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<CanvasSize>, nullable))]
    pub last_custom_canvas_size: Option<Option<CanvasSize>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<CanvasSize>, nullable))]
    pub original_canvas_size: Option<Option<CanvasSize>>,
    pub background: Background,
    #[serde(flatten)]
    #[cfg_attr(feature = "openapi", schema(ignore))]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CanvasSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum CanvasSizeMode {
    Preset,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Background {
    Color {
        color: String,
    },
    Blur {
        #[serde(rename = "blurIntensity")]
        blur_intensity: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct TimelineViewState {
    pub zoom_level: f64,
    pub scroll_left: f64,
    #[cfg_attr(feature = "openapi", schema(value_type = i64))]
    pub playhead_time: MediaTime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub is_main: bool,
    pub tracks: SceneTracks,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(flatten)]
    #[cfg_attr(feature = "openapi", schema(ignore))]
    pub extra: Extra,
}

impl Scene {
    /// Every track in the scene: main first, then overlays, then audio.
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        std::iter::once(&self.tracks.main)
            .chain(self.tracks.overlay.iter())
            .chain(self.tracks.audio.iter())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SceneTracks {
    pub overlay: Vec<Track>,
    pub main: Track,
    pub audio: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Bookmark {
    #[cfg_attr(feature = "openapi", schema(value_type = i64))]
    pub time: MediaTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<i64>))]
    pub duration: Option<MediaTime>,
}

/// A timeline track.
///
/// The editor models tracks as a TypeScript union keyed by `type`; here it is
/// one struct plus [`TrackType`], and [`ProjectDocument::validate`] enforces
/// which element types each track type may hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Track {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: TrackType,
    pub elements: Vec<TimelineElement>,
    /// Present on video and audio tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// Present on visual tracks (everything except audio).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(flatten)]
    #[cfg_attr(feature = "openapi", schema(ignore))]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum TrackType {
    Video,
    Text,
    Audio,
    Graphic,
    Effect,
}

impl TrackType {
    /// Whether an element can live on a track of this type. Mirrors the
    /// `elements` unions on the editor's track types.
    #[must_use]
    pub fn accepts(self, element: &TimelineElement) -> bool {
        use TimelineElement as E;
        matches!(
            (self, element),
            (Self::Video, E::Video(_) | E::Image(_))
                | (Self::Text, E::Text(_))
                | (Self::Audio, E::Audio(_))
                | (Self::Graphic, E::Sticker(_) | E::Graphic(_))
                | (Self::Effect, E::Effect(_))
        )
    }
}
