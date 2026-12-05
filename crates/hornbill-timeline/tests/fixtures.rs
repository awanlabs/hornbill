//! Round-trip tests against editor-shaped documents.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use hornbill_timeline::{
    AudioSourceType, Background, ProjectDocument, SUPPORTED_DOCUMENT_VERSION, TimelineElement,
    TrackType,
};
use serde_json::Value;

const V31: &str = include_str!("fixtures/project-v31.json");

fn fixture() -> (Value, ProjectDocument) {
    let raw: Value = serde_json::from_str(V31).expect("fixture is valid JSON");
    let doc: ProjectDocument = serde_json::from_value(raw.clone()).expect("fixture parses");
    (raw, doc)
}

/// Compare JSON with numbers normalised to f64: the editor writes `1` and
/// `1.0` interchangeably (JavaScript has one number type).
fn normalise(value: &Value) -> Value {
    match value {
        Value::Number(n) => n
            .as_f64()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| value.clone(), Value::Number),
        Value::Array(items) => Value::Array(items.iter().map(normalise).collect()),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), normalise(v))).collect())
        }
        _ => value.clone(),
    }
}

#[test]
fn v31_fixture_round_trips_losslessly() {
    let (raw, doc) = fixture();
    let written = serde_json::to_value(&doc).unwrap();
    assert_eq!(normalise(&written), normalise(&raw));
}

#[test]
fn v31_fixture_is_valid() {
    let (_, doc) = fixture();
    doc.validate().unwrap();
    assert_eq!(doc.version, SUPPORTED_DOCUMENT_VERSION);
}

#[test]
fn parses_the_structure_the_server_relies_on() {
    let (_, doc) = fixture();
    let scene = doc.main_scene().unwrap();
    assert_eq!(scene.tracks.main.kind, TrackType::Video);
    assert_eq!(scene.tracks().count(), 5);

    let media_ids: Vec<_> = scene
        .tracks()
        .flat_map(|track| &track.elements)
        .filter_map(TimelineElement::media_id)
        .collect();
    assert_eq!(media_ids, ["media-beach", "media-sunset", "media-voice"]);

    let TimelineElement::Audio(music) = &scene.tracks.audio[0].elements[1] else {
        panic!("expected audio element");
    };
    assert_eq!(music.source_type, AudioSourceType::Library);
    assert!(matches!(doc.settings.background, Background::Color { .. }));
    assert_eq!(
        doc.settings.last_custom_canvas_size,
        Some(None),
        "explicit null is kept"
    );
    assert_eq!(
        doc.settings.original_canvas_size, None,
        "absent stays absent"
    );
    assert!(doc.extra.contains_key("futureEditorField"));
}

fn with(mutate: impl FnOnce(&mut Value)) -> ProjectDocument {
    let mut raw: Value = serde_json::from_str(V31).unwrap();
    mutate(&mut raw);
    serde_json::from_value(raw).unwrap()
}

fn issue_paths(doc: &ProjectDocument) -> Vec<String> {
    doc.validate()
        .unwrap_err()
        .issues
        .into_iter()
        .map(|issue| issue.path)
        .collect()
}

#[test]
fn rejects_documents_from_newer_editors() {
    let doc = with(|raw| raw["version"] = (SUPPORTED_DOCUMENT_VERSION + 1).into());
    assert_eq!(issue_paths(&doc), ["/version"]);
}

#[test]
fn rejects_elements_on_the_wrong_track_type() {
    let doc = with(|raw| {
        let text = raw["scenes"][0]["tracks"]["overlay"][0]["elements"][0].clone();
        raw["scenes"][0]["tracks"]["main"]["elements"]
            .as_array_mut()
            .unwrap()
            .push(text);
    });
    let paths = issue_paths(&doc);
    assert!(
        paths.contains(&"/scenes/0/tracks/main/elements/2/type".to_owned()),
        "{paths:?}"
    );
    // Main is checked first, so the duplicate is reported at the overlay copy.
    assert!(
        paths.contains(&"/scenes/0/tracks/overlay/0/elements/0/id".to_owned()),
        "duplicate id: {paths:?}"
    );
}

#[test]
fn rejects_dangling_current_scene_and_bad_audio_source() {
    let doc = with(|raw| {
        raw["currentSceneId"] = "missing".into();
        let voice = &mut raw["scenes"][0]["tracks"]["audio"][0]["elements"][0];
        voice.as_object_mut().unwrap().remove("mediaId");
    });
    assert_eq!(
        issue_paths(&doc),
        [
            "/currentSceneId",
            "/scenes/0/tracks/audio/0/elements/0/mediaId"
        ]
    );
}

#[test]
fn malformed_documents_fail_to_parse() {
    let mut raw: Value = serde_json::from_str(V31).unwrap();
    raw["scenes"][0]["tracks"]["main"]["elements"][0]["type"] = "hologram".into();
    assert!(serde_json::from_value::<ProjectDocument>(raw).is_err());
}
