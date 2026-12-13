//! The calls of core/contaminationpresets.js.

use lensed_core::contamination_presets as presets;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

fn optional(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text).ok().filter(|v| !v.is_null())
}

/// The constants core/contaminationpresets.js exports, as JSON text: the fields a preset sets and, per preset, its label, note, and values.
#[wasm_bindgen]
pub fn contaminationpresets_constants() -> String {
    let fields: serde_json::Map<String, Value> = presets::CONTAMINATION_PRESET_FIELDS.iter().map(|(k, f)| (k.to_string(), json!(f))).collect();
    let list: serde_json::Map<String, Value> =
        presets::contamination_presets().iter().map(|p| (p.name.to_string(), json!({ "label": p.label, "note": p.note, "values": p.values }))).collect();
    json!({ "CONTAMINATION_PRESET_FIELDS": fields, "CONTAMINATION_PRESETS": list }).to_string()
}

/// The name of the preset a contamination section given as JSON text matches, "clean" when every component is off, or "custom".
#[wasm_bindgen]
pub fn contaminationpresets_preset_of(contamination_json: &str) -> String {
    presets::contamination_preset_of(optional(contamination_json).as_ref()).to_string()
}

/// The contamination section given as JSON text with a preset's fields set on both elements, as JSON text.
#[wasm_bindgen]
pub fn contaminationpresets_with_preset(contamination_json: &str, name: &str) -> Result<String, JsError> {
    presets::with_contamination_preset(optional(contamination_json).as_ref(), name).map(|v| v.to_string()).map_err(|e| JsError::new(&e))
}
