// A session takes the inputs of the camera of the scene lights it is given, under the host's own inputs, and the rig's camera channels follow them (docs/schema/animation.md).
// The Zoom-Nikkor of US 4,452,513 follows a camera's focal length, focus distance, and f-number; no test makes a GPU device.

use lensed_core::scene_lights::SceneLights;
use lensed_core::{paraxial_trace, Lens};
use lensed_session::Session;
use serde_json::{json, Value};

fn zoom_nikkor() -> Value {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join("lenses/zoom-nikkor-1981.80mm.json")).unwrap()).unwrap()
}

// A scene of one light in front of a camera of the focal length, focus distance in stage units, and f-number given, on a stage of 0.01 meters per unit.
fn scene(focal: f64, focus: f64, f_number: f64) -> SceneLights {
    SceneLights::from_json(&format!(
        r#"{{"camera": {{"cameraToWorld": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1], "focalLengthMm": {focal}, "horizontalApertureMm": 36, "focusDistance": {focus}, "fNumber": {f_number}}}, "metersPerUnit": 0.01, "metersPerUnitAuthored": true, "lights": [{{"path": "/l", "type": "SphereLight", "position": [0, 0, -500], "radius": 2}}]}}"#
    ))
    .unwrap()
}

fn efl(session: &Session) -> f64 {
    let lens: &Lens = &session.rig().unwrap().lens;
    paraxial_trace(lens, 550.0).unwrap().efl.abs()
}

#[test]
fn the_rig_follows_the_scene_camera_and_the_host_inputs_over_it() {
    let mut doc = zoom_nikkor();
    doc["sensor"]["z"] = json!("auto");
    doc["animation"] = json!({ "channels": [
        { "path": "lens.zoom.position", "source": "input", "input": "focalLength", "solve": "focalLength" },
        { "path": "sensor.focusDistanceMm", "source": "input", "input": "focusDistance" },
        { "path": "iris.fNumber", "source": "input", "input": "fNumber" },
    ] });
    let mut session = Session::deferred(None, false);
    session.set_rig_json(&doc.to_string()).unwrap();
    session.set_scene_lights(&scene(150.0, 300.0, 5.6)).unwrap();
    let rig = session.rig().unwrap().clone();
    assert!((efl(&session) - 150.0).abs() < 1e-3, "the zoom follows the camera's focal length: {}", efl(&session));
    // 300 stage units of 10 mm.
    assert!((rig.sensor.focus_distance_mm - 3000.0).abs() < 1e-9);
    assert_eq!(rig.iris.f_number, 5.6);
    // The same camera again leaves the rig as it is; a new focal length moves the zoom.
    session.set_scene_lights(&scene(150.0, 300.0, 5.6)).unwrap();
    assert_eq!(session.rig().cloned(), Some(rig));
    session.set_scene_lights(&scene(100.0, 300.0, 5.6)).unwrap();
    assert!((efl(&session) - 100.0).abs() < 1e-3);
    // The host's input takes the place of the camera's.
    session.set_inputs(r#"{"fNumber": 2.8}"#).unwrap();
    assert_eq!(session.rig().unwrap().iris.f_number, 2.8);
    session.set_inputs("null").unwrap();
    assert_eq!(session.rig().unwrap().iris.f_number, 5.6);
}
