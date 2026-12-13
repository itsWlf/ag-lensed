//! The calls of core/glass.js.
//! A glass crosses as a kind and up to six numbers: 0 air, 1 Sellmeier coefficients [B1, B2, B3, C1, C2, C3], 2 an index n with no dispersion, 3 an index n and an Abbe number v.
//! core/glass.js reads a catalog name into its Sellmeier coefficients before it calls.

use lensed_core::glass::{self, Glass};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

#[allow(clippy::too_many_arguments)]
fn glass_of(kind: u32, c0: f64, c1: f64, c2: f64, c3: f64, c4: f64, c5: f64) -> Glass {
    match kind {
        1 => Glass::Sellmeier { sellmeier: [c0, c1, c2, c3, c4, c5], extra: Default::default() },
        2 => Glass::index(c0, None),
        3 => Glass::index(c0, Some(c1)),
        _ => Glass::air(),
    }
}

/// The constants core/glass.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn glass_constants() -> String {
    let catalog: serde_json::Map<String, Value> =
        glass::CATALOG.iter().map(|g| (g.name.to_string(), json!({ "sellmeier": g.sellmeier, "nd": g.nd, "vd": g.vd }))).collect();
    json!({ "CATALOG": catalog, "LINES": { "d": glass::LINE_D, "F": glass::LINE_F, "C": glass::LINE_C } }).to_string()
}

/// The Sellmeier index for coefficients B1, B2, B3, C1, C2, C3 at a wavelength in nanometers.
#[wasm_bindgen]
pub fn glass_sellmeier_index(b1: f64, b2: f64, b3: f64, c1: f64, c2: f64, c3: f64, lambda_nm: f64) -> f64 {
    glass::sellmeier_index(&[b1, b2, b3, c1, c2, c3], lambda_nm)
}

/// The two Cauchy coefficients [A, B] for index n at 587.6 nm and Abbe number v.
#[wasm_bindgen]
pub fn glass_cauchy_coefficients(n: f64, v: f64) -> Vec<f64> {
    glass::cauchy_coefficients(n, v).to_vec()
}

/// The refractive index of a glass at a wavelength in nanometers.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn glass_index_at(kind: u32, c0: f64, c1: f64, c2: f64, c3: f64, c4: f64, c5: f64, lambda_nm: f64) -> f64 {
    // A glass built from numbers names no catalog glass, so index_at cannot fail.
    glass::index_at(&glass_of(kind, c0, c1, c2, c3, c4, c5), lambda_nm).unwrap_or(f64::NAN)
}

/// [nd, vd] of a glass at the catalog d, F, and C lines.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn glass_nd_vd(kind: u32, c0: f64, c1: f64, c2: f64, c3: f64, c4: f64, c5: f64) -> Vec<f64> {
    let (nd, vd) = glass::nd_vd(&glass_of(kind, c0, c1, c2, c3, c4, c5)).unwrap_or((f64::NAN, f64::NAN));
    vec![nd, vd]
}

/// The problems of a `surface.glass` value given as JSON text, as a JSON array of strings; the text "undefined" stands for a missing value.
#[wasm_bindgen]
pub fn glass_errors(glass_json: &str) -> String {
    let value: Option<Value> = if glass_json == "undefined" { None } else { serde_json::from_str(glass_json).ok() };
    json!(glass::glass_errors(value.as_ref())).to_string()
}
