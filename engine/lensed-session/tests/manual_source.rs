// A host's manual source (add_manual_source, the Nuke and OpenFX light slots) has its direct path image on the frame pixel it was placed at, at infinity focus and at close focus; no test makes a GPU device.

use lensed_core::sensor::sensor_to_pixel;
use lensed_pack::optics::chief_ray_image;
use lensed_session::Session;
use serde_json::{json, Value};

// The Thalia 70 mm lookalike on a 2000 by 2000 pixel frame, sensor.z auto, focused at `focus_mm`.
fn thalia(focus_mm: f64) -> Value {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json")).unwrap()).unwrap();
    doc["sensor"]["z"] = json!("auto");
    doc["sensor"]["focusDistanceMm"] = json!(focus_mm);
    doc["sensor"]["cols"] = json!(2000);
    doc["sensor"]["rows"] = json!(2000);
    doc
}

#[test]
fn a_manual_source_lands_on_its_pixel() {
    for focus in [1e9, 330.0] {
        let mut session = Session::deferred(None, false);
        session.set_rig_json(&thalia(focus).to_string()).unwrap();
        let pixels = [(1300.0, 1150.0), (850.0, 700.0), (1000.0, 1300.0), (1900.0, 120.0)];
        for (i, &(col, row)) in pixels.iter().enumerate() {
            session.add_manual_source(col, row, 3.0, [10.0, 10.0, 10.0], i).unwrap();
        }
        let rig = session.scene_rig().unwrap();
        for (e, &(col, row)) in session.emitters().iter().zip(&pixels) {
            let hit = chief_ray_image(&rig, e, 550.0).unwrap().expect("the chief ray reaches the sensor");
            let [c, r] = sensor_to_pixel(&rig, hit.x, hit.y);
            println!("focus {focus} mm: marker ({col}, {row}), primary image ({c:.4}, {r:.4})");
            assert!((c - col).abs() < 1e-2 && (r - row).abs() < 1e-2, "focus {focus} mm: marker ({col}, {row}), primary image ({c}, {r})");
        }
    }
}
