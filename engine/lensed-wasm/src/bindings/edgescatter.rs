//! The calls of core/edgescatter.js.
//! A rig crosses as JSON text and is normalized here, emitters as JSON text, and points and samples as flat numbers.

use lensed_core::edgescatter::{self, Landed};
use lensed_core::rig::Rig;
use lensed_core::sources::Emitter;
use serde_json::json;
use wasm_bindgen::prelude::*;

/// The constants core/edgescatter.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn edgescatter_constants() -> String {
    json!({
        "SAMPLE_STRIDE": edgescatter::SAMPLE_STRIDE,
        "SAMPLE_STRIDE_ALT": edgescatter::SAMPLE_STRIDE_ALT,
        "WALL_INSET": edgescatter::WALL_INSET,
        "DIFFERENTIAL_STEP": edgescatter::DIFFERENTIAL_STEP,
        "SPLAT_CUT_SIGMA": edgescatter::SPLAT_CUT_SIGMA,
        "INKED_REFLECTANCE": edgescatter::INKED_REFLECTANCE,
        "ANODIZED_REFLECTANCE": edgescatter::ANODIZED_REFLECTANCE,
    })
    .to_string()
}

/// The diffuse internal reflectance of a smooth interface between a medium of index n and air (`groundReflectance`).
#[wasm_bindgen]
pub fn edgescatter_ground_reflectance(n: f64) -> f64 {
    edgescatter::ground_reflectance(n)
}

/// The hemispherical reflectance of a finish for light in a medium of index n (`finishReflectance`).
#[wasm_bindgen]
pub fn edgescatter_finish_reflectance(finish: &str, n: f64) -> f64 {
    edgescatter::finish_reflectance(finish, n)
}

/// The k-th of m cosine weighted directions about a unit normal, rotated by `turn` radians (`lambertDirection`).
#[wasm_bindgen]
pub fn edgescatter_lambert_direction(nx: f64, ny: f64, nz: f64, k: usize, m: usize, turn: f64) -> Vec<f64> {
    edgescatter::lambert_direction(&[nx, ny, nz], k, m, turn).to_vec()
}

/// The edge scatter splats of a rig for a list of emitters (`edgeScatterSplats`), as JSON text: {splats: [{x, y, sigma, rgb}], accounting}.
/// `pixel_area` 0 takes the sensor pixel area, and `cols` and `rows` 0 the rig's pattern layer.
#[wasm_bindgen]
pub fn edgescatter_splats(rig_json: &str, emitters_json: &str, pixel_area: f64, cols: u32, rows: u32) -> Result<String, JsError> {
    let rig = Rig::from_json(rig_json).map_err(|e| JsError::new(&e.to_string()))?;
    let emitters: Vec<Emitter> = serde_json::from_str(emitters_json).map_err(|e| JsError::new(&format!("emitters: {e}")))?;
    let pixel_area = (pixel_area > 0.0).then_some(pixel_area);
    let layer = (cols > 0 && rows > 0).then_some([cols, rows]);
    let (splats, a) = edgescatter::edge_scatter_splats(&rig, &emitters, pixel_area, layer).map_err(|e| JsError::new(&e.to_string()))?;
    let splats: Vec<_> = splats.iter().map(|s| json!({ "x": s.x, "y": s.y, "sigma": s.sigma, "rgb": s.rgb })).collect();
    let accounting = json!({
        "ledger": a.ledger, "redistributed": a.redistributed, "sampled": a.sampled, "landed": a.landed, "inFrame": a.in_frame, "points": a.points, "samples": a.samples,
    });
    Ok(json!({ "splats": splats, "accounting": accounting }).to_string())
}

/// The footprint standard deviation of every landed sample (`sampleSigmas`), from five numbers per sample: x, y, wavelength index, variance (0 when unknown), and an unused slot.
#[wasm_bindgen]
pub fn edgescatter_sample_sigmas(samples: &[f64], neighbors: usize, floor: f64) -> Vec<f64> {
    let list: Vec<Landed> = samples.as_chunks::<5>().0.iter().map(|s| Landed { x: s[0], y: s[1], rgb: [0.0; 3], wi: s[2] as usize, variance: s[3] }).collect();
    edgescatter::sample_sigmas(&list, neighbors, floor)
}

/// The distance from every point (two numbers each) to its k-th nearest other point (`kthNeighborDistances`).
#[wasm_bindgen]
pub fn edgescatter_kth_neighbor_distances(points: &[f64], k: usize) -> Vec<f64> {
    let list: Vec<[f64; 2]> = points.as_chunks::<2>().0.iter().map(|p| [p[0], p[1]]).collect();
    // Without k other points the distance is not defined, NaN as in the JavaScript.
    if k == 0 || k >= list.len() {
        return vec![f64::NAN; list.len()];
    }
    edgescatter::kth_neighbor_distances(&list, k)
}

/// The error function of Abramowitz and Stegun 7.1.26 (`erf`).
#[wasm_bindgen]
pub fn edgescatter_erf(x: f64) -> f64 {
    edgescatter::erf(x)
}

/// The part of a cut Gaussian footprint inside the frame (`frameFraction`).
#[wasm_bindgen]
pub fn edgescatter_frame_fraction(x: f64, y: f64, sigma: f64, hw: f64, hh: f64) -> f64 {
    edgescatter::frame_fraction(x, y, sigma, hw, hh)
}

/// The mass of the normalized Gaussian inside the cut square (`splatMass`).
#[wasm_bindgen]
pub fn edgescatter_splat_mass() -> f64 {
    edgescatter::splat_mass()
}
