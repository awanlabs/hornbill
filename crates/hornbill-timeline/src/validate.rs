use std::collections::HashSet;
use std::fmt;

use serde::Serialize;
use thiserror::Error;
use time::MediaTime;

use crate::element::{AudioSourceType, TimelineElement};
use crate::{ProjectDocument, SUPPORTED_DOCUMENT_VERSION, TrackType};

/// One problem found in a document, with a JSON-pointer-like path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ValidationIssue {
    pub path: String,
    pub message: String,
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// A document that parsed but breaks the editor's invariants.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid project document ({} issue(s)): {}", .issues.len(), first_issue(.issues))]
pub struct InvalidDocument {
    pub issues: Vec<ValidationIssue>,
}

fn first_issue(issues: &[ValidationIssue]) -> String {
    issues.first().map(ToString::to_string).unwrap_or_default()
}

struct Issues(Vec<ValidationIssue>);

impl Issues {
    fn push(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.0.push(ValidationIssue {
            path: path.into(),
            message: message.into(),
        });
    }
}

impl ProjectDocument {
    /// Check the invariants the editor relies on. Returns every issue found,
    /// not just the first, so clients can show a useful error.
    pub fn validate(&self) -> Result<(), InvalidDocument> {
        let mut issues = Issues(Vec::new());

        if self.version > SUPPORTED_DOCUMENT_VERSION {
            issues.push(
                "/version",
                format!(
                    "document version {} is newer than this server supports ({SUPPORTED_DOCUMENT_VERSION}); upgrade the server",
                    self.version
                ),
            );
        }
        if self.metadata.duration < MediaTime::ZERO {
            issues.push("/metadata/duration", "must not be negative");
        }

        let settings = &self.settings;
        if settings.fps.numerator == 0 || settings.fps.denominator == 0 {
            issues.push(
                "/settings/fps",
                "numerator and denominator must be positive",
            );
        }
        if settings.canvas_size.width == 0 || settings.canvas_size.height == 0 {
            issues.push("/settings/canvasSize", "width and height must be positive");
        }

        if self.scenes.is_empty() {
            issues.push("/scenes", "a project needs at least one scene");
        }
        let main_scenes = self.scenes.iter().filter(|scene| scene.is_main).count();
        if !self.scenes.is_empty() && main_scenes != 1 {
            issues.push(
                "/scenes",
                format!("exactly one scene must be the main scene, found {main_scenes}"),
            );
        }
        if !self
            .scenes
            .iter()
            .any(|scene| scene.id == self.current_scene_id)
        {
            issues.push("/currentSceneId", "does not match any scene id");
        }

        let mut scene_ids = HashSet::new();
        for (scene_index, scene) in self.scenes.iter().enumerate() {
            let scene_path = format!("/scenes/{scene_index}");
            if !scene_ids.insert(scene.id.as_str()) {
                issues.push(format!("{scene_path}/id"), "duplicate scene id");
            }
            if scene.tracks.main.kind != TrackType::Video {
                issues.push(
                    format!("{scene_path}/tracks/main/type"),
                    "the main track must be a video track",
                );
            }

            let mut track_ids = HashSet::new();
            let mut element_ids = HashSet::new();
            let tracks = std::iter::once(("main".to_owned(), &scene.tracks.main))
                .chain(
                    scene
                        .tracks
                        .overlay
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (format!("overlay/{i}"), t)),
                )
                .chain(
                    scene
                        .tracks
                        .audio
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (format!("audio/{i}"), t)),
                );
            for (track_key, track) in tracks {
                let track_path = format!("{scene_path}/tracks/{track_key}");
                if !track_ids.insert(track.id.as_str()) {
                    issues.push(format!("{track_path}/id"), "duplicate track id");
                }
                for (element_index, element) in track.elements.iter().enumerate() {
                    let element_path = format!("{track_path}/elements/{element_index}");
                    if !track.kind.accepts(element) {
                        issues.push(
                            format!("{element_path}/type"),
                            format!(
                                "a {} element cannot be placed on a {:?} track",
                                element.type_name(),
                                track.kind
                            ),
                        );
                    }
                    if !element_ids.insert(element.base().id.as_str()) {
                        issues.push(
                            format!("{element_path}/id"),
                            "duplicate element id in scene",
                        );
                    }
                    validate_element(element, &element_path, &mut issues);
                }
            }
        }

        if issues.0.is_empty() {
            Ok(())
        } else {
            Err(InvalidDocument { issues: issues.0 })
        }
    }
}

fn validate_element(element: &TimelineElement, path: &str, issues: &mut Issues) {
    let base = element.base();
    if base.duration < MediaTime::ZERO {
        issues.push(format!("{path}/duration"), "must not be negative");
    }
    if base.start_time < MediaTime::ZERO {
        issues.push(format!("{path}/startTime"), "must not be negative");
    }
    if base.trim_start < MediaTime::ZERO || base.trim_end < MediaTime::ZERO {
        issues.push(format!("{path}/trimStart"), "trims must not be negative");
    }
    match element {
        TimelineElement::Audio(audio) => match audio.source_type {
            AudioSourceType::Upload if audio.media_id.is_none() => {
                issues.push(
                    format!("{path}/mediaId"),
                    "required when sourceType is \"upload\"",
                );
            }
            AudioSourceType::Library if audio.source_url.is_none() => {
                issues.push(
                    format!("{path}/sourceUrl"),
                    "required when sourceType is \"library\"",
                );
            }
            _ => {}
        },
        TimelineElement::Video(video) => {
            if let Some(retime) = &video.retime
                && !(retime.rate.is_finite() && retime.rate > 0.0)
            {
                issues.push(format!("{path}/retime/rate"), "must be a positive number");
            }
        }
        _ => {}
    }
}
