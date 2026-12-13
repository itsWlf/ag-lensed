// A scene file saved and opened by the shell's file commands draws the same native viewport frame (docs/APP.md, Scene files; docs/SCENE.md, Scene files).
// The scene holds an EXR plate, the same file as a depth layer, depth of field at quality low, and a lookalike lens; it is written as lensed_file_write writes (FilesState::may_write, write_atomic) and read as lensed_file_open_dialog reads (read_opened).
// The footage is found again from the scene file's folder, as host/web/io/scenefile.js resolveFiles finds it, and a fresh renderer draws the reopened scene.
// The Save and Open dialogs themselves are not driven.
use std::path::{Path, PathBuf};

use app_lib::files::{FilesState, read_opened, write_atomic};
use app_lib::native::render::{Renderer, plate_from_bytes};
use app_lib::native::viewport::{ScenePatch, ViewRequest};
use exr::prelude::*;
use serde_json::{Value, json};

const W: usize = 192;
const H: usize = 108;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn view() -> ViewRequest {
    serde_json::from_value(json!({ "exposure": 0, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": W, "height": H })).unwrap()
}

fn patch(v: Value) -> ScenePatch {
    serde_json::from_value(v).unwrap()
}

// A plate with a depth channel: a bright square on a gray ramp, the square at 1.2 m and the rest at 4 m.
fn write_plate(path: &Path) {
    let n = W * H;
    let lit = |i: usize| {
        let (x, y) = (i % W, i / W);
        (x > W / 3 && x < W / 2 && y > H / 3 && y < 2 * H / 3) as u8 as f32
    };
    let r = |i: usize| 0.1 + 0.4 * (i % W) as f32 / W as f32 + 20.0 * lit(i);
    let g = |i: usize| 0.2 + 10.0 * lit(i);
    let b = |i: usize| 0.3 * (i / W) as f32 / H as f32 + 5.0 * lit(i);
    let z = |i: usize| if lit(i) > 0.0 { 1.2 } else { 4.0 };
    let channel = |name: &str, f: &dyn Fn(usize) -> f32| AnyChannel::new(name, FlatSamples::F32((0..n).map(f).collect()));
    let channels = vec![channel("R", &r), channel("G", &g), channel("B", &b), channel("A", &|_| 1.0), channel("Z", &z)];
    Image::from_layer(Layer::new((W, H), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(channels.into()))).write().to_file(path).unwrap();
}

// The plate's RGB as the page sends it to lensed_view_plate: little endian float32, rows top first.
fn plate_bytes(path: &Path) -> (u32, u32, Vec<u8>) {
    let image = read_all_flat_layers_from_file(path).unwrap();
    let layer = &image.layer_data[0];
    let size = layer.size;
    let get = |name: &str| layer.channel_data.list.iter().find(|c| c.name.to_string() == name).unwrap().sample_data.values_as_f32().collect::<Vec<f32>>();
    let (r, g, b) = (get("R"), get("G"), get("B"));
    let mut out = Vec::with_capacity(size.0 * size.1 * 12);
    for i in 0..size.0 * size.1 {
        for v in [r[i], g[i], b[i]] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    (size.0 as u32, size.1 as u32, out)
}

// Draws a scene document's rig, depth layers, and plate in a fresh renderer, or None when the native engine does not start.
fn draw(scene: &Value) -> Option<Vec<u8>> {
    let mut r = Renderer::new(repo());
    r.viewport.set_scene(&patch(json!({ "rig": scene["rig"], "emitters": [], "frame": scene["frame"] }))).expect("scene");
    r.viewport.set_depth(Some(scene["inputs"]["depth"].clone())).expect("depth layers");
    let (w, h, bytes) = plate_bytes(Path::new(scene["inputs"]["plate"]["path"].as_str().unwrap()));
    r.viewport.set_plate(Some(plate_from_bytes(w, h, &bytes).expect("plate")));
    match r.view_frame(&view()) {
        Ok(f) => Some(f.rgba),
        Err(err) if err.message.contains("adapter") => None,
        Err(err) => panic!("frame: {}", err.message),
    }
}

#[test]
fn a_saved_scene_reopens_and_draws_the_same_frame() {
    let root = std::env::temp_dir().join(format!("lensed-app-scenefile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let shot = root.join("shot");
    std::fs::create_dir_all(&shot).unwrap();
    let plate = shot.join("plate_depth.exr");
    write_plate(&plate);
    let plate_path = plate.to_string_lossy().replace('\\', "/");

    let mut rig: Value = serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/lookalike/arri-signature/arri-signature.47mm.json")).unwrap()).unwrap();
    rig["sensor"]["cols"] = json!(W);
    rig["sensor"]["rows"] = json!(H);
    rig["sensor"]["height"] = json!(36.0 * H as f64 / W as f64);
    rig["sensor"]["focusDistanceMm"] = json!(1200.0);
    rig["iris"]["fNumber"] = json!(2.0);
    rig["render"]["wavelengths"] = json!(3);
    rig["depthOfField"] = json!({ "enabled": true, "quality": "low", "plateOverscan": 0, "plateFocalMm": 0 });
    let scene_path = shot.join("shot.lensedscene.json");
    // The scene as app.js sceneDocument({file: true}) and withFileTable write it.
    let scene = json!({
        "lensed": 1,
        "kind": "scene",
        "name": "shot",
        "rig": rig,
        "inputs": {
            "plate": { "path": plate_path, "colorspace": "linear" },
            "depth": { "layers": [{ "path": plate_path, "depthChannel": "Z" }], "depthUnit": "m", "first": 1, "last": 1 },
        },
        "emitters": { "mode": "manual", "manual": [], "track": null, "plate": true, "enabled": true },
        "frame": 1,
        "view": { "exposure": 0, "layers": null, "display": "rolloff", "desqueeze": true },
        "files": [
            { "field": "/inputs/plate/path", "path": plate_path, "relative": "plate_depth.exr" },
            { "field": "/inputs/depth/layers/0/path", "path": plate_path, "relative": "plate_depth.exr" },
        ],
    });
    let Some(before) = draw(&scene) else {
        println!("skipped: the native engine did not start");
        return;
    };

    // Save: only the path chosen in the Save dialog is written.
    let state = FilesState::default();
    assert!(!state.may_write(&scene_path));
    state.choose(&scene_path);
    assert!(state.may_write(&scene_path));
    let text = serde_json::to_string_pretty(&scene).unwrap() + "\n";
    assert_eq!(write_atomic(&scene_path, &text).unwrap(), text.len() as u64);

    // The shot folder moves; the scene finds its footage beside it by the relative paths of its file table.
    let moved = root.join("moved shot");
    std::fs::rename(&shot, &moved).unwrap();
    let opened = read_opened(&moved.join("shot.lensedscene.json")).expect("open");
    let mut back: Value = serde_json::from_str(opened.text.as_deref().unwrap()).unwrap();
    assert_eq!(back["rig"]["depthOfField"]["quality"], "low");
    let found = moved.join(back["files"][0]["relative"].as_str().unwrap());
    assert!(found.is_file() && !Path::new(&plate_path).exists());
    let found = found.to_string_lossy().replace('\\', "/");
    back["inputs"]["plate"]["path"] = json!(found);
    back["inputs"]["depth"]["layers"][0]["path"] = json!(found);
    let after = draw(&back).expect("the native engine started once");

    // The two frames agree within the run to run noise of the GPU's float32 sums: a code value on a pixel at most, on few pixels.
    let differ = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    let worst = before.iter().zip(&after).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
    let lit = before.iter().enumerate().filter(|(i, v)| i % 4 != 3 && **v > 0).count();
    println!("{differ} of {} bytes differ, by at most {worst}; {lit} color bytes above 0", before.len());
    assert_eq!(before.len(), after.len());
    assert!(lit > before.len() / 2, "the frame is mostly black: {lit} of {} color bytes above 0", before.len() / 4 * 3);
    assert!(worst <= 1 && differ * 1000 <= before.len(), "{differ} bytes differ, by at most {worst}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_failed_save_keeps_the_scene_file() {
    let dir = std::env::temp_dir().join(format!("lensed-app-savefail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let names = |d: &Path| {
        let mut v: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    };
    // A read only scene file is not replaced, and no temporary file is left beside it.
    let locked = dir.join("locked.lensedscene.json");
    std::fs::write(&locked, "old").unwrap();
    let mut perms = std::fs::metadata(&locked).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&locked, perms.clone()).unwrap();
    let result = write_atomic(&locked, "new");
    if cfg!(windows) {
        assert!(result.is_err(), "a read only file was replaced");
        assert_eq!(std::fs::read_to_string(&locked).unwrap(), "old");
    }
    assert_eq!(names(&dir), vec!["locked.lensedscene.json".to_string()]);
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&locked, perms).unwrap();
    // A path into a folder that does not exist writes nothing.
    assert!(write_atomic(&dir.join("gone").join("a.lensedscene.json"), "x").is_err());
    assert!(!dir.join("gone").exists());
    assert_eq!(names(&dir), vec!["locked.lensedscene.json".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}
