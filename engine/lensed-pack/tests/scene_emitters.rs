// The emitters of a scene document (lensed_pack::document::scene_input) follow the app's sources pane (host/web/panes/hostSources.js emittedSources): the plate's sources when emitters.plate is on, then the manual sources that are on.
// A scene shaped as the app saves it (emitters.mode "manual" with emitters.plate) and one with emitters.mode "extracted" are read here from an EXR plate with two bright spots.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use exr::prelude::*;
use lensed_pack::document::scene_input;
use serde_json::{json, Value};

const W: usize = 64;
const H: usize = 48;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("lensed-pack-scene-emitters-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

// Writes a plate file of its own per call (tests run in parallel): black with two spots of 3 by 3 pixels, one at 50 and one at 20, far above the rig's threshold.
fn plate() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = dir().join(format!("plate{}.exr", NEXT.fetch_add(1, Ordering::Relaxed)));
    let value = |i: usize| {
        let (c, r) = (i % W, i / W);
        if (40..43).contains(&c) && (20..23).contains(&r) {
            50.0
        } else if (10..13).contains(&c) && (30..33).contains(&r) {
            20.0
        } else {
            0.0
        }
    };
    let channel = |name: &str| AnyChannel::new(name, FlatSamples::F32((0..W * H).map(value).collect()));
    let layer =
        Layer::new((W, H), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(vec![channel("R"), channel("G"), channel("B")].into()));
    Image::from_layer(layer).write().to_file(&path).unwrap();
    path
}

// The Double Gauss rig inline, with sources.mode set to `mode`.
fn rig(mode: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../lenses/dgauss.50mm.json");
    let mut rig: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    rig["sources"]["mode"] = json!(mode);
    rig
}

fn manual(on: bool) -> Value {
    json!({ "on": on, "xDeg": 4.5, "yDeg": 2.5, "intensity": 200000, "sizeDeg": 0.1 })
}

// A scene as the app saves it: emitters.mode "manual", the Plate sources switch in emitters.plate, the manual source in emitters.manual[0].
fn app_scene(mode: &str, inputs: Value, plate_on: bool, manual_on: bool) -> Value {
    json!({
        "lensed": 1,
        "kind": "scene",
        "name": "app scene",
        "rig": rig(mode),
        "inputs": inputs,
        "emitters": { "mode": "manual", "manual": [manual(manual_on)], "track": null, "plate": plate_on, "enabled": true },
    })
}

fn plate_inputs() -> Value {
    json!({ "plate": { "path": plate().to_str().unwrap(), "colorspace": "linear_rec709" } })
}

fn emitters(scene: &Value) -> Vec<lensed_core::Emitter> {
    scene_input(scene, &dir(), None).unwrap().emitters
}

fn refused(scene: &Value) -> String {
    match scene_input(scene, &dir(), None) {
        Ok(input) => panic!("rendered {} emitters in place of refusing", input.emitters.len()),
        Err(e) => e.to_string(),
    }
}

// The plate's sources of an "extracted" scene: the reference the app shaped scenes are compared with.
fn extracted() -> Vec<lensed_core::Emitter> {
    let scene = json!({
        "lensed": 1,
        "kind": "scene",
        "rig": rig("luminance"),
        "inputs": plate_inputs(),
        "emitters": { "mode": "extracted", "manual": [], "track": null },
    });
    emitters(&scene)
}

#[test]
fn an_extracted_scene_gives_the_plate_sources() {
    let list = extracted();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|e| e.manual_index.is_none()));
}

#[test]
fn an_app_scene_with_the_plate_on_gives_the_plate_sources() {
    let want = extracted();
    let got = emitters(&app_scene("luminance", plate_inputs(), true, false));
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(&want) {
        assert_eq!(g.dir, w.dir);
        assert_eq!(g.radiance, w.radiance);
        assert_eq!(g.angular_radius, w.angular_radius);
    }
}

#[test]
fn an_app_scene_with_the_plate_off_and_no_manual_source_gives_none() {
    assert!(emitters(&app_scene("luminance", plate_inputs(), false, false)).is_empty());
}

#[test]
fn an_app_scene_with_the_plate_and_the_manual_source_gives_both() {
    let got = emitters(&app_scene("luminance", plate_inputs(), true, true));
    assert_eq!(got.len(), extracted().len() + 1);
    assert_eq!(got.last().unwrap().manual_index, Some(0));
    assert!(got[..got.len() - 1].iter().all(|e| e.manual_index.is_none()));
}

#[test]
fn an_app_scene_with_the_manual_source_alone_gives_it_alone() {
    let got = emitters(&app_scene("luminance", plate_inputs(), false, true));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].manual_index, Some(0));
}

#[test]
fn an_app_scene_with_the_sources_switch_off_gives_none() {
    let mut scene = app_scene("luminance", plate_inputs(), true, true);
    scene["emitters"]["enabled"] = json!(false);
    assert!(emitters(&scene).is_empty());
}

#[test]
fn an_app_scene_with_the_plate_on_and_no_input_gives_the_manual_source() {
    let got = emitters(&app_scene("luminance", Value::Null, true, true));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].manual_index, Some(0));
}

#[test]
fn sources_the_sidecar_reads_are_refused_when_the_plate_is_on() {
    for mode in ["usd", "luminance+usd", "position"] {
        for inputs in [plate_inputs(), Value::Null] {
            let message = refused(&app_scene(mode, inputs, true, true));
            assert!(message.contains(&format!("sources.mode \"{mode}\" needs the sidecar")), "{mode}: {message}");
        }
    }
}

#[test]
fn sources_the_sidecar_reads_are_not_asked_for_with_the_plate_off() {
    for mode in ["usd", "luminance+usd", "position"] {
        let got = emitters(&app_scene(mode, plate_inputs(), false, true));
        assert_eq!(got.len(), 1, "{mode}");
        assert_eq!(got[0].manual_index, Some(0));
    }
}
