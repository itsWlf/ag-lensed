//! The calls of core/coatings.js.
//! A layer material crosses as its place in `coatings::MATERIALS`.

use lensed_core::coatings::{self, MaterialFormula};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

/// The constants core/coatings.js exports, as JSON text, for the test that compares the two: the layer limit, the table reflectance limit, each material's formula in order, and the preset names with their layers.
#[wasm_bindgen]
pub fn coatings_constants() -> String {
    let materials: Vec<Value> = coatings::MATERIALS
        .iter()
        .map(|m| match m.formula {
            MaterialFormula::Sellmeier { constant, terms } => json!({ "name": m.name, "sellmeier": { "constant": constant, "terms": terms } }),
            MaterialFormula::Cauchy { terms } => json!({ "name": m.name, "cauchy": terms }),
        })
        .collect();
    let presets: Vec<Value> = coatings::COATING_PRESET_NAMES.iter().map(|name| json!({ "name": name, "layers": coatings::preset_layers(name) })).collect();
    json!({ "MAX_COATING_LAYERS": coatings::MAX_COATING_LAYERS, "MAX_TABLE_REFLECTANCE": coatings::MAX_TABLE_REFLECTANCE, "MATERIALS": materials, "COATING_PRESETS": presets }).to_string()
}

/// The index of the material at place `code` of MATERIALS at a wavelength in nanometers, NaN for a place past the end.
#[wasm_bindgen]
pub fn coatings_material_index(code: u32, lambda_nm: f64) -> f64 {
    coatings::MATERIALS.get(code as usize).and_then(|m| coatings::material_index(m.name, lambda_nm)).unwrap_or(f64::NAN)
}

/// The physical thickness in nanometers of `qwot` quarter waves of optical thickness at a wavelength in a layer of index n.
#[wasm_bindgen]
pub fn coatings_quarter_wave_nm(n: f64, lambda_nm: f64, qwot: f64) -> f64 {
    coatings::quarter_wave_nm(n, lambda_nm, qwot)
}

/// The layers of a coating preset as a JSON array, air side first.
#[wasm_bindgen]
pub fn coatings_preset_layers(name: &str) -> Result<String, JsError> {
    coatings::preset_layers(name).map(|layers| Value::Array(layers).to_string()).ok_or_else(|| JsError::new(&format!("coating: unknown preset \"{name}\"")))
}

/// The problems of a `surface.coating` value given as JSON text, as a JSON array of strings; the text "undefined" stands for a missing value.
#[wasm_bindgen]
pub fn coatings_errors(coating_json: &str) -> String {
    let value: Option<Value> = if coating_json == "undefined" { None } else { serde_json::from_str(coating_json).ok() };
    json!(coatings::coating_errors(value.as_ref())).to_string()
}

/// The equivalent quarter wave layer of a `{type: "table"}` coating at a wavelength on a substrate of index ns, as [index, thickness in nanometers].
#[wasm_bindgen]
pub fn coatings_table_layer(wavelengths_nm: &[f64], reflectance: &[f64], ns: f64, lambda_nm: f64) -> Vec<f64> {
    let layer = coatings::equivalent_layer(coatings::table_reflectance(wavelengths_nm, reflectance, lambda_nm), ns, lambda_nm);
    vec![layer.n.unwrap_or(f64::NAN), layer.thickness_nm]
}
