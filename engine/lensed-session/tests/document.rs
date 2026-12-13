// Scene documents through a session against lensed_pack::document: with the default options the session packs the scene pack_scene packs from load_scene_document, and each option changes what its comment says.
// Every session here is made with Session::deferred and never draws, so no test makes a GPU device.

use std::path::{Path, PathBuf};

use exr::prelude::*;
use lensed_pack::document::load_scene_document;
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::pack_scene;
use lensed_session::{DocumentOptions, Session};
use serde_json::{json, Value};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-session-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn dgauss() -> Value {
    serde_json::from_str(&std::fs::read_to_string(root().join("lenses/dgauss.50mm.json")).unwrap()).unwrap()
}

fn write(path: &Path, doc: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(doc).unwrap()).unwrap();
}

// The window plate scene of engine/lensed-cli/tests/render_scene.rs : the plate as a float EXR file beside a scene document whose emitters are extracted from it.
fn window_scene(dir: &Path, frame: Value) -> PathBuf {
    let scene = gate::scene("plate", &dgauss(), &STAGE_FLAGS, 512, 3).unwrap();
    let plate = scene.plate.as_ref().unwrap();
    let (w, h) = (plate.width as usize, plate.height as usize);
    let channel = |c: usize| AnyChannel::new(["R", "G", "B"][c], FlatSamples::F32(plate.data.iter().skip(c).step_by(3).copied().collect()));
    let layer = Layer::new((w, h), LayerAttributes::default(), Encoding::SMALL_LOSSLESS, AnyChannels::sort(vec![channel(0), channel(1), channel(2)].into()));
    Image::from_layer(layer).write().to_file(dir.join("window.exr")).unwrap();
    let doc = json!({
        "lensed": 1,
        "kind": "scene",
        "name": "window plate",
        "rig": scene.rig.to_value(),
        "inputs": { "plate": { "path": "window.exr", "colorspace": "linear_rec709" } },
        "emitters": { "mode": "extracted", "manual": [], "track": null },
        "frame": frame,
        "view": { "exposure": 0, "layers": null },
    });
    let path = dir.join("window.lensedscene.json");
    write(&path, &doc);
    path
}

// A scene with two manual emitters, one of them on, and its rig named by a relative path.
fn manual_scene(dir: &Path, rig: &Value, frame: Value) -> PathBuf {
    write(&dir.join("rig.json"), rig);
    let doc = json!({
        "lensed": 1,
        "kind": "scene",
        "name": "manual",
        "rig": { "path": "rig.json" },
        "emitters": { "mode": "manual", "manual": [
            { "on": false, "xDeg": 1, "yDeg": 2, "intensity": 10, "sizeDeg": 0.2, "spectrum": "smooth" },
            { "on": true, "xDeg": 6, "yDeg": 4, "intensity": 24, "sizeDeg": 0.3, "spectrum": "smooth" },
        ], "track": null },
        "frame": frame,
        "view": { "exposure": 0, "layers": null },
    });
    let path = dir.join("manual.lensedscene.json");
    write(&path, &doc);
    path
}

#[test]
fn default_options_pack_the_scene_of_load_scene_document() {
    let dir = work_dir("default");
    for (path, frame) in
        [(window_scene(&dir, json!(3)), None), (manual_scene(&dir, &dgauss(), Value::Null), None), (manual_scene(&dir, &dgauss(), json!(5)), Some(9))]
    {
        let want = serde_json::to_string(&pack_scene(&load_scene_document(&path, frame).unwrap()).unwrap()).unwrap();
        let mut session = Session::deferred(None, false);
        session.load_scene_document(&path, &DocumentOptions { frame, ..Default::default() }).unwrap();
        let got = serde_json::to_string(&session.pack().unwrap()).unwrap();
        assert!(want == got, "{}: the session's packed scene differs", path.display());
    }
}

#[test]
fn errors_read_as_those_of_load_scene_document() {
    let dir = work_dir("errors");
    let missing = dir.join("absent.lensedscene.json");
    let not_scene = dir.join("rig.lensedscene.json");
    write(&not_scene, &dgauss());
    let bad_rig = manual_scene(&dir, &json!({ "lens": 3 }), Value::Null);
    for path in [missing, not_scene, bad_rig] {
        let want = load_scene_document(&path, None).unwrap_err().to_string();
        let got = Session::deferred(None, false).load_scene_document(&path, &DocumentOptions::default()).unwrap_err();
        assert_eq!(want, got);
    }
}

#[test]
fn base_replaces_the_scene_folder() {
    let dir = work_dir("base");
    let other = dir.join("elsewhere");
    std::fs::create_dir_all(&other).unwrap();
    let path = manual_scene(&dir, &dgauss(), Value::Null);
    let mut wide = dgauss();
    wide["name"] = json!("elsewhere rig");
    write(&other.join("rig.json"), &wide);
    let mut session = Session::deferred(None, false);
    session.load_scene_document(&path, &DocumentOptions::default()).unwrap();
    assert_eq!(session.rig().unwrap().name, dgauss()["name"].as_str().unwrap());
    session.load_scene_document(&path, &DocumentOptions { base: Some(other), ..Default::default() }).unwrap();
    assert_eq!(session.rig().unwrap().name, "elsewhere rig");
}

