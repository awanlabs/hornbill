//! The Hornbill project document: the timeline JSON the editor saves.
//!
//! This is the single source of truth for the document shape outside the
//! browser. The server validates and stores it; TypeScript and Dart types are
//! generated from it through the OpenAPI spec (`openapi` feature).
//!
//! The shape mirrors the web editor's `SerializedProject`
//! (`web/src/services/storage/types.ts`), currently document version
//! [`SUPPORTED_DOCUMENT_VERSION`]. Time values reuse [`time::MediaTime`] and
//! [`time::FrameRate`] from the compositor crates, so the WASM editor, the
//! server and the native renderer agree on units (integer ticks).
//!
//! Two rules keep saves lossless while web and server evolve separately:
//! - Fields the server does not need to understand (animations, masks) stay
//!   opaque JSON.
//! - Unknown keys are kept in `extra` and written back unchanged.

mod document;
mod element;
mod serde_helpers;
mod validate;

pub use document::{
    Background, Bookmark, CanvasSize, CanvasSizeMode, Extra, ProjectDocument, ProjectMetadata,
    ProjectSettings, Scene, SceneTracks, TimelineViewState, Track, TrackType,
};
pub use element::{
    AudioElement, AudioSourceType, Effect, EffectElement, ElementBase, GraphicElement,
    ImageElement, ParamValue, ParamValues, RetimeConfig, StickerElement, TextElement,
    TimelineElement, VideoElement,
};
pub use time::{FrameRate, MediaTime};
pub use validate::{InvalidDocument, ValidationIssue};

/// The newest editor document version this build understands. Documents with
/// a higher version come from a newer client and are rejected rather than
/// silently truncated.
pub const SUPPORTED_DOCUMENT_VERSION: u32 = 31;

#[cfg(feature = "openapi")]
pub mod schema {
    //! OpenAPI schema stand-ins for types defined in foreign crates.

    /// Schema for [`time::FrameRate`].
    #[derive(Debug, utoipa::ToSchema)]
    #[schema(as = FrameRate)]
    pub struct FrameRateSchema {
        pub numerator: u32,
        pub denominator: u32,
    }
}
