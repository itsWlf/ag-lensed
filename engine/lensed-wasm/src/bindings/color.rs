//! The calls of core/color.js.
//! A working space crosses as its index in `rig::COLORSPACES`: 0 for rec709 and 1 for acescg.

use lensed_core::color::{self, WorkingSpace};
use wasm_bindgen::prelude::*;

fn space(code: u32) -> WorkingSpace {
    if code == 1 {
        WorkingSpace::Acescg
    } else {
        WorkingSpace::Rec709
    }
}

/// The constants core/color.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn color_constants() -> String {
    let rows: Vec<[f64; 4]> = color::CMF_ROWS.iter().enumerate().map(|(i, r)| [color::CMF_START + color::CMF_STEP * i as f64, r[0], r[1], r[2]]).collect();
    let primaries: serde_json::Map<String, serde_json::Value> = color::PRIMARIES.iter().map(|(name, p)| (name.to_string(), serde_json::json!(p))).collect();
    serde_json::json!({
        "CMF_START": color::CMF_START,
        "CMF_STEP": color::CMF_STEP,
        "CMF_ROWS": rows,
        "XYZ_TO_REC709": color::XYZ_TO_REC709,
        "REC709_LUMA": color::REC709_LUMA,
        "XYZ_TO_ACESCG": color::XYZ_TO_ACESCG,
        "ACESCG_LUMA": color::ACESCG_LUMA,
        "PRIMARIES": primaries,
    })
    .to_string()
}

/// The luminance weights of a working space.
#[wasm_bindgen]
pub fn color_luma(space_code: u32) -> Vec<f64> {
    space(space_code).luma().to_vec()
}

/// `count` wavelengths in nanometers over 400 to 700; count is 1 or more.
#[wasm_bindgen]
pub fn color_wavelength_samples(count: u32) -> Vec<f64> {
    color::wavelength_samples(count as usize)
}

/// [x, y, z] of the CIE 1931 2 degree observer at a wavelength in nanometers.
#[wasm_bindgen]
pub fn color_cmf(lambda_nm: f64) -> Vec<f64> {
    color::cmf(lambda_nm).to_vec()
}

/// The r, g, b weights of each wavelength, three numbers per wavelength; `lambdas` holds one wavelength or more.
#[wasm_bindgen]
pub fn color_spectral_rgb_weights(lambdas: &[f64], space_code: u32) -> Vec<f64> {
    color::spectral_rgb_weights(lambdas, space(space_code)).into_iter().flatten().collect()
}

/// One weight per wavelength that reproduces r, g, b in the working space.
#[wasm_bindgen]
pub fn color_rgb_to_spectrum_weights(r: f64, g: f64, b: f64, lambdas: &[f64], space_code: u32) -> Result<Vec<f64>, JsError> {
    color::rgb_to_spectrum_weights([r, g, b], lambdas, space(space_code))
        .ok_or_else(|| JsError::new("rgbToSpectrumWeights: singular basis for these wavelengths"))
}

/// The row major 3 by 3 matrix from the primaries `from` to the primaries `to`.
#[wasm_bindgen]
pub fn color_conversion_matrix(from: &str, to: &str) -> Result<Vec<f64>, JsError> {
    let names = || color::PRIMARIES.iter().map(|p| p.0).collect::<Vec<_>>().join(", ");
    match color::conversion_matrix(from, to) {
        Ok(m) => Ok(m.into_iter().flatten().collect()),
        Err(bad) => Err(JsError::new(&format!("conversionMatrix: primaries must be one of {}, got {bad}", names()))),
    }
}