#[test]
fn default_frame_applies_to_a_scene_without_a_frame() {
    let dir = work_dir("frame");
    let mut session = Session::deferred(None, false);
    let none = manual_scene(&dir, &dgauss(), Value::Null);
    session.load_scene_document(&none, &DocumentOptions::default()).unwrap();
    assert_eq!(session.frame(), 0);
    session.load_scene_document(&none, &DocumentOptions { default_frame: Some(1), ..Default::default() }).unwrap();
    assert_eq!(session.frame(), 1);
    session.load_scene_document(&none, &DocumentOptions { default_frame: Some(1), frame: Some(7), ..Default::default() }).unwrap();
    assert_eq!(session.frame(), 7);
    let five = manual_scene(&dir, &dgauss(), json!(5));
    session.load_scene_document(&five, &DocumentOptions { default_frame: Some(1), ..Default::default() }).unwrap();
    assert_eq!(session.frame(), 5);
}

#[test]
fn forced_switches_turn_the_primary_and_the_ghosts_on() {
    let dir = work_dir("forced");
    let mut rig = dgauss();
    rig["render"]["primary"] = json!(false);
    rig["render"]["ghosts"] = json!(false);
    let path = manual_scene(&dir, &rig, Value::Null);
    let mut session = Session::deferred(None, false);
    session.load_scene_document(&path, &DocumentOptions::default()).unwrap();
    let render = &session.rig().unwrap().render;
    assert!(!render.primary && !render.ghosts);
    session.load_scene_document(&path, &DocumentOptions { force_primary_ghosts: true, ..Default::default() }).unwrap();
    let render = &session.rig().unwrap().render;
    assert!(render.primary && render.ghosts);
}

#[test]
fn sensor_from_plate_and_track_change_the_extraction() {
    let dir = work_dir("plate");
    let path = window_scene(&dir, json!(3));
    let mut session = Session::deferred(None, false);
    session.load_scene_document(&path, &DocumentOptions::default()).unwrap();
    let (cols, rows) = (session.plate().unwrap().width, session.plate().unwrap().height);
    assert!(!session.emitters().is_empty());
    assert!(session.emitters().iter().all(|e| e.track_id.is_none()));
    // The rig's sensor is larger than the plate, and the default leaves it as the rig holds it.
    let rig = session.scene_rig().unwrap();
    assert_ne!((rig.sensor.cols, rig.sensor.rows), (cols, rows));
    session.load_scene_document(&path, &DocumentOptions { sensor_from_plate: true, ..Default::default() }).unwrap();
    let sized = session.scene_rig().unwrap();
    assert_eq!((sized.sensor.cols, sized.sensor.rows), (cols, rows));
    session.load_scene_document(&path, &DocumentOptions { track: true, ..Default::default() }).unwrap();
    assert!(!session.emitters().is_empty());
    assert!(session.emitters().iter().all(|e| e.track_id.is_some()));
}

// The inputs lensed render --rig --plate sets one by one pack as the scene input built from the same calls by hand.
#[test]
fn a_rig_with_a_plate_file_packs_as_the_scene_input_built_by_hand() {
    use lensed_pack::plate::{read_plate, PlateOptions};
    let dir = work_dir("rig");
    window_scene(&dir, json!(3));
    let rig = gate::scene("plate", &dgauss(), &STAGE_FLAGS, 512, 3).unwrap().rig;
    assert_eq!(rig.sources.mode, "luminance");
    let options = PlateOptions { layer: None, colorspace: Some("linear_rec709".into()) };
    let plate = read_plate(&dir.join("window.exr"), &options, rig.working_space()).unwrap().image;
    let emitters = lensed_core::emitters_from_luminance(&plate.view(), &rig).unwrap();
    let source = json!({ "rig": "rig.json", "generator": "lensed" });
    let input = lensed_pack::SceneInput { depth_plate: None,
        rig: rig.clone(),
        emitters,
        plate: Some(plate),
        frame: 4,
        source: source.clone(),
        options: Default::default(),
        images: Default::default(),
    };
    let want = serde_json::to_string(&pack_scene(&input).unwrap()).unwrap();
    let mut session = Session::deferred(None, false);
    session.set_rig(rig);
    session.read_plate(&dir.join("window.exr"), &options).unwrap();
    session.extract_emitters(-1.0, false).unwrap();
    session.set_frame(4).unwrap();
    session.set_source(source);
    let got = serde_json::to_string(&session.pack().unwrap()).unwrap();
    assert!(want == got, "the session's packed scene differs");
}

// A rig that names a texture image is an error of the session, which decodes no texture images.
#[test]
fn a_rig_that_names_a_texture_image_is_an_error() {
    let mut session = Session::deferred(None, false);
    session.set_rig(gate::scene("textured", &dgauss(), &STAGE_FLAGS, 512, 3).unwrap().rig);
    session.set_emitters(vec![gate::emitter_at(6.0, 4.0, 0.3, 24.0)]);
    let err = session.pack().unwrap_err();
    assert!(err.contains("texture images are not decoded by this host"), "{err}");
}

// With a texture root the session reads the images a rig names and packs the scene lensed_pack packs with them.
#[test]
fn a_texture_root_reads_the_images_the_rig_names() {
    let input = gate::scene_with_images("textured", &dgauss(), &STAGE_FLAGS, 512, 3, &root()).unwrap();
    let want = serde_json::to_string(&pack_scene(&input).unwrap()).unwrap();
    let mut session = Session::deferred(None, false);
    session.set_texture_root(Some(root()));
    session.set_rig(input.rig.clone());
    session.set_emitters(input.emitters.clone());
    session.set_frame(input.frame).unwrap();
    session.set_source(input.source.clone());
    let got = serde_json::to_string(&session.pack().unwrap()).unwrap();
    assert!(want == got, "the session's packed scene differs");
}
