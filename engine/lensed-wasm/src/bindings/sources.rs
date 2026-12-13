//! The calls of core/sources.js.
//! A rig crosses as JSON text and is normalized here, an image as its size and its values, and emitters as JSON text or as flat numbers.

use lensed_core::rig::Rig;
use lensed_core::sources::{self, Emitter, ImageView};
use wasm_bindgen::prelude::*;

fn rig_of(rig_json: &str) -> Result<Rig, JsError> {
    Rig::from_json(rig_json).map_err(|e| JsError::new(&e.to_string()))
}

fn emitters_json(list: &[Emitter]) -> Result<String, JsError> {
    serde_json::to_string(list).map_err(|e| JsError::new(&e.to_string()))
}

/// Extracts emitters from a linear RGB plate of width by height pixels (`emittersFromLuminance`) and returns them as JSON text.
#[wasm_bindgen]
pub fn sources_from_luminance(rig_json: &str, width: usize, height: usize, data: &[f32]) -> Result<String, JsError> {
    let rig = rig_of(rig_json)?;
    let list = sources::emitters_from_luminance(&ImageView { width, height, data }, &rig).map_err(|e| JsError::new(&e.0))?;
    emitters_json(&list)
}

/// Extracts emitters from a world position pass and a color pass of width by height pixels (`emittersFromPositions`) and returns them as JSON text; `camera_to_world` holds 16 numbers, row major.
// Each argument is an input of the extraction.
#[allow(clippy::too_many_arguments)]
#[wasm_bindgen]
pub fn sources_from_positions(
    rig_json: &str,
    width: usize,
    height: usize,
    positions: &[f32],
    position_width: usize,
    position_height: usize,
    colors: &[f32],
    camera_to_world: &[f64],
) -> Result<String, JsError> {
    let rig = rig_of(rig_json)?;
    let m: [f64; 16] = camera_to_world.try_into().map_err(|_| JsError::new("cameraToWorld: must hold 16 numbers"))?;
    let p = ImageView { width: position_width, height: position_height, data: positions };
    let c = ImageView { width, height, data: colors };
    let list = sources::emitters_from_positions(&p, &c, &m, &rig).map_err(|e| JsError::new(&e.0))?;
    emitters_json(&list)
}

/// The emitter of a disk of `radius_px` pixels around continuous plate pixel (col, row) (`platePixelEmitter`), as JSON text.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn sources_plate_pixel_emitter(
    rig_json: &str,
    width: usize,
    height: usize,
    col: f64,
    row: f64,
    radius_px: f64,
    r: f64,
    g: f64,
    b: f64,
) -> Result<String, JsError> {
    let rig = rig_of(rig_json)?;
    let e = sources::plate_pixel_emitter(&rig, width, height, col, row, radius_px, [r, g, b]).map_err(|e| JsError::new(&e.0))?;
    serde_json::to_string(&e).map_err(|e| JsError::new(&e.to_string()))
}

/// Which plate emitters `mergeSceneSources` keeps: 1 or 0 per plate emitter, from their directions (three numbers each) and each scene emitter's direction and angular radius (four numbers each).
#[wasm_bindgen]
pub fn sources_scene_keeps(plate_dirs: &[f64], scene: &[f64], radius_deg: f64) -> Vec<u8> {
    let dirs: Vec<[f64; 3]> = plate_dirs.as_chunks::<3>().0.iter().map(|d| [d[0], d[1], d[2]]).collect();
    let lights: Vec<([f64; 3], f64)> = scene.as_chunks::<4>().0.iter().map(|d| ([d[0], d[1], d[2]], d[3])).collect();
    sources::scene_source_keeps(&dirs, &lights, radius_deg).into_iter().map(u8::from).collect()
}

/// The image scale [across, down] in mm of a rig for a source at `distance_mm`, NaN for infinity (`imageScale` in core/sources.js, lensed_core::sensor::image_scale).
#[wasm_bindgen]
pub fn sources_image_scale(rig_json: &str, distance_mm: f64) -> Result<Vec<f64>, JsError> {
    let rig = rig_of(rig_json)?;
    let distance = (!distance_mm.is_nan()).then_some(distance_mm);
    let k = lensed_core::sensor::image_scale(&rig, distance).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(k.to_vec())
}

/// Where a direction falls on the frame (`fieldPosition`), for the image scale efl (down) and eflX (across), a sensor of width by height mm, and sources.overscan: [has sensor point, x, y, horizontal degrees, vertical degrees, field degrees, in frame, in overscan].
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn sources_field_position(dx: f64, dy: f64, dz: f64, efl: f64, efl_x: f64, width: f64, height: f64, overscan: f64) -> Vec<f64> {
    let p = sources::field_position_of(&[dx, dy, dz], efl, efl_x, [width, height], overscan);
    let [x, y] = p.sensor.unwrap_or([f64::NAN, f64::NAN]);
    vec![p.sensor.is_some() as u8 as f64, x, y, p.deg[0], p.deg[1], p.field_deg, p.in_frame as u8 as f64, p.in_overscan as u8 as f64]
}

/// The emitters of a 3D scene moved from the camera's center to the lens frame (`fromEntrancePupil`), as four numbers each (direction and distance, NaN for none) in and out; an empty result when the rig's entrance pupil offset leaves every emitter as it is.
#[wasm_bindgen]
pub fn sources_from_entrance_pupil(rig_json: &str, emitters: &[f64]) -> Result<Vec<f64>, JsError> {
    let rig = rig_of(rig_json)?;
    let z = sources::entrance_pupil_offset(&rig).map_err(|e| JsError::new(&e.0))?;
    if !z.is_finite() || z == 0.0 {
        return Ok(vec![]);
    }
    let mut list: Vec<Emitter> = emitters
        .as_chunks::<4>()
        .0
        .iter()
        .map(|e| Emitter { dir: [e[0], e[1], e[2]], distance_mm: (!e[3].is_nan()).then_some(e[3]), ..Default::default() })
        .collect();
    sources::from_entrance_pupil(&mut list, &rig).map_err(|e| JsError::new(&e.0))?;
    Ok(list.iter().flat_map(|e| [e.dir[0], e.dir[1], e.dir[2], e.distance_mm.unwrap_or(f64::NAN)]).collect())
}
