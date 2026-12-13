//! The calls of the module as plain Rust.
//! A document crosses the boundary as JSON text, and an error is the message the JavaScript side throws.

use std::cell::RefCell;

use lensed_core::rig::{lens_parts, normalize_rig_value, LensParts, Rig};
use lensed_core::scene::normalize_scene;
use lensed_core::sensor::paraxial_trace;
use lensed_pack::scene::{PACKED_FORMAT, PACKED_VERSION};
use serde_json::{json, Value};

thread_local! {
    /// The text of the last panic, until take_panic reads it.
    static LAST_PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Records the text of a panic for take_panic.
pub fn record_panic(text: String) {
    LAST_PANIC.with(|p| *p.borrow_mut() = Some(text));
}

/// Returns the text of the last panic and forgets it, or None when no panic happened since the last call.
pub fn take_panic() -> Option<String> {
    LAST_PANIC.with(|p| p.borrow_mut().take())
}

/// Installs a panic hook that records the panic's location and message for take_panic.
/// A WebAssembly build aborts on a panic, which JavaScript sees as a RuntimeError with no message; core/wasm.js reads the text here and throws it.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| record_panic(info.to_string())));
}

/// The module's name and version, with the packed scene version of the packer it carries.
pub fn version() -> String {
    format!("lensed {} (lensed-wasm, {PACKED_FORMAT} {PACKED_VERSION})", env!("CARGO_PKG_VERSION"))
}

/// Normalizes a rig document given as JSON text and returns the normalized document as JSON text (`normalizeRig` in core/rig.js).
pub fn normalize_rig(rig_json: &str) -> Result<String, String> {
    let rig: Value = serde_json::from_str(rig_json).map_err(|e| format!("rig: invalid JSON: {e}"))?;
    let normalized = normalize_rig_value(&rig).map_err(|e| e.to_string())?;
    serde_json::to_string(&normalized).map_err(|e| e.to_string())
}

/// The parts normalizeRig in core/rig.js attaches to the lens of a normalized rig, as a JSON value with the keys of the JavaScript objects: sensorPlane, hoodAperture (null without an enabled hood), and irisFace (null while iris.faceReflectance is 0).
pub fn lens_parts_value(parts: &LensParts) -> Value {
    let p = &parts.sensor_plane;
    json!({
        "sensorPlane": {
            "z": p.z,
            "reflectance": p.reflectance,
            "irCut": { "enabled": p.ir_cut.enabled, "edgeNm": p.ir_cut.edge_nm, "widthNm": p.ir_cut.width_nm, "reflectance": p.ir_cut.reflectance },
            "activeArea": p.active_area.map(|a| json!({ "halfWidth": a.half_width, "halfHeight": a.half_height, "x": a.x, "y": a.y })),
        },
        "hoodAperture": parts.hood_aperture.map(|h| json!({ "z": h.z, "radius": h.radius, "pupilZ": h.pupil_z, "pupilRadius": h.pupil_radius })),
        "irisFace": parts.iris_face.as_ref().map(|f| json!({ "reflectance": f.reflectance, "barrelRadius": f.barrel_radius, "blades": f.blades, "rotation": f.rotation, "roundness": f.roundness, "scale": f.scale })),
    })
}

/// What normalizeRig in core/rig.js attaches to the lens of a normalized rig, for the document it was normalized from: {sensorPlane, hoodAperture, irisFace, wallsFromBarrel}.
/// The first three are lens_parts_value, and wallsFromBarrel says whether lens.walls was derived from lens.barrel.
pub fn attached_parts(document: &Value, normalized: &Value) -> Result<Value, String> {
    let mut out = lens_parts_value(&lens_parts(normalized, None).map_err(|e| e.to_string())?);
    let own_walls = matches!(document.pointer("/lens/walls"), Some(Value::Array(_)));
    let barrel_on = !matches!(normalized.pointer("/lens/barrel/enabled"), None | Some(Value::Null) | Some(Value::Bool(false)));
    out["wallsFromBarrel"] = json!(barrel_on && !own_walls);
    Ok(out)
}

