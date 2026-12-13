// lens.squeeze, the squeeze a lens is sold and desqueezed at (docs/schema/sensor.md, lens.squeeze): validation, normalization, and the nominal squeeze it sets.

use std::path::PathBuf;

use lensed_core::rig::validate_rig;
use lensed_core::sensor::{frame_sensor_height, lens_squeeze, nominal_squeeze, traced_nominal_squeeze};
use lensed_core::{normalize_rig_value, Rig};
use serde_json::{json, Value};

const KOWA: &str = "lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json";

fn lens_file(path: &str) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap()
}

// The Kowa 40 mm lookalike at a focus distance, its lens.squeeze set to `squeeze` or removed for None.
fn kowa(focus_mm: f64, squeeze: Option<f64>) -> Value {
    let mut doc = lens_file(KOWA);
    let lens = doc["lens"].as_object_mut().unwrap();
    match squeeze {
        Some(m) => lens.insert("squeeze".into(), json!(m)),
        None => lens.remove("squeeze"),
    };
    doc["sensor"]["z"] = json!("auto");
    doc["sensor"]["focusDistanceMm"] = json!(focus_mm);
    doc["sources"]["plateSqueeze"] = json!("desqueezed");
    doc
}

#[test]
fn the_kowa_lens_file_states_2() {
    assert_eq!(lens_file(KOWA)["lens"]["squeeze"], json!(2));
}

#[test]
fn lens_squeeze_round_trips_through_normalization_and_json() {
    let doc = kowa(1e9, Some(1.8));
    let v = validate_rig(&doc);
    assert!(v.ok, "{:?}", v.errors);
    assert!(!v.warnings.iter().any(|w| w.starts_with("lens.squeeze")), "{:?}", v.warnings);
    let normalized = normalize_rig_value(&doc).unwrap();
    assert_eq!(normalized["lens"]["squeeze"], json!(1.8));
    let rig = Rig::from_value(&doc).unwrap();
    let again: Value = serde_json::from_str(&rig.to_json()).unwrap();
    assert_eq!(again["lens"]["squeeze"], json!(1.8));
    assert_eq!(normalize_rig_value(&again).unwrap()["lens"]["squeeze"], json!(1.8));
    assert!(normalize_rig_value(&kowa(1e9, None)).unwrap()["lens"].get("squeeze").is_none(), "absent stays absent");
}

#[test]
fn lens_squeeze_must_be_a_number_above_0() {
    for bad in [json!(0), json!(-2), json!("2x"), json!(null), json!([2])] {
        let mut doc = kowa(1e9, None);
        doc["lens"]["squeeze"] = bad.clone();
        let v = validate_rig(&doc);
        assert!(v.errors.iter().any(|e| e == "lens.squeeze: must be a number above 0"), "{bad}: {:?}", v.errors);
        assert!(normalize_rig_value(&doc).is_err(), "{bad} normalizes");
    }
    // Any positive number is valid, not only the standard squeezes.
    assert!(validate_rig(&kowa(1e9, Some(1.946))).ok);
}

#[test]
fn nominal_squeeze_prefers_the_stated_squeeze() {
    for focus in [429.0, 547.3824820521024, 1e9] {
        let stated = Rig::from_value(&kowa(focus, Some(1.8))).unwrap();
        assert_eq!(nominal_squeeze(&stated.lens), 1.8, "stated at {focus} mm");
        let traced = Rig::from_value(&kowa(focus, None)).unwrap();
        assert_eq!(nominal_squeeze(&traced.lens), traced_nominal_squeeze(&traced.lens), "traced at {focus} mm");
        assert_eq!(traced_nominal_squeeze(&stated.lens), traced_nominal_squeeze(&traced.lens), "the trace ignores lens.squeeze at {focus} mm");
        assert_eq!(lens_squeeze(&stated.lens), lens_squeeze(&traced.lens), "the lens squeeze ignores lens.squeeze at {focus} mm");
    }
    let spherical = Rig::from_value(&lens_file("lenses/dgauss.50mm.json")).unwrap();
    assert_eq!(nominal_squeeze(&spherical.lens), 1.0);
}

#[test]
fn a_stated_2_sets_the_frame_height_to_twice_square_pixels_at_every_focus() {
    for focus in [429.0, 547.3824820521024] {
        let rig = Rig::from_value(&kowa(focus, Some(2.0))).unwrap();
        let w = rig.sensor.width;
        assert_eq!(frame_sensor_height(&rig, 1920.0, 1080.0, true), w * 1080.0 / 1920.0 * 2.0, "at {focus} mm");
        assert_eq!(frame_sensor_height(&rig, 1920.0, 1080.0, false), w * 1080.0 / 1920.0, "no plate at {focus} mm");
    }
}
