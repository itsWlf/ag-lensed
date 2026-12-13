//! The call of core/usdcamera.js.

use lensed_core::usdcamera;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

/// The constants core/usdcamera.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn usdcamera_constants() -> String {
    json!({ "FOCAL_MISMATCH_TOLERANCE": usdcamera::FOCAL_MISMATCH_TOLERANCE, "CONSTANT_TOLERANCE": usdcamera::CONSTANT_TOLERANCE }).to_string()
}

/// The report of a camera's samples given as a JSON array against a lens focal length in millimeters, as JSON text.
#[wasm_bindgen]
pub fn usdcamera_lens_report(samples_json: &str, lens_efl_mm: f64, scene_unit_to_mm: f64) -> String {
    let samples: Value = serde_json::from_str(samples_json).unwrap_or(Value::Null);
    usdcamera::camera_lens_report(&samples, lens_efl_mm, scene_unit_to_mm).to_string()
}
