//! The calls of core/rig.js.

use lensed_core::lens::{Figure, Surface, HOOD_PASS_SAMPLES};
use lensed_core::rig;
use lensed_core::trace::{ASPHERE_MAX_COEFFICIENTS, ASPHERE_MAX_ODD_COEFFICIENTS};
use lensed_core::wallsurface as ws;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::api;

fn thrown(message: String) -> JsError {
    JsError::new(&message)
}

fn parse(text: &str, what: &str) -> Result<Value, JsError> {
    serde_json::from_str(text).map_err(|e| thrown(format!("{what}: invalid JSON: {e}")))
}

/// The constants core/rig.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn rig_constants() -> String {
    let mut barrel = rig::barrel_defaults();
    let throat = barrel.as_object_mut().and_then(|b| b.remove("throat")).unwrap_or(Value::Null);
    json!({
        "RIG_VERSION": rig::RIG_VERSION,
        "COLORSPACES": rig::COLORSPACES,
        "AUTO_FOCUS_LAMBDA_NM": rig::AUTO_FOCUS_LAMBDA_NM,
        "SURFACE_TYPES": rig::SURFACE_TYPES,
        "ASPHERE_COEFFICIENTS": rig::ASPHERE_COEFFICIENTS,
        "ASPHERE_MAX_COEFFICIENTS": ASPHERE_MAX_COEFFICIENTS,
        "ASPHERE_MAX_ODD_COEFFICIENTS": ASPHERE_MAX_ODD_COEFFICIENTS,
        "PLATE_SQUEEZES": rig::PLATE_SQUEEZES,
        "SOURCE_MODES": rig::SOURCE_MODES,
        "CAMERA_FITS": rig::CAMERA_FITS,
        "PRIMARY_SOURCES": rig::PRIMARY_SOURCES,
        "OUTPUT_SCALES": rig::OUTPUT_SCALES,
        "OUTPUT_FILTERS": rig::OUTPUT_FILTERS,
        "HALATION_MIN_RADIUS_PX": rig::HALATION_MIN_RADIUS_PX,
        "RESPONSE_MAX_OLPF_PX": rig::RESPONSE_MAX_OLPF_PX,
        "LENS_BLUR_MAX_FIELD_SAMPLES": rig::LENS_BLUR_MAX_FIELD_SAMPLES,
        "LENS_BLUR_MIN_PUPIL_SAMPLES": rig::LENS_BLUR_MIN_PUPIL_SAMPLES,
        "LENS_BLUR_MAX_PUPIL_SAMPLES": rig::LENS_BLUR_MAX_PUPIL_SAMPLES,
        "LENS_BLUR_MAX_RADIUS_PX": rig::LENS_BLUR_MAX_RADIUS_PX,
        "LENS_BLUR_EDGES": rig::LENS_BLUR_EDGES,
        "EDGE_FINISHES": rig::EDGE_FINISHES,
        "DEPTH_OF_FIELD_MODES": rig::DEPTH_OF_FIELD_MODES,
        "DEPTH_OF_FIELD_QUALITIES": rig::DEPTH_OF_FIELD_QUALITIES,
        "DEPTH_OF_FIELD_DEFAULT_QUALITY": rig::DEPTH_OF_FIELD_DEFAULT_QUALITY,
        "DEPTH_OF_FIELD_RUNGS": rig::DEPTH_OF_FIELD_RUNGS.iter().map(|r| {
            let mut v = r.fields();
            v["quality"] = serde_json::json!(r.quality);
            v
        }).collect::<Vec<_>>(),
        "DEPTH_OF_FIELD_MIN_NODE_PX": rig::DEPTH_OF_FIELD_MIN_NODE_PX,
        "DEPTH_OF_FIELD_MAX_NODE_PX": rig::DEPTH_OF_FIELD_MAX_NODE_PX,
        "DEPTH_OF_FIELD_MIN_PUPIL_SAMPLES": rig::DEPTH_OF_FIELD_MIN_PUPIL_SAMPLES,
        "DEPTH_OF_FIELD_MAX_PUPIL_SAMPLES": rig::DEPTH_OF_FIELD_MAX_PUPIL_SAMPLES,
        "DEPTH_OF_FIELD_MIN_CONV_RADIUS_PX": rig::DEPTH_OF_FIELD_MIN_CONV_RADIUS_PX,
        "DEPTH_OF_FIELD_MAX_CONV_RADIUS_PX": rig::DEPTH_OF_FIELD_MAX_CONV_RADIUS_PX,
        "DEPTH_OF_FIELD_MAX_OVERSCAN": rig::DEPTH_OF_FIELD_MAX_OVERSCAN,
        "EDGE_SCATTER_MIN_PUPIL_SAMPLES": rig::EDGE_SCATTER_MIN_PUPIL_SAMPLES,
        "EDGE_SCATTER_MAX_PUPIL_SAMPLES": rig::EDGE_SCATTER_MAX_PUPIL_SAMPLES,
        "EDGE_SCATTER_MAX_SAMPLES": rig::EDGE_SCATTER_MAX_SAMPLES,
        "MAX_GRID_SIZE": rig::MAX_GRID_SIZE,
        "MAX_WAVELENGTHS": rig::MAX_WAVELENGTHS,
        "MAX_CONTAMINATION_COUNT": rig::MAX_CONTAMINATION_COUNT,
        "EDGE_SCATTER_MAX_NEIGHBORS": rig::EDGE_SCATTER_MAX_NEIGHBORS,
        "SENSOR_STACK_MAX_PLATES": rig::SENSOR_STACK_MAX_PLATES,
        "SENSOR_DUST_DISPLAYS": rig::SENSOR_DUST_DISPLAYS,
        "WALL_DEFAULTS": {
            "reflectance": rig::WALL_DEFAULT_REFLECTANCE,
            "roughnessNm": rig::WALL_DEFAULT_ROUGHNESS_NM,
            "wavinessRad": ws::WAVINESS_RAD_DEFAULT,
            "wavinessMm": ws::WAVINESS_MM_DEFAULT,
            "grooveMm": ws::GROOVE_MM_DEFAULT,
            "grooveDepthUm": ws::GROOVE_DEPTH_UM_DEFAULT,
            "grooveOrders": ws::GROOVE_ORDERS_DEFAULT,
            "seed": ws::SEED_DEFAULT,
        },
        "BARREL_DEFAULTS": barrel,
        "THROAT_FIELDS": rig::THROAT_FIELDS,
        "THROAT_DEFAULTS": throat,
        "HOOD_DEFAULTS": rig::hood_defaults(),
        "HOOD_PASS_SAMPLES": HOOD_PASS_SAMPLES,
        // The fields of a figure error a document leaves out take these values (lensed_core::lens::Figure).
        "FIGURE_DEFAULTS": serde_json::from_value::<Figure>(json!({})).ok(),
    })
    .to_string()
}