/// Normalizes a rig document given as JSON text (`normalizeRig` in core/rig.js) and returns JSON text: {rig, sensorPlane, hoodAperture, irisFace, wallsFromBarrel}.
/// `rig` is the normalized document, and the others are attached_parts.
pub fn normalize_rig_parts(rig_json: &str) -> Result<String, String> {
    let rig: Value = serde_json::from_str(rig_json).map_err(|e| format!("rig: invalid JSON: {e}"))?;
    let normalized = normalize_rig_value(&rig).map_err(|e| e.to_string())?;
    let mut out = attached_parts(&rig, &normalized)?;
    out["rig"] = normalized;
    serde_json::to_string(&out).map_err(|e| e.to_string())
}

/// Normalizes a scene document given as JSON text (`normalizeScene` in core/scene.js) and returns JSON text: {scene, parts}.
/// `parts` is attached_parts of the scene's inline rig, or null when the scene names its rig by path.
pub fn normalize_scene_parts(scene_json: &str) -> Result<String, String> {
    let scene: Value = serde_json::from_str(scene_json).map_err(|e| format!("scene: invalid JSON: {e}"))?;
    let normalized = normalize_scene(&scene).map_err(|e| e.to_string())?;
    let inline = !matches!(normalized.pointer("/rig/path"), Some(Value::String(_)));
    let parts = if inline { attached_parts(scene.get("rig").unwrap_or(&Value::Null), &normalized["rig"])? } else { Value::Null };
    serde_json::to_string(&json!({ "scene": normalized, "parts": parts })).map_err(|e| e.to_string())
}

/// Traces the paraxial rays of a rig's lens at a wavelength and returns the result as JSON text with the keys of `paraxialTrace` in core/sensor.js.
/// The rig is normalized first.
pub fn paraxial(rig_json: &str, lambda_nm: f64) -> Result<String, String> {
    let rig = Rig::from_json(rig_json).map_err(|e| e.to_string())?;
    let p = paraxial_trace(&rig.lens, lambda_nm).map_err(|e| e.to_string())?;
    serde_json::to_string(&p).map_err(|e| e.to_string())
}

/// The effective focal length of a rig's lens at a wavelength, in millimeters (`paraxialTrace(...).efl` in core/sensor.js).
/// The rig is normalized first.
pub fn focal_length(rig_json: &str, lambda_nm: f64) -> Result<f64, String> {
    let rig = Rig::from_json(rig_json).map_err(|e| e.to_string())?;
    paraxial_trace(&rig.lens, lambda_nm).map(|p| p.efl).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DGAUSS: &str = include_str!("../../../lenses/dgauss.50mm.json");

    #[test]
    fn a_recorded_panic_is_taken_once() {
        assert_eq!(take_panic(), None);
        record_panic(
            "panicked at lensed/x.rs:1:1:
message"
                .to_string(),
        );
        assert_eq!(
            take_panic().as_deref(),
            Some(
                "panicked at lensed/x.rs:1:1:
message"
            )
        );
        assert_eq!(take_panic(), None);
    }

    #[test]
    fn version_names_the_module() {
        assert!(version().starts_with("lensed "));
        assert!(version().contains("lensed-wasm"));
    }

    #[test]
    fn a_normalized_rig_normalizes_to_itself() {
        let once = normalize_rig(DGAUSS).unwrap();
        assert_eq!(normalize_rig(&once).unwrap(), once);
    }

    #[test]
    fn the_focal_length_is_the_efl_of_the_paraxial_trace() {
        let p: Value = serde_json::from_str(&paraxial(DGAUSS, 550.0).unwrap()).unwrap();
        let efl = focal_length(DGAUSS, 550.0).unwrap();
        assert_eq!(p["efl"].as_f64().unwrap(), efl);
        assert!((efl - 50.0).abs() < 2.0, "{efl}");
    }

    #[test]
    fn an_error_carries_the_message_of_the_core() {
        assert_eq!(normalize_rig("[]").unwrap_err(), "rig: must be an object");
        assert!(normalize_rig("{").unwrap_err().starts_with("rig: invalid JSON"));
    }
}
