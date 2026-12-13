//! The calls of core/ghosts.js that take no lens; those that take one are methods of LensHandle.

use lensed_core::ghosts;
use lensed_core::trace::GhostPath;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

/// A path as the JavaScript object of ghostPathOf in core/ghosts.js: {reflectAt}, {wallAt}, or {wallAt, order}.
pub(crate) fn path_value(path: &GhostPath) -> Value {
    match (path.wall_at, path.order) {
        (Some(n), Some(m)) if m != 0 => json!({ "wallAt": n, "order": m }),
        (Some(n), _) => json!({ "wallAt": n }),
        (None, _) => json!({ "reflectAt": path.reflect_at }),
    }
}

/// The constants core/ghosts.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn ghosts_constants() -> String {
    json!({ "SENSOR_GHOST_PREFIX": ghosts::SENSOR_GHOST_PREFIX, "FACE_GHOST_PREFIX": ghosts::FACE_GHOST_PREFIX, "WALL_GHOST_PREFIX": ghosts::WALL_GHOST_PREFIX, "CAVITY_MARK": ghosts::CAVITY_MARK }).to_string()
}

/// The path of a ghost id that needs no lens, as JSON text.
#[wasm_bindgen]
pub fn ghosts_path(id: &str) -> Result<String, JsError> {
    ghosts::ghost_path(id, None).map(|p| path_value(&p).to_string()).map_err(|e| JsError::new(&e))
}

/// The weight of a ghost pair's meshes on its own grid at a rendered peak energy.
#[wasm_bindgen]
pub fn ghosts_cull_fade(rendered: f64, min_energy: f64, fade_stops: f64) -> f64 {
    ghosts::cull_fade(rendered, min_energy, fade_stops)
}

/// The grid size a drawn pair is traced at, from its extent in ghost layer pixels.
#[wasm_bindgen]
pub fn ghosts_lod_grid_size(grid_size: u32, extent_pixels: f64, cell_pixels: f64) -> u32 {
    ghosts::lod_grid_size(grid_size, extent_pixels, cell_pixels)
}
