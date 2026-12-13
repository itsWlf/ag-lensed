//! The calls of core/sensor.js that take no lens; those that take one are methods of LensHandle.
//! A surface crosses as six numbers: its kind (0 sphere, 1 flat, 2 stop, 3 asphere, 4 cylinder, 5 biconic), radius, radiusX, radiusY, axis, and a2, with NaN for a field it does not carry, and a seventh, its thickness, in paraxial_segment.

use lensed_core::glass::Glass;
use lensed_core::lens::{Surface, SurfaceType};
use lensed_core::sensor::{self, Section};
use wasm_bindgen::prelude::*;

/// Numbers per surface given to sensor_paraxial_segment.
const SURFACE_STRIDE: usize = 7;

fn given(v: f64) -> Option<f64> {
    (!v.is_nan()).then_some(v)
}

fn surface(kind: f64, radius: f64, radius_x: f64, radius_y: f64, axis: f64, a2: f64, thickness: f64) -> Surface {
    let kind = match kind as i32 {
        0 => SurfaceType::Sphere,
        2 => SurfaceType::Stop,
        3 => SurfaceType::Asphere,
        4 => SurfaceType::Cylinder,
        5 => SurfaceType::Biconic,
        _ => SurfaceType::Flat,
    };
    // The glass is not read by the calls here; an index of 1 is built without an allocation.
    let mut s = Surface::new(kind, radius, thickness, Glass::index(1.0, None), 0.0);
    s.radius_x = given(radius_x);
    s.radius_y = given(radius_y);
    s.axis = given(axis);
    s.a2 = given(a2);
    s
}

fn section(x_section: bool) -> Section {
    if x_section {
        Section::X
    } else {
        Section::Y
    }
}

/// The constants core/sensor.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn sensor_constants() -> String {
    serde_json::json!({ "SQUEEZE_LAMBDA_NM": sensor::SQUEEZE_LAMBDA_NM }).to_string()
}

/// The vertex curvature of a surface in the x z section or the y z section.
#[wasm_bindgen]
pub fn sensor_curvature(kind: f64, radius: f64, radius_x: f64, radius_y: f64, axis: f64, a2: f64, x_section: bool) -> f64 {
    sensor::curvature(&surface(kind, radius, radius_x, radius_y, axis, a2, 0.0), section(x_section))
}

/// The paraxial ray [y, nu] after surfaces from..to-1, for surfaces given as seven numbers each and the index of each medium.
#[wasm_bindgen]
pub fn sensor_paraxial_segment(surfaces: &[f64], n: &[f64], from: u32, to: u32, y: f64, nu: f64, x_section: bool) -> Result<Vec<f64>, JsError> {
    let list: Vec<Surface> = surfaces.as_chunks::<SURFACE_STRIDE>().0.iter().map(|c| surface(c[0], c[1], c[2], c[3], c[4], c[5], c[6])).collect();
    let (from, to) = (from as usize, to as usize);
    if to > list.len() || (to > from && n.len() < to + 1) {
        return Err(JsError::new("paraxialSegment: the surfaces and the media do not reach surface to - 1"));
    }
    let r = sensor::paraxial_segment(&list, n, from, to, y, nu, section(x_section));
    Ok(vec![r.y, r.nu])
}

/// The column of a sensor x in millimeters.
#[wasm_bindgen]
pub fn sensor_point_to_col(width: f64, cols: f64, x: f64) -> f64 {
    sensor::point_to_col(width, cols, x)
}

/// The row of a sensor y in millimeters.
#[wasm_bindgen]
pub fn sensor_point_to_row(height: f64, rows: f64, y: f64) -> f64 {
    sensor::point_to_row(height, rows, y)
}

/// The sensor x in millimeters of a column.
#[wasm_bindgen]
pub fn sensor_col_to_point(width: f64, cols: f64, col: f64) -> f64 {
    sensor::col_to_point(width, cols, col)
}

/// The sensor y in millimeters of a row.
#[wasm_bindgen]
pub fn sensor_row_to_point(height: f64, rows: f64, row: f64) -> f64 {
    sensor::row_to_point(height, rows, row)
}

/// The sensor height in millimeters for a frame of cols by rows pixels over a sensor `width` millimeters wide.
#[wasm_bindgen]
pub fn sensor_plate_height(width: f64, cols: f64, rows: f64, squeeze: f64, desqueezed_plate: bool) -> f64 {
    sensor::plate_sensor_height(width, cols, rows, squeeze, desqueezed_plate)
}
