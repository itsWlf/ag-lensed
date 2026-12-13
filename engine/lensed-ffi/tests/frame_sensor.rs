// lensed_frame_sensor_height gives the sensor height a host's frame sets on a rig document, the same at every focus distance; no test makes a GPU device.

use lensed_ffi::*;
use std::ffi::CString;

// The Kowa 40 mm lookalike, whose lens file states lens.squeeze 2.
fn kowa_stated() -> serde_json::Value {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join("lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json")).unwrap()).unwrap()
}

// kowa_stated without lens.squeeze, whose nominal squeeze is the traced one.
fn kowa() -> serde_json::Value {
    let mut doc = kowa_stated();
    doc["lens"].as_object_mut().unwrap().remove("squeeze");
    doc
}

unsafe fn height(doc: &serde_json::Value, cols: u32, rows: u32) -> (LensedStatus, f64) {
    let text = CString::new(doc.to_string()).unwrap();
    let mut out = 0.0f64;
    let status = unsafe { lensed_frame_sensor_height(text.as_ptr(), cols, rows, &mut out) };
    (status, out)
}

#[test]
fn the_frame_sensor_height_takes_the_nominal_squeeze_at_every_focus() {
    let mut doc = kowa();
    doc["sensor"]["z"] = serde_json::json!("auto");
    doc["sources"]["plateSqueeze"] = serde_json::json!("desqueezed");
    let width = doc["sensor"]["width"].as_f64().unwrap();
    let mut seen = vec![];
    for focus in [429.0, 547.3824820521024, 1e9] {
        doc["sensor"]["focusDistanceMm"] = serde_json::json!(focus);
        let (status, h) = unsafe { height(&doc, 1920, 1080) };
        assert_eq!(status, LENSED_OK);
        let rig = lensed_core::Rig::from_value(&doc).unwrap();
        assert_eq!(h, lensed_core::sensor::frame_sensor_height(&rig, 1920.0, 1080.0, true));
        seen.push(h);
    }
    assert!(seen.iter().all(|&h| h == seen[0]), "heights {seen:?}");
    assert!((seen[0] / (width * 1080.0 / 1920.0 * 2.0) - 1.0).abs() < 1e-6, "height {} for a 2x lens", seen[0]);
    doc["sources"]["plateSqueeze"] = serde_json::json!("squeezed");
    assert_eq!(unsafe { height(&doc, 960, 1080) }, (LENSED_OK, width * 1080.0 / 960.0));
    assert_eq!(unsafe { height(&doc, 0, 1080) }.0, LENSED_INVALID_ARGUMENT);
}

#[test]
fn a_stated_2_gives_exactly_twice_square_pixels_at_every_focus() {
    let mut doc = kowa_stated();
    assert_eq!(doc["lens"]["squeeze"], serde_json::json!(2));
    doc["sensor"]["z"] = serde_json::json!("auto");
    doc["sources"]["plateSqueeze"] = serde_json::json!("desqueezed");
    let width = doc["sensor"]["width"].as_f64().unwrap();
    for focus in [429.0, 547.3824820521024] {
        doc["sensor"]["focusDistanceMm"] = serde_json::json!(focus);
        assert_eq!(unsafe { height(&doc, 1920, 1080) }, (LENSED_OK, width * 1080.0 / 1920.0 * 2.0), "at {focus} mm");
    }
}

#[test]
fn the_lens_squeeze_is_the_stated_squeeze_else_the_traced_one() {
    let squeeze = |doc: &serde_json::Value| {
        let text = CString::new(doc.to_string()).unwrap();
        let mut out = 0.0f64;
        let status = unsafe { lensed_lens_squeeze(text.as_ptr(), &mut out) };
        (status, out)
    };
    assert_eq!(squeeze(&kowa_stated()), (LENSED_OK, 2.0));
    let traced = kowa();
    let rig = lensed_core::Rig::from_value(&traced).unwrap();
    assert_eq!(squeeze(&traced), (LENSED_OK, lensed_core::sensor::traced_nominal_squeeze(&rig.lens)));
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dgauss: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    assert_eq!(squeeze(&dgauss), (LENSED_OK, 1.0));
    let text = CString::new(dgauss.to_string()).unwrap();
    assert_eq!(unsafe { lensed_lens_squeeze(text.as_ptr(), std::ptr::null_mut()) }, LENSED_INVALID_ARGUMENT);
}
