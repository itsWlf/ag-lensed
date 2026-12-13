// The animation section of a rig (docs/schema/animation.md): keys and their interpolation, input channels, the values written into the document, and the prescription solved from them on the Zoom-Nikkor of US 4,452,513.

use std::path::PathBuf;

use lensed_core::animation::{channels, document_at, input_names, key_value, values_at, Interpolation, Key};
use lensed_core::{normalize_rig_value, paraxial_trace, Lens};
use serde_json::{json, Map, Value};

fn rig() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("lenses").join("zoom-nikkor-1981.80mm.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("the lens file")).expect("the lens file as JSON")
}

fn key(frame: f64, value: f64, interpolation: Interpolation) -> Key {
    Key { frame, value, interpolation }
}

#[test]
fn keys_hold_their_ends_and_interpolate_between() {
    let linear = [key(10.0, 1.0, Interpolation::Linear), key(20.0, 3.0, Interpolation::Hold), key(30.0, 7.0, Interpolation::Linear)];
    assert_eq!(key_value(&[], 5.0), None);
    assert_eq!(key_value(&linear, 0.0), Some(1.0));
    assert_eq!(key_value(&linear, 10.0), Some(1.0));
    assert_eq!(key_value(&linear, 15.0), Some(2.0));
    assert_eq!(key_value(&linear, 20.0), Some(3.0));
    assert_eq!(key_value(&linear, 29.9), Some(3.0));
    assert_eq!(key_value(&linear, 30.0), Some(7.0));
    assert_eq!(key_value(&linear, 99.0), Some(7.0));
}

#[test]
fn smooth_keys_pass_through_their_values_with_flat_ends() {
    let keys = [key(0.0, 0.0, Interpolation::Smooth), key(10.0, 1.0, Interpolation::Smooth), key(20.0, 4.0, Interpolation::Smooth)];
    for k in &keys {
        assert!((key_value(&keys, k.frame).unwrap() - k.value).abs() < 1e-12);
    }
    // Flat at the first key: the value a small step in is the key's to second order.
    assert!((key_value(&keys, 0.01).unwrap() - 0.0).abs() < 1e-5);
    assert!((key_value(&keys, 19.99).unwrap() - 4.0).abs() < 1e-5);
    // The tangent at the middle key is the slope between its neighbors, (4 - 0) / 20.
    let slope = (key_value(&keys, 10.001).unwrap() - key_value(&keys, 9.999).unwrap()) / 0.002;
    assert!((slope - 0.2).abs() < 1e-4, "slope {slope}");
    // Two smooth keys alone ease between their values, with the midpoint halfway.
    let two = [key(0.0, 2.0, Interpolation::Smooth), key(8.0, 6.0, Interpolation::Smooth)];
    assert!((key_value(&two, 4.0).unwrap() - 4.0).abs() < 1e-12);
}

#[test]
fn the_section_is_checked_as_the_rig_is_normalized() {
    let faults = [
        (json!({ "channels": 3 }), "channels"),
        (json!({ "channels": [{ "source": "keys", "keys": [] }] }), "path"),
        (json!({ "channels": [{ "path": "iris.fNumber", "source": "curve" }] }), "source"),
        (json!({ "channels": [{ "path": "iris.fNumber", "source": "keys", "keys": [{ "frame": 2, "value": 4 }, { "frame": 2, "value": 8 }] }] }), "rise"),
        (json!({ "channels": [{ "path": "iris.fNumber", "source": "keys", "keys": [{ "frame": 1, "value": 4, "interpolation": "bezier" }] }] }), "interpolation"),
        (json!({ "channels": [{ "path": "iris.fNumber", "source": "input" }] }), "input"),
        (json!({ "channels": [{ "path": "animation.channels", "source": "input", "input": "x" }] }), "does not animate"),
        (json!({ "channels": [{ "path": "iris.fNumber", "source": "input", "input": "a" }, { "path": "iris.fNumber", "source": "input", "input": "b" }] }), "already"),
    ];
    for (section, word) in faults {
        let mut doc = rig();
        doc["animation"] = section;
        let fault = normalize_rig_value(&doc).expect_err("a fault").to_string();
        assert!(fault.contains(word), "{fault} does not name {word}");
    }
    let mut doc = rig();
    doc["animation"] = json!({ "channels": [{ "path": "iris.fNumber", "source": "keys", "keys": [{ "frame": 1, "value": 4 }] }] });
    let normalized = normalize_rig_value(&doc).expect("a rig with a channel normalizes");
    assert_eq!(normalized["animation"], doc["animation"], "the section passes through normalization as written");
    assert_eq!(channels(&doc).unwrap().len(), 1);
}

