//! The call of core/energy.js.

use lensed_core::energy;
use wasm_bindgen::prelude::*;

/// The gain of the direct path of drawn emitters, from whether the starburst and the glare are enabled and their gains, the glare's fraction, and its veil.
#[wasm_bindgen]
pub fn energy_drawn_primary_gain(
    starburst_enabled: bool,
    starburst_gain: f64,
    glare_enabled: bool,
    glare_gain: f64,
    glare_fraction: f64,
    glare_veil: f64,
) -> f64 {
    energy::primary_gain(starburst_enabled.then_some(starburst_gain), glare_enabled.then_some([glare_gain, glare_fraction, glare_veil]))
}
