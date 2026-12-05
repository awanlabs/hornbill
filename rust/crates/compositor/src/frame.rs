use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::BlendMode;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameDescriptor {
    pub width: u32,
    pub height: u32,
    pub clear: CanvasClearDescriptor,
    pub items: Vec<FrameItemDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasClearDescriptor {
    pub color: [f32; 4],
}

// `rename_all` renames the variant tags (`layer`, `sceneEffect`);
// `rename_all_fields` is needed for the fields inside struct variants, which
// the editor sends in camelCase (`effectPassGroups`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FrameItemDescriptor {
    Layer(LayerDescriptor),
    SceneEffect {
        effect_pass_groups: Vec<Vec<EffectPassDescriptor>>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerDescriptor {
    pub texture_id: String,
    pub transform: QuadTransformDescriptor,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    #[serde(default)]
    pub effect_pass_groups: Vec<Vec<EffectPassDescriptor>>,
    pub mask: Option<LayerMaskDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuadTransformDescriptor {
    pub center_x: f32,
    pub center_y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation_degrees: f32,
    pub flip_x: bool,
    pub flip_y: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerMaskDescriptor {
    pub texture_id: String,
    pub feather: f32,
    pub inverted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectPassDescriptor {
    pub shader: String,
    pub uniforms: HashMap<String, EffectUniformValueDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EffectUniformValueDescriptor {
    Number(f32),
    Vector(Vec<f32>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasTextureDescriptor {
    pub id: String,
    pub width: u32,
    pub height: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape `web/src/services/renderer/compositor/frame-descriptor.ts`
    /// sends through `renderFrame`.
    #[test]
    fn deserializes_frame_items_as_sent_by_the_editor() {
        let json = serde_json::json!({
            "width": 1920,
            "height": 1080,
            "clear": { "color": [0.0, 0.0, 0.0, 1.0] },
            "items": [
                {
                    "type": "layer",
                    "textureId": "clip-1",
                    "transform": {
                        "centerX": 960.0, "centerY": 540.0, "width": 1920.0, "height": 1080.0,
                        "rotationDegrees": 0.0, "flipX": false, "flipY": false
                    },
                    "opacity": 1.0,
                    "blendMode": "normal",
                    "effectPassGroups": [],
                    "mask": null
                },
                {
                    "type": "sceneEffect",
                    "effectPassGroups": [[{ "shader": "blur", "uniforms": { "radius": 8.0 } }]]
                }
            ]
        });

        let frame: FrameDescriptor = serde_json::from_value(json).unwrap();
        assert_eq!(frame.items.len(), 2);
        let FrameItemDescriptor::SceneEffect { effect_pass_groups } = &frame.items[1] else {
            panic!("expected a scene effect");
        };
        assert_eq!(effect_pass_groups[0][0].shader, "blur");
    }

    #[test]
    fn serializes_scene_effects_in_camel_case() {
        let item = FrameItemDescriptor::SceneEffect {
            effect_pass_groups: vec![],
        };
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "type": "sceneEffect", "effectPassGroups": [] })
        );
    }
}