/// The default rig document as JSON text.
#[wasm_bindgen]
pub fn rig_default() -> String {
    rig::default_rig_value().to_string()
}

/// The default contamination of one element as JSON text; seeds start at `seed`.
#[wasm_bindgen]
pub fn rig_element_contamination(seed: u32) -> String {
    rig::element_contamination(seed).to_string()
}

/// Validates a rig document given as JSON text and returns {ok, errors, warnings} as JSON text.
#[wasm_bindgen]
pub fn rig_validate(rig_json: &str) -> Result<String, JsError> {
    let v = rig::validate_rig(&parse(rig_json, "rig")?);
    Ok(json!({ "ok": v.ok, "errors": v.errors, "warnings": v.warnings }).to_string())
}

/// Normalizes a rig document given as JSON text and returns JSON text: {rig, sensorPlane, hoodAperture, irisFace, wallsFromBarrel}.
#[wasm_bindgen]
pub fn rig_normalize(rig_json: &str) -> Result<String, JsError> {
    api::normalize_rig_parts(rig_json).map_err(thrown)
}

/// The walls a barrel stands for, as a JSON array, on laid out surfaces given as a JSON array, for a sensor of a width, a height, and a plane z in millimeters.
#[wasm_bindgen]
pub fn rig_barrel_walls(surfaces_json: &str, sensor_width: f64, sensor_height: f64, sensor_z: f64, barrel_json: &str) -> Result<String, JsError> {
    let surfaces: Vec<Surface> = serde_json::from_str(surfaces_json).map_err(|e| thrown(format!("barrelWalls: surfaces: {e}")))?;
    let barrel = parse(barrel_json, "barrelWalls: barrel")?;
    Ok(Value::Array(rig::barrel_walls(&surfaces, [sensor_width, sensor_height, sensor_z], &barrel)).to_string())
}

/// The surfaces of the plates of sensor.stack in front of a sensor at z `sensor_z`, as a JSON array, for the sensor section given as JSON text.
#[wasm_bindgen]
pub fn rig_stack_surfaces(sensor_json: &str, sensor_z: f64) -> Result<String, JsError> {
    Ok(Value::Array(rig::stack_surfaces(&parse(sensor_json, "stackSurfaces: sensor")?, sensor_z)).to_string())
}

/// The air gap a wall that starts at `z_start_mm` lies in, for the vertex z of each surface: the index of the surface that begins the gap, or -1 before the first surface.
#[wasm_bindgen]
pub fn rig_wall_gap(vertex_z: &[f64], z_start_mm: f64) -> i32 {
    rig::wall_gap(vertex_z, z_start_mm).map_or(-1, |k| k as i32)
}
