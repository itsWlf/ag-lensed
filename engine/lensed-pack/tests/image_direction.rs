// image_direction of lensed-pack against imageDirection of core/starburst.js, from tests/fixtures/image_direction.json (tests/imagedirection.test.js checks the JavaScript against the same file).
use std::path::PathBuf;

use lensed_core::Rig;
use lensed_pack::optics::image_direction;
use serde_json::Value;

#[test]
fn image_directions_match_the_javascript() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/image_direction.json");
    let fx: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut worst = 0.0f64;
    for r in fx["rigs"].as_array().unwrap() {
        let name = format!("{} at {} mm", r["path"].as_str().unwrap(), r["focusDistanceMm"]);
        // The fixture's directions were drawn with the sensor on the paraxial image (sensor.focusPlane "paraxial").
        let mut doc = r["rig"].clone();
        doc["sensor"]["focusPlane"] = Value::String("paraxial".into());
        let rig = Rig::from_value(&doc).unwrap();
        for c in r["cases"].as_array().unwrap() {
            let (x, y) = (c["x"].as_f64().unwrap(), c["y"].as_f64().unwrap());
            let got = image_direction(&rig, x, y).unwrap();
            for k in 0..3 {
                let want = c["dir"][k].as_f64().unwrap();
                worst = worst.max((got[k] - want).abs());
                assert!((got[k] - want).abs() <= 1e-9, "{name} point {x}, {y}: dir {k} {} against {want}", got[k]);
            }
        }
    }
    println!("image directions: max difference {worst:e}");
}