#[test]
fn channels_write_their_values_at_the_frame() {
    let mut doc = rig();
    doc["animation"] = json!({ "channels": [
        { "path": "iris.fNumber", "source": "keys", "keys": [{ "frame": 1, "value": 4 }, { "frame": 11, "value": 8 }] },
        { "path": "sensor.focusDistanceMm", "source": "input", "input": "focusDistance", "scale": 1000 },
        { "path": "lens.zoom.position", "enabled": false, "source": "keys", "keys": [{ "frame": 1, "value": 1 }] },
        { "path": "lens.surfaces[0].semiDiameter", "source": "input", "input": "absent" },
    ] });
    assert_eq!(input_names(&doc).unwrap(), ["focusDistance", "absent"]);
    let mut inputs = Map::new();
    inputs.insert("focusDistance".into(), json!(2.5));
    // The disabled channel and the channel whose input the host does not give write nothing.
    assert_eq!(values_at(&doc, 6.0, &inputs).unwrap(), [("iris.fNumber".to_string(), 6.0), ("sensor.focusDistanceMm".to_string(), 2500.0)]);
    let at = document_at(&doc, 6.0, &inputs).unwrap();
    assert_eq!(at["iris"]["fNumber"], json!(6.0));
    assert_eq!(at["sensor"]["focusDistanceMm"], json!(2500.0));
    assert_eq!(at["lens"]["zoom"]["position"], doc["lens"]["zoom"]["position"]);
    assert_eq!(at["lens"]["surfaces"][0]["semiDiameter"], doc["lens"]["surfaces"][0]["semiDiameter"]);
    // A path that is not a number of the rig is a fault.
    doc["meta"]["name"] = json!("a name");
    doc["animation"] = json!({ "channels": [{ "path": "meta.name", "source": "input", "input": "focusDistance" }] });
    assert!(document_at(&doc, 1.0, &inputs).is_err());
    doc["animation"] = json!({ "channels": [{ "path": "lens.surfaces[999].thickness", "source": "input", "input": "focusDistance" }] });
    assert!(document_at(&doc, 1.0, &inputs).is_err());
}

#[test]
fn a_keyed_zoom_position_moves_the_prescription_frame_by_frame() {
    let mut doc = rig();
    doc["sensor"]["focusDistanceMm"] = json!(1e15);
    doc["animation"] = json!({ "channels": [{ "path": "lens.zoom.position", "source": "keys", "keys": [{ "frame": 1, "value": 0 }, { "frame": 25, "value": 1 }] }] });
    let efl = |frame: f64| {
        let normalized = normalize_rig_value(&document_at(&doc, frame, &Map::new()).unwrap()).unwrap();
        let lens: Lens = serde_json::from_value(normalized["lens"].clone()).unwrap();
        paraxial_trace(&lens, 550.0).unwrap().efl
    };
    let (wide, middle, tele) = (efl(1.0), efl(13.0), efl(25.0));
    assert!((wide - 80.0).abs() < 0.5, "wide {wide}");
    assert!((tele - 195.2).abs() < 0.5, "tele {tele}");
    assert!(wide < middle && middle < tele, "the focal length rises through the zoom: {wide}, {middle}, {tele}");
    assert_eq!(efl(25.0), efl(40.0), "the last key holds");
}

#[test]
fn a_focal_length_sets_the_zoom_position_that_gives_it() {
    let mut doc = rig();
    doc["sensor"]["focusDistanceMm"] = json!(1e15);
    doc["animation"] = json!({ "channels": [{ "path": "lens.zoom.position", "source": "input", "input": "focalLength", "solve": "focalLength" }] });
    let efl_at = |focal: f64| {
        let mut inputs = Map::new();
        inputs.insert("focalLength".into(), json!(focal));
        let normalized = normalize_rig_value(&document_at(&doc, 1.0, &inputs).unwrap()).unwrap();
        let lens: Lens = serde_json::from_value(normalized["lens"].clone()).unwrap();
        (paraxial_trace(&lens, 550.0).unwrap().efl.abs(), normalized["lens"]["zoom"]["position"].as_f64().unwrap())
    };
    for focal in [85.0, 105.0, 135.0, 180.0] {
        let (efl, position) = efl_at(focal);
        assert!((efl - focal).abs() < 1e-6 * focal, "{focal} mm asks for position {position}, which gives {efl} mm");
    }
    // Past the range's ends the nearer end.
    assert_eq!(efl_at(50.0).1, 0.0);
    assert_eq!(efl_at(400.0).1, 1.0);
    // The solve belongs to the zoom position alone.
    doc["animation"] = json!({ "channels": [{ "path": "iris.fNumber", "source": "input", "input": "fNumber", "solve": "focalLength" }] });
    assert!(normalize_rig_value(&doc).unwrap_err().to_string().contains("solve"));
}
