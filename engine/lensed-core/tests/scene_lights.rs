//! Pins lensed_core::scene_lights to emitters_from_lights in host/py/lensed_host/sources.py: every expected emitter was produced by dump_scene_lights_fixture.py.

use std::path::PathBuf;

use lensed_core::scene_lights::{emitters_from_scene_lights, stage_unit_to_mm, SceneLights};
use lensed_core::Rig;
use serde_json::Value;

const TOLERANCE: f64 = 1e-9;

fn fixture() -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("scene_lights.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str::<Value>(&text).unwrap().as_array().unwrap().clone()
}

// Merges a patch into a JSON value, objects key by key and everything else by replacement.
fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, v) in p {
                merge(t.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}

fn rig_with(patch: &Value) -> Rig {
    let mut v = Rig::default_normalized().to_value();
    merge(&mut v, patch);
    Rig::from_value(&v).unwrap_or_else(|e| panic!("rig: {e}"))
}

// Whether a is within TOLERANCE of b relative to the larger of |b| and 1.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOLERANCE * b.abs().max(1.0)
}

#[test]
fn scene_lights_match_the_python_mapping() {
    let cases = fixture();
    assert!(cases.len() >= 13, "found {} cases", cases.len());
    let mut worst = (0.0f64, String::new());
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let scene: SceneLights = serde_json::from_value(case["scene"].clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let rig = rig_with(&case["rig"]);
        let unit = stage_unit_to_mm(&scene, &rig);
        assert!(close(unit, case["unitToMm"].as_f64().unwrap()), "{name}: sceneUnitToMm {unit}");
        let got = emitters_from_scene_lights(&scene, &rig).unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = case["expected"].as_array().unwrap();
        let paths = |list: Vec<Option<&str>>| list.into_iter().map(|p| p.unwrap_or("").to_string()).collect::<Vec<_>>();
        assert_eq!(
            paths(got.iter().map(|e| e.light_path.as_deref()).collect()),
            paths(want.iter().map(|e| e["lightPath"].as_str()).collect()),
            "{name}: emitters or their order differ"
        );
        for (k, (g, w)) in got.iter().zip(want).enumerate() {
            let mut check = |label: &str, a: f64, b: &Value| {
                let b = b.as_f64().unwrap();
                assert!(close(a, b), "{name} emitter {k} {label}: {a} != {b}");
                let err = (a - b).abs() / b.abs().max(1.0);
                if err > worst.0 {
                    worst = (err, format!("{name} emitter {k} {label}"));
                }
            };
            for i in 0..3 {
                check("dir", g.dir[i], &w["dir"][i]);
                check("radiance", g.radiance[i], &w["radiance"][i]);
            }
            check("distanceMm", g.distance_mm.unwrap(), &w["distanceMm"]);
            check("angularRadius", g.angular_radius, &w["angularRadius"]);
        }
    }
    println!("scene lights: {} cases, max relative error {:e} ({})", cases.len(), worst.0, worst.1);
}

#[test]
fn emitters_serialize_with_their_light_path() {
    let case = &fixture()[0];
    let scene: SceneLights = serde_json::from_value(case["scene"].clone()).unwrap();
    let got = emitters_from_scene_lights(&scene, &rig_with(&case["rig"])).unwrap();
    let first = serde_json::to_value(&got[0]).unwrap();
    assert_eq!(first["lightPath"], case["expected"][0]["lightPath"]);
    assert!(first.get("pixel").is_none());
}

#[test]
fn a_scene_without_a_camera_is_an_error() {
    let scene =
        SceneLights::from_json(r#"{"camera": null, "lights": [], "metersPerUnit": 0.01, "metersPerUnitAuthored": false, "upAxis": "Y", "timeCode": null}"#)
            .unwrap();
    let err = emitters_from_scene_lights(&scene, &Rig::default_normalized()).unwrap_err();
    assert!(err.0.contains("no camera"), "{err}");
    assert!(SceneLights::from_json(r#"{"camera": {"cameraToWorld": [1, 0, 0]}, "lights": []}"#).is_err());
    let missing =
        SceneLights::from_json(r#"{"camera": {"cameraToWorld": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1]}, "lights": [{"path": "/sun", "type": "DistantLight"}]}"#)
            .unwrap();
    let err = emitters_from_scene_lights(&missing, &Rig::default_normalized()).unwrap_err();
    assert!(err.0.contains("/sun") && err.0.contains("direction"), "{err}");
}

fn occlusion_scene(extra: &str) -> SceneLights {
    SceneLights::from_json(&format!(
        r#"{{"camera": {{"cameraToWorld": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1]}}, "metersPerUnit": 0.01, "metersPerUnitAuthored": true, "lights": [{{"path": "/l", "type": "SphereLight", "position": [0, 0, -100], "radius": 3 {extra}}}]}}"#
    ))
    .unwrap()
}

#[test]
fn visible_fraction_scales_the_radius_and_visible_position_moves_the_emitter() {
    let rig = Rig::default_normalized();
    let base = emitters_from_scene_lights(&occlusion_scene(""), &rig).unwrap();
    let full = emitters_from_scene_lights(&occlusion_scene(r#", "visibleFraction": 1"#), &rig).unwrap();
    assert_eq!(base, full);
    let quarter = emitters_from_scene_lights(&occlusion_scene(r#", "visibleFraction": 0.25, "visiblePosition": [10, 0, -100]"#), &rig).unwrap();
    assert!(close(quarter[0].angular_radius, (30.0 / quarter[0].distance_mm.unwrap()).asin() * 0.5));
    assert_eq!(quarter[0].radiance, base[0].radiance);
    assert!(quarter[0].dir[0] > 0.0 && base[0].dir[0] == 0.0);
    let gone = emitters_from_scene_lights(&occlusion_scene(r#", "visibleFraction": 0"#), &rig).unwrap();
    assert!(gone.is_empty());
}
