//! The calls of core/prescription.js.

use lensed_core::lens::Surface;
use lensed_core::prescription;
use wasm_bindgen::prelude::*;

fn surfaces_json(surfaces: Vec<Surface>) -> Result<String, JsError> {
    serde_json::to_string(&surfaces).map_err(|e| JsError::new(&e.to_string()))
}

/// The constants core/prescription.js exports that the Rust core holds, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn prescription_constants() -> String {
    serde_json::json!({ "PBRT_DEFAULT_ABBE": prescription::PBRT_DEFAULT_ABBE, "PBRT_FLAT_RADIUS": prescription::PBRT_FLAT_RADIUS }).to_string()
}

/// Parses a pbrt lens file into rig surfaces, as a JSON array.
#[wasm_bindgen]
pub fn prescription_from_pbrt(text: &str) -> Result<String, JsError> {
    surfaces_json(prescription::surfaces_from_pbrt(text).map_err(|e| JsError::new(&e))?)
}

/// Writes rig surfaces given as a JSON array as a pbrt lens file.
#[wasm_bindgen]
pub fn prescription_to_pbrt(surfaces_json: &str) -> Result<String, JsError> {
    let surfaces: Vec<Surface> = serde_json::from_str(surfaces_json).map_err(|e| JsError::new(&format!("pbrt lens: surfaces: {e}")))?;
    prescription::surfaces_to_pbrt(&surfaces).map_err(|e| JsError::new(&e))
}

/// Parses the surface table of a Zemax .zmx file, decoded to a string, into rig surfaces, as a JSON array.
#[wasm_bindgen]
pub fn prescription_from_zemax_text(text: &str) -> Result<String, JsError> {
    surfaces_json(prescription::surfaces_from_zemax_text(text).map_err(|e| JsError::new(&e))?)
}
