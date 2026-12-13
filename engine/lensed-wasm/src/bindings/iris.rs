//! The calls of core/iris.js.
//! An iris crosses as its blade count, rotation, and roundness.

use lensed_core::iris;
use lensed_core::rig::Iris;
use wasm_bindgen::prelude::*;

/// The iris radius in stop UV units for an f-number, from the focal length and the entrance pupil radius of the paraxial trace.
#[wasm_bindgen]
pub fn iris_scale(efl: f64, entrance_pupil_radius: f64, f_number: f64) -> f64 {
    iris::scale_of(efl, entrance_pupil_radius, f_number)
}

/// The radius of the iris edge at polar angle phi in stop UV units.
#[wasm_bindgen]
pub fn iris_edge_radius(blades: u32, rotation: f64, roundness: f64, scale: f64, phi: f64) -> f64 {
    iris::polygon_edge_radius(blades, rotation, roundness, scale, phi)
}

/// The area of the iris opening in stop UV units.
#[wasm_bindgen]
pub fn iris_area(blades: u32, rotation: f64, roundness: f64, scale: f64) -> f64 {
    // iris_area reads the blade count, rotation, and roundness only.
    let iris = Iris { blades, f_number: 0.0, rotation, roundness, face_reflectance: 0.0, barrel_radius: serde_json::Value::Null, mechanism: Default::default(), extra: Default::default() };
    iris::iris_area(&iris, scale)
}
