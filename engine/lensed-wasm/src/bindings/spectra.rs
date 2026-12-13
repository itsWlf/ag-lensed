//! The calls of core/spectra.js.
//! A working space crosses as its index, as in the calls of core/color.js, and a spectrum as its preset name.

use lensed_core::color::WorkingSpace;
use lensed_core::spectra;
use serde_json::json;
use wasm_bindgen::prelude::*;

fn space(code: u32) -> WorkingSpace {
    if code == 1 {
        WorkingSpace::Acescg
    } else {
        WorkingSpace::Rec709
    }
}

fn unknown(of: &str, name: &str) -> JsError {
    JsError::new(&format!("{of}: unknown spectrum {name}"))
}

/// The constants core/spectra.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn spectra_constants() -> String {
    let mut data = serde_json::Map::new();
    for name in spectra::SPECTRUM_PRESETS {
        if let Some((table, lines)) = spectra::preset_data(name) {
            data.insert(name.to_string(), if table.is_empty() { json!({ "lines": lines }) } else { json!({ "table": table }) });
        }
    }
    json!({
        "SPECTRUM_PRESETS": spectra::SPECTRUM_PRESETS,
        "SPECTRUM_TABLE_START": spectra::SPECTRUM_TABLE_START,
        "SPECTRUM_TABLE_STEP": spectra::SPECTRUM_TABLE_STEP,
        "SPECTRUM_DATA": data,
    })
    .to_string()
}

/// The band of every sample in nanometers, two numbers per sample.
#[wasm_bindgen]
pub fn spectra_bands(lambdas: &[f64]) -> Vec<f64> {
    spectra::spectrum_bands(lambdas).into_iter().flatten().collect()
}

/// The mean relative power of a preset over each sample's band.
#[wasm_bindgen]
pub fn spectra_preset_band_power(name: &str, lambdas: &[f64]) -> Result<Vec<f64>, JsError> {
    spectra::preset_band_power(name, lambdas).ok_or_else(|| unknown("presetBandPower", name))
}

/// One weight per sample for an emitter of radiance r, g, b with a preset spectrum; `lambdas` holds one wavelength or more.
#[wasm_bindgen]
pub fn spectra_emitter_spectrum_weights(r: f64, g: f64, b: f64, name: &str, lambdas: &[f64], space_code: u32) -> Result<Vec<f64>, JsError> {
    spectra::emitter_spectrum_weights([r, g, b], Some(name), lambdas, space(space_code)).ok_or_else(|| unknown("presetBandPower", name))
}

/// The color of the one color layers of an emitter of radiance r, g, b with a preset spectrum, three numbers; `lambdas` holds one wavelength or more.
#[wasm_bindgen]
pub fn spectra_emitter_layer_color(r: f64, g: f64, b: f64, name: &str, lambdas: &[f64], space_code: u32) -> Result<Vec<f64>, JsError> {
    if spectra::preset_data(name).is_none() {
        return Err(unknown("presetBandPower", name));
    }
    Ok(spectra::emitter_layer_color([r, g, b], Some(name), lambdas, space(space_code)).to_vec())
}
