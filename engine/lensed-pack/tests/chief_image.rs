// The direct path image centers of lensed-pack's chief_ray_image against core/starburst.js chiefRayImage, from engine/lensed-core/tests/fixtures/js_core.json (section "chief"): anamorphic rigs toward the frame corner, where the traced image centroid stands in for a chief ray the rims cut.
use std::path::PathBuf;

use lensed_core::{Emitter, Rig};
use lensed_pack::optics::chief_ray_image;
use serde_json::Value;

#[test]
fn chief_ray_images_match_the_javascript() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../lensed-core/tests/fixtures/js_core.json");
    let fx: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut centroids = 0;
    for rig_case in fx["chief"].as_array().unwrap() {
        let name = rig_case["path"].as_str().unwrap();
        // The fixture's images were traced with the sensor on the paraxial image (sensor.focusPlane "paraxial").
        let mut doc = rig_case["rig"].clone();
        doc["sensor"]["focusPlane"] = Value::String("paraxial".into());
        let rig = Rig::from_value(&doc).unwrap();
        for c in rig_case["cases"].as_array().unwrap() {
            let d = &c["dir"];
            let mut e: Emitter =
                serde_json::from_value(serde_json::json!({ "dir": [d[0], d[1], d[2]], "radiance": [1, 1, 1], "angularRadius": 0, "distanceMm": 1e9 })).unwrap();
            e.distance_mm = Some(1e9);
            let got = chief_ray_image(&rig, &e, 550.0).unwrap();
            match (got, c["hit"].as_object()) {
                (None, None) => {}
                (Some(h), Some(j)) => {
                    for (g, key) in [(h.x, "x"), (h.y, "y"), (h.throughput, "throughput")] {
                        let w = j[key].as_f64().unwrap();
                        assert!((g - w).abs() <= 1e-9 * w.abs().max(1.0), "{name} {key}: {g} against {w}");
                    }
                    if j["centroid"].as_bool() == Some(true) {
                        centroids += 1;
                    }
                }
                (a, b) => panic!("{name}: {a:?} against the JS {b:?}"),
            }
        }
    }
    assert!(centroids > 0, "the fixture covers the centroid fallback");
}
