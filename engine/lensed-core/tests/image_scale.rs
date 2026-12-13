// The image scale of a rig (sensor::image_scale): the paraxial efl with the sensor on the paraxial image of a far focus, and the scale that grows with the sensor's extension at close focus.

use std::path::PathBuf;

use lensed_core::sensor::{image_scale, paraxial_trace};
use lensed_core::sources::plate_pixel_emitter;
use lensed_core::Rig;

fn rig_at(path: &str, focus_mm: f64) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap();
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    Rig::from_value(&raw).unwrap()
}

const LENSES: [&str; 3] = ["lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json", "lenses/azu-anamorphic-2020.24mm.json", "lenses/dgauss.50mm.json"];

#[test]
fn the_image_scale_is_the_efl_at_infinity_focus() {
    for path in LENSES {
        for focus in [1e9, f64::INFINITY] {
            let mut rig = rig_at(path, 1e9);
            rig.sensor.focus_distance_mm = focus;
            // The sensor on the paraxial image of the focus distance; sensor.z "auto" places it on the plane of best focus, whose distance from the paraxial image changes the scale.
            rig.sensor.z = lensed_core::rig::SensorZ::Mm(lensed_core::focus_z(&rig.lens, focus, 550.0).unwrap());
            let p = paraxial_trace(&rig.lens, 550.0).unwrap();
            for distance in [None, Some(1e9), Some(1e8)] {
                assert_eq!(image_scale(&rig, distance).unwrap(), [p.efl_x, p.efl], "{path} focus {focus} distance {distance:?}");
            }
            // A plate value at infinity focus is its radiance as it is.
            let e = plate_pixel_emitter(&rig, 1920, 1280, 1500.0, 300.0, 4.0, [3.0, 2.0, 1.0]).unwrap();
            assert_eq!(e.radiance, [3.0, 2.0, 1.0], "{path}");
        }
    }
}

#[test]
fn the_image_scale_grows_with_the_extension_at_close_focus() {
    // Thalia 70 mm at 330 mm: the sensor sits about 22 mm behind the back focal plane.
    let rig = rig_at(LENSES[0], 330.0);
    let p = paraxial_trace(&rig.lens, 550.0).unwrap();
    let [across, down] = image_scale(&rig, None).unwrap();
    assert_eq!(across, down);
    assert!((down / p.efl - 1.329).abs() < 0.002, "scale {down} against efl {}", p.efl);
    // A source nearer than infinity images closer to the axis on the same sensor plane.
    let near = image_scale(&rig, Some(2000.0)).unwrap();
    assert!(near[1] < down && near[1] > 0.95 * down, "scale at 2 m {near:?}");
    // The plate value becomes the radiance times the scale's area over the efl's.
    let e = plate_pixel_emitter(&rig, 1920, 1280, 960.0, 640.0, 4.0, [1.0, 1.0, 1.0]).unwrap();
    assert!((e.radiance[1] - (across * down) / (p.efl_x * p.efl)).abs() < 1e-12, "radiance {:?}", e.radiance);
    // The anamorphic lens keeps its squeeze at close focus.
    let azu = rig_at(LENSES[1], 330.0);
    let q = paraxial_trace(&azu.lens, 550.0).unwrap();
    let k = image_scale(&azu, None).unwrap();
    assert!(k[0] > q.efl_x && k[1] > q.efl && ((k[1] / k[0]) / (q.efl / q.efl_x) - 1.0).abs() < 0.01, "AZU scale {k:?}, efl [{}, {}]", q.efl_x, q.efl);
}
