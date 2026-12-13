//! The calls of core/wallsurface.js.
//! A wall crosses as the fields a call reads: its radius, waviness slope and length, groove pitch and depth, and seed.

use lensed_core::wallsurface as ws;
use serde_json::json;
use wasm_bindgen::prelude::*;

use super::trace::put;
use crate::surface::wall_of;

/// The constants core/wallsurface.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn wallsurface_constants() -> String {
    json!({
        "WALL_SURFACE_DEFAULTS": { "wavinessRad": ws::WAVINESS_RAD_DEFAULT, "wavinessMm": ws::WAVINESS_MM_DEFAULT, "grooveMm": ws::GROOVE_MM_DEFAULT, "grooveDepthUm": ws::GROOVE_DEPTH_UM_DEFAULT, "grooveOrders": ws::GROOVE_ORDERS_DEFAULT, "seed": ws::SEED_DEFAULT },
        "MAX_GROOVE_ORDERS": ws::MAX_GROOVE_ORDERS,
        "BESSEL_SAMPLES": ws::BESSEL_SAMPLES,
        "NOISE_SLOPE_RMS": ws::noise_slope_rms(),
    })
    .to_string()
}

/// The number of noise lattice cells around the circumference of a wall.
#[wasm_bindgen]
pub fn wallsurface_cells(radius_mm: f64, waviness_mm: f64) -> u32 {
    ws::wall_cells(radius_mm, waviness_mm)
}

/// The lattice value in [-0.5, 0.5) of an integer lattice point and a seed.
#[wasm_bindgen]
pub fn wallsurface_lattice_value(i: i32, j: i32, seed: u32) -> f64 {
    ws::lattice_value(i64::from(i), i64::from(j), seed)
}

/// Writes the unit value noise at (u, v), periodic in v over `cells`, and its two partial derivatives.
#[wasm_bindgen]
pub fn wallsurface_noise(u: f64, v: f64, cells: u32, seed: u32) {
    put(&ws::wall_noise(u, v, cells, seed));
}

/// Writes the slopes of a wavy wall at a hit point, along the axis and around the circumference, in radians.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn wallsurface_slopes(radius_mm: f64, waviness_rad: f64, waviness_mm: f64, seed: u32, hx: f64, hy: f64, hz: f64) {
    let mut wall = wall_of(radius_mm, 0.0, 0.0, 0.0, 0.0);
    wall.waviness_rad = waviness_rad;
    wall.waviness_mm = waviness_mm;
    wall.seed = seed;
    put(&ws::wall_slopes(&wall, &[hx, hy, hz]));
}

/// Writes the inward normal of a wall at a hit point, tilted from the smooth normal by two slopes in radians.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn wallsurface_tilted_normal(hx: f64, hy: f64, hz: f64, nx: f64, ny: f64, nz: f64, tz: f64, ts: f64) {
    put(&ws::wall_tilted_normal(&[hx, hy, hz], [nx, ny, nz], tz, ts));
}

/// The Bessel function of the first kind of integer order m at x.
#[wasm_bindgen]
pub fn wallsurface_bessel_j(m: i32, x: f64) -> f64 {
    ws::bessel_j(m, x)
}

/// Writes the direction and the weight of groove order m of a wall and returns true, or returns false when the order is evanescent.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn wallsurface_groove_order(
    groove_mm: f64,
    groove_depth_um: f64,
    sx: f64,
    sy: f64,
    sz: f64,
    cos_i: f64,
    hx: f64,
    hy: f64,
    hz: f64,
    lambda_nm: f64,
    m: i32,
) -> bool {
    let mut wall = wall_of(1.0, 0.0, 0.0, 0.0, 0.0);
    wall.groove_mm = groove_mm;
    wall.groove_depth_um = groove_depth_um;
    match ws::groove_order(&wall, &[sx, sy, sz], cos_i, &[hx, hy, hz], lambda_nm, m) {
        Some((dir, weight)) => {
            put(&[dir[0], dir[1], dir[2], weight]);
            true
        }
        None => false,
    }
}
