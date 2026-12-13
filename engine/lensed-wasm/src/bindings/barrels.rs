//! The calls of core/barrels.js.

use lensed_core::barrels;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

fn optional(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text).ok().filter(|v| !v.is_null())
}

/// The constants core/barrels.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn barrels_constants() -> String {
    let presets: serde_json::Map<String, Value> =
        barrels::barrel_presets().into_iter().map(|p| (p.name.to_string(), json!({ "label": p.label, "note": p.note, "values": p.values }))).collect();
    json!({ "BARREL_PRESET_FIELDS": barrels::BARREL_PRESET_FIELDS, "BARREL_PRESETS": presets }).to_string()
}

/// The name of the preset a barrel given as JSON text matches, "custom" when none does, or "off" for no barrel.
#[wasm_bindgen]
pub fn barrels_preset_of(barrel_json: &str) -> String {
    barrels::barrel_preset_of(optional(barrel_json).as_ref()).to_string()
}

/// The barrel given as JSON text with a preset's fields applied over it, as JSON text.
#[wasm_bindgen]
pub fn barrels_with_preset(barrel_json: &str, name: &str) -> Result<String, JsError> {
    barrels::with_barrel_preset(optional(barrel_json).as_ref(), name).map(|v| v.to_string()).map_err(|e| JsError::new(&e))
}
