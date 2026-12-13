//! The calls of core/scene.js.

use lensed_core::scene;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::api;

/// The constants core/scene.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn scene_constants() -> String {
    json!({ "SCENE_VERSION": scene::SCENE_VERSION, "EMITTER_MODES": scene::EMITTER_MODES }).to_string()
}

/// The default manual emitter as JSON text.
#[wasm_bindgen]
pub fn scene_default_manual_emitter() -> String {
    scene::default_manual_emitter().to_string()
}

/// The default scene document as JSON text.
#[wasm_bindgen]
pub fn scene_default() -> String {
    scene::default_scene().to_string()
}

/// Validates a scene document given as JSON text and returns {ok, errors, warnings} as JSON text.
#[wasm_bindgen]
pub fn scene_validate(scene_json: &str) -> Result<String, JsError> {
    let value: serde_json::Value = serde_json::from_str(scene_json).map_err(|e| JsError::new(&format!("scene: invalid JSON: {e}")))?;
    let v = scene::validate_scene(&value);
    Ok(json!({ "ok": v.ok, "errors": v.errors, "warnings": v.warnings }).to_string())
}

/// Normalizes a scene document given as JSON text and returns JSON text: {scene, parts}, with parts what normalizeRig attaches to the lens of an inline rig, or null.
#[wasm_bindgen]
pub fn scene_normalize(scene_json: &str) -> Result<String, JsError> {
    api::normalize_scene_parts(scene_json).map_err(|e| JsError::new(&e))
}
