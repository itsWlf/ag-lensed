// The session evaluates the rig's animation section at its frame and inputs, and normalizes the rig again only when an animated value changed (docs/schema/animation.md).
// No test makes a GPU device.

use lensed_session::Session;
use serde_json::{json, Value};

fn zoom_nikkor() -> Value {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join("lenses/zoom-nikkor-1981.80mm.json")).unwrap()).unwrap()
}

// The gap after surface 4, which the zoom and the focus both move.
fn gap(session: &Session) -> f64 {
    session.rig().unwrap().lens.surfaces[4].thickness
}

#[test]
fn a_frame_changes_the_rig_only_when_an_animated_value_changes() {
    let mut doc = zoom_nikkor();
    doc["animation"] = json!({ "channels": [
        { "path": "lens.zoom.position", "source": "keys", "keys": [{ "frame": 10, "value": 0 }, { "frame": 20, "value": 1 }] },
    ] });
    let mut session = Session::deferred(None, false);
    session.set_frame(1).unwrap();
    session.set_rig_json(&doc.to_string()).unwrap();
    assert_eq!(session.animated(), [("lens.zoom.position".to_string(), 0.0)]);
    let wide = gap(&session);
    // Frames 1 to 10 hold the first key: the rig is the same rig, and the frame alone marks the scene changed.
    let before = session.rig().cloned();
    session.pack().unwrap();
    session.set_frame(10).unwrap();
    assert_eq!(session.rig().cloned(), before);
    assert_eq!(gap(&session), wide);
    // Between the keys the prescription moves with the frame.
    session.set_frame(15).unwrap();
    assert_eq!(session.animated(), [("lens.zoom.position".to_string(), 0.5)]);
    let middle = gap(&session);
    assert!(middle > wide + 1.0, "the first gap opens through the zoom: {wide} to {middle}");
    session.set_frame(20).unwrap();
    let tele = gap(&session);
    assert!(tele > middle + 1.0, "{middle} to {tele}");
    session.set_frame(30).unwrap();
    assert_eq!(gap(&session), tele);
    // Back at a frame drawn before, the rig is the rig of that frame.
    session.set_frame(5).unwrap();
    assert_eq!(session.rig().cloned(), before);
}

#[test]
fn an_input_channel_follows_the_host_and_waits_for_its_input() {
    let mut doc = zoom_nikkor();
    doc["sensor"]["z"] = json!("auto");
    doc["sensor"]["focusDistanceMm"] = json!(5000);
    doc["animation"] = json!({ "channels": [{ "path": "sensor.focusDistanceMm", "source": "input", "input": "focusDistance", "scale": 1000 }] });
    let mut session = Session::deferred(None, false);
    session.set_rig_json(&doc.to_string()).unwrap();
    // Without the input the field keeps the document's value.
    assert!(session.animated().is_empty());
    assert_eq!(session.rig().unwrap().sensor.focus_distance_mm, 5000.0);
    let far = gap(&session);
    session.set_inputs(r#"{"focusDistance": 1.5}"#).unwrap();
    assert_eq!(session.rig().unwrap().sensor.focus_distance_mm, 1500.0);
    assert!(gap(&session) > far, "the first group moves forward to focus closer");
    // The same inputs again change nothing, and a value the rig cannot take leaves the inputs before it.
    let before = session.rig().cloned();
    session.set_inputs(r#"{"focusDistance": 1.5}"#).unwrap();
    assert_eq!(session.rig().cloned(), before);
    assert!(session.set_inputs(r#"{"focusDistance": -1}"#).is_err());
    assert_eq!(session.rig().cloned(), before);
    session.set_inputs("null").unwrap();
    assert_eq!(session.rig().unwrap().sensor.focus_distance_mm, 5000.0);
}
