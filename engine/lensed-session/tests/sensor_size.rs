// A host's frame sets the sensor height from the lens's nominal squeeze, so the sensor of an anamorphic rig keeps its size while the lens focuses and matches the rig file the CLI renders.
// The nominal squeeze is lens.squeeze when the rig states it, else the squeeze of the prescription without focus travel.
// No test makes a GPU device.

use lensed_core::Rig;
use lensed_session::Session;
use serde_json::{json, Value};

fn lens_file(path: &str) -> Value {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap()
}

// The Kowa 40 mm lookalike on the frame of a desqueezed 1920 by 1080 plate of a 2x anamorphic, as a rig file states it: height = width * 1080 / 1920 * 2.
// Its lens file states lens.squeeze 2.
fn kowa_stated(focus_mm: f64) -> Value {
    let mut doc = lens_file("lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json");
    let width = 20.94976125;
    doc["sensor"]["width"] = json!(width);
    doc["sensor"]["height"] = json!(width * 1080.0 / 1920.0 * 2.0);
    doc["sensor"]["cols"] = json!(1920);
    doc["sensor"]["rows"] = json!(1080);
    doc["sensor"]["z"] = json!("auto");
    doc["sensor"]["focusDistanceMm"] = json!(focus_mm);
    doc["sources"]["plateSqueeze"] = json!("desqueezed");
    doc
}

// kowa_stated without lens.squeeze, whose nominal squeeze is the traced one.
fn kowa(focus_mm: f64) -> Value {
    let mut doc = kowa_stated(focus_mm);
    doc["lens"].as_object_mut().unwrap().remove("squeeze");
    doc
}

// The sensor height a session gives the rig under a host frame of cols by rows pixels.
fn host_height(doc: &Value, cols: u32, rows: u32) -> f64 {
    let mut session = Session::deferred(None, false);
    session.set_rig_json(&doc.to_string()).unwrap();
    session.set_sensor_size(cols, rows);
    session.scene_rig().unwrap().sensor.height
}

#[test]
fn the_host_sensor_of_an_anamorphic_rig_does_not_change_with_focus() {
    let (near, far) = (kowa(429.0), kowa(547.3824820521024));
    // The lens's own squeeze changes with the focus.
    let traced = |d: &Value| lensed_core::sensor::lens_squeeze(&Rig::from_value(d).unwrap().lens);
    let (sq_near, sq_far) = (traced(&near), traced(&far));
    assert!((sq_near - sq_far).abs() > 1e-3, "the squeeze breathes: {sq_near} at 429 mm, {sq_far} at 547 mm");
    let nominal = lensed_core::sensor::nominal_squeeze(&Rig::from_value(&far).unwrap().lens);
    assert_eq!(nominal, lensed_core::sensor::nominal_squeeze(&Rig::from_value(&near).unwrap().lens), "the nominal squeeze is the same at both focus distances");
    assert!((nominal - 2.0).abs() < 1e-3, "nominal squeeze {nominal}");
    let (h_near, h_far) = (host_height(&near, 1920, 1080), host_height(&far, 1920, 1080));
    assert_eq!(h_near, h_far, "host sensor height at 429 mm and at 547 mm");
    // The CLI renders the rig file as written: its sensor.height, which the 2x of the file states; the lens's nominal squeeze is 2 to its fit residual.
    let cli = Rig::from_value(&far).unwrap().sensor.height;
    assert_eq!(cli, far["sensor"]["height"].as_f64().unwrap());
    assert!((h_far / cli - 1.0).abs() < 1e-6, "host height {h_far} against the CLI's {cli}");
    println!("squeeze {sq_near:.5} at 429 mm, {sq_far:.5} at 547 mm, nominal {nominal:.9}; host height {h_far:.9} mm, CLI {cli:.9} mm");
}

#[test]
fn a_stated_2_gives_the_host_frame_exactly_twice_square_pixels_at_every_focus() {
    for focus in [429.0, 547.3824820521024] {
        let doc = kowa_stated(focus);
        assert_eq!(doc["lens"]["squeeze"], json!(2), "the lens file states 2");
        let width = doc["sensor"]["width"].as_f64().unwrap();
        assert_eq!(host_height(&doc, 1920, 1080), width * 1080.0 / 1920.0 * 2.0, "at {focus} mm");
        // The CLI renders the rig file as written, whose sensor.height states the same.
        assert_eq!(Rig::from_value(&doc).unwrap().sensor.height, host_height(&doc, 1920, 1080), "CLI at {focus} mm");
    }
}

#[test]
fn a_squeezed_plate_and_a_spherical_lens_get_square_pixels() {
    let mut squeezed = kowa(547.3824820521024);
    squeezed["sources"]["plateSqueeze"] = json!("squeezed");
    assert_eq!(host_height(&squeezed, 960, 1080), 20.94976125 * 1080.0 / 960.0);
    let mut spherical = lens_file("lenses/dgauss.50mm.json");
    spherical["sensor"]["width"] = json!(36.0);
    for focus in [500.0, 5000.0] {
        spherical["sensor"]["focusDistanceMm"] = json!(focus);
        assert_eq!(host_height(&spherical, 1920, 1080), 36.0 * 1080.0 / 1920.0, "spherical at {focus} mm");
    }
}
