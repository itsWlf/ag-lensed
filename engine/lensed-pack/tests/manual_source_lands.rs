// A manual source placed at a frame pixel (lensed_core::sources::plate_pixel_emitter) has its direct path chief ray image (chief_ray_image) at that pixel, at infinity focus and at close focus.
use std::path::PathBuf;

use lensed_core::sensor::sensor_to_pixel;
use lensed_core::sources::plate_pixel_emitter;
use lensed_core::Rig;
use lensed_pack::optics::chief_ray_image;

// The Thalia 70 mm lookalike on a 2000 by 2000 pixel frame, sensor.z auto, focused at `focus_mm`.
fn thalia(focus_mm: f64) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json")).unwrap()).unwrap();
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["sensor"]["cols"] = serde_json::json!(2000);
    raw["sensor"]["rows"] = serde_json::json!(2000);
    Rig::from_value(&raw).unwrap()
}

#[test]
fn a_manual_source_lands_on_its_pixel_at_infinity_and_close_focus() {
    for focus in [1e9, 330.0] {
        let rig = thalia(focus);
        for (col, row) in [(1300.0, 1150.0), (850.0, 700.0), (1000.0, 1300.0)] {
            let e = plate_pixel_emitter(&rig, 2000, 2000, col, row, 3.0, [10.0, 10.0, 10.0]).unwrap();
            let hit = chief_ray_image(&rig, &e, 550.0).unwrap().expect("the chief ray reaches the sensor");
            let [c, r] = sensor_to_pixel(&rig, hit.x, hit.y);
            println!("focus {focus} mm: marker ({col}, {row}), primary image ({c:.3}, {r:.3})");
            assert!((c - col).abs() <= 2.0 && (r - row).abs() <= 2.0, "focus {focus} mm: marker ({col}, {row}), primary image ({c}, {r})");
        }
    }
}
