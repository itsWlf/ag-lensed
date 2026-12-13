// Equivalence of the app's native render path with the browser export, on the Double Gauss test emitter scene: every artifact section on, one emitter at (6, 4) degrees, frame 3.
// The frame is rendered through Renderer::render_frame, the code the lensed_render_frame command runs, from the scene document and dialog options the page sends.
// The references are the browser's, written by tools/refs.mjs: tests/equiv/app.browser.json, the sum and peak of every layer of the EXR that runRender (host/web/export/jobs.js) writes, and tests/equiv/emitter.js.json, the layer sums of renderLayers (docs/APP.md, Native render).
// Layer sums agree within 1e-4 relative; the noise layer is excepted, since its random numbers are hashed on the GPU and differ in the last bits between backends.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use app_lib::native::render::{FrameOptions, Renderer};
use serde_json::{Value, json};

const TOLERANCE: f64 = 1e-4;

const EXCEPTED: &[&str] = &["noise"];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        return 0.0;
    }
    (a - b).abs() / a.abs().max(b.abs()).max(1e-30)
}

// Sets a member of a JSON object at `path`, creating the objects on the way.
fn set(v: &mut Value, path: &[&str], value: Value) {
    let mut at = v;
    for k in &path[..path.len() - 1] {
        if !at.get(*k).is_some_and(Value::is_object) {
            at[*k] = json!({});
        }
        at = at.get_mut(*k).unwrap();
    }
    at[path[path.len() - 1]] = value;
}

// The Double Gauss rig of lenses/ with the primary image, the ghosts, and every artifact section on (sceneRig in tools/gatescenes.mjs).
fn rig_doc() -> Value {
    let text = std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).expect("lenses/dgauss.50mm.json");
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    set(&mut doc, &["render", "primary"], json!(true));
    set(&mut doc, &["render", "ghosts"], json!(true));
    set(&mut doc, &["render", "primarySource"], json!("emitters"));
    for section in [&["starburst"][..], &["glare"], &["lensBlur"], &["sensor", "bloom"], &["sensor", "halation"], &["sensor", "dust"]] {
        let mut path = section.to_vec();
        path.push("enabled");
        set(&mut doc, &path, json!(true));
    }
    for side in ["front", "rear"] {
        for k in ["dust", "scratches", "smudge", "haze"] {
            set(&mut doc, &["contamination", side, k, "enabled"], json!(true));
        }
    }
    for k in ["olpf", "mosaic", "noise", "grain", "highlights"] {
        set(&mut doc, &["sensor", k, "enabled"], json!(true));
    }
    // The dust and scratch parameters of the gate scenes (GATE_DUST, GATE_SCRATCHES, and GATE_SENSOR_DUST in tools/gatescenes.mjs), so the comparison does not move when the defaults are tuned.
    for side in ["front", "rear"] {
        for (k, v) in [("level", json!(500)), ("minSizeUm", json!(25))] {
            set(&mut doc, &["contamination", side, "dust", k], v);
        }
        for (k, v) in [
            ("count", json!(4)),
            ("lengthMm", json!(12)),
            ("widthUm", json!(10)),
            ("angleSpread", json!(20)),
            ("arcRadiusMm", json!(25)),
            ("strength", json!(0.6)),
        ] {
            set(&mut doc, &["contamination", side, "scratches", k], v);
        }
    }
    for (k, v) in [("level", json!(300)), ("minSizeUm", json!(8)), ("distanceMm", json!(2))] {
        set(&mut doc, &["sensor", "dust", k], v);
    }
    doc
}

// The scene document the page sends (core/scene.js) for this rig, with the test emitter emitterAt(6, 4, 0.3, 24) of tools/gatescenes.mjs in emitters.list.
fn scene() -> Value {
    let deg = std::f64::consts::PI / 180.0;
    let (tx, ty) = ((6.0 * deg).tan(), (4.0 * deg).tan());
    let l = (tx * tx + ty * ty + 1.0).sqrt();
    json!({
        "lensed": 1,
        "kind": "scene",
        "name": "",
        "rig": rig_doc(),
        "inputs": null,
        "emitters": {
            "mode": "manual",
            "manual": [],
            "track": null,
            "list": [{ "dir": [tx / l, ty / l, -1.0 / l], "distanceMm": 1e9, "radiance": [24.0, 24.0, 24.0], "angularRadius": 0.3 * deg }],
        },
        "frame": 3,
        "view": { "exposure": 0, "layers": null },
    })
}

// The dialog's options for a float EXR of the beauty frame, every layer, and every ghost.
fn options(dir: &Path, stats: bool) -> FrameOptions {
    let layers = json!({
        "primary": true, "plate": true, "ghosts": true, "barrel": true, "starburst": true, "glare": true, "contamination": true, "edgeScatter": true, "bloom": true, "halation": true, "dust": true, "response": true, "perGhost": "all",
    });
    FrameOptions {
        output_dir: dir.display().to_string(),
        pattern: "equivalence.%04d.exr".into(),
        file_type: Some("exr-float".into()),
        layers: layers.as_object().unwrap().clone(),
        frame_count: 1,
        stats,
        ..Default::default()
    }
}

// Sum of every layer of an EXR file over its R, G, and B channels, keyed by layer name ("" for the bare channels).
fn exr_sums(path: &Path) -> BTreeMap<String, f64> {
    use exr::prelude::*;
    let image = read().no_deep_data().largest_resolution_level().all_channels().first_valid_layer().all_attributes().from_file(path).expect("readable EXR");
    let mut sums = BTreeMap::new();
    for ch in &image.layer_data.channel_data.list {
        let name = ch.name.to_string();
        let layer = name.rsplit_once('.').map_or(String::new(), |(l, _)| l.to_string());
        let sum: f64 = ch.sample_data.values_as_f32().map(f64::from).sum();
        *sums.entry(layer).or_insert(0.0) += sum;
    }
    sums
}

fn render(dir: &Path, stats: bool) -> app_lib::native::render::FrameResult {
    let _ = std::fs::remove_dir_all(dir);
    let mut r = Renderer::new(repo());
    let mut messages = Vec::new();
    let result = r.render_frame(&scene(), &options(dir, stats), &|| false, &mut |p| messages.push(p.message)).expect("native render");
    assert!(messages.iter().all(|m| m.starts_with("native: ")), "every progress message names the native engine: {messages:?}");
    println!("{} ({} layers, render {:.1} ms, write {:.1} ms)", result.path, result.layers.len(), result.render_ms, result.write_ms);
    result
}

// The layer sums of the browser export's EXR (tests/equiv/app.browser.json), keyed as exr_sums keys them.
fn browser_sums() -> BTreeMap<String, f64> {
    let reference = repo().join("tests/equiv/app.browser.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&reference).unwrap_or_else(|e| panic!("{}: {e}", reference.display()))).unwrap();
    let layers = doc["layers"].as_object().expect("layers");
    layers.iter().map(|(k, v)| (if k == "beauty" { String::new() } else { k.clone() }, v["sum"].as_f64().expect("sum"))).collect()
}

// The EXR the command path writes against the EXR the browser export writes.
#[test]
fn native_exr_matches_the_browser_export() {
    let result = render(&std::env::temp_dir().join("lensed-native-exr"), false);
    let ours = exr_sums(Path::new(&result.path));
    let theirs = browser_sums();
    let (mut compared, mut worst, mut failures) = (0, 0.0f64, Vec::new());
    for (layer, b) in &theirs {
        if EXCEPTED.contains(&layer.as_str()) {
            continue;
        }
        let Some(a) = ours.get(layer) else {
            failures.push(format!("{layer}: missing from the native file"));
            continue;
        };
        let d = relative(*a, *b);
        compared += 1;
        worst = worst.max(d);
        println!("{:<24} native {a:>16.6} browser {b:>16.6} rel {d:.2e}", if layer.is_empty() { "beauty" } else { layer });
        if d > TOLERANCE {
            failures.push(format!("{layer}: native {a} browser {b} rel {d:.2e}"));
        }
    }
    for layer in ours.keys() {
        if !theirs.contains_key(layer) {
            failures.push(format!("{layer}: missing from the browser file"));
        }
    }
    println!("{compared} layers compared, worst relative difference {worst:.2e}");
    assert!(compared > 0);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// The layer sums at each layer's own resolution against referenceStats of the browser engine for the same scene.
#[test]
fn native_layers_match_the_browser_engine() {
    let reference = repo().join("tests/equiv/emitter.js.json");
    let want: Value = serde_json::from_str(&std::fs::read_to_string(&reference).unwrap_or_else(|e| panic!("{}: {e}", reference.display()))).unwrap();
    let result = render(&std::env::temp_dir().join("lensed-native-stats"), true);
    let got = &result.stats.as_ref().expect("stats")["layers"];
    let mut failures = Vec::new();
    let mut compared = 0;
    for (key, w) in want["layers"].as_object().unwrap() {
        if EXCEPTED.contains(&key.as_str()) || w.is_null() {
            continue;
        }
        let (a, b) = (got[key]["sum"].as_f64().unwrap_or(f64::NAN), w["sum"].as_f64().unwrap());
        let d = relative(a, b);
        compared += 1;
        if d.is_nan() || d > TOLERANCE {
            failures.push(format!("{key}: native {a} browser {b} rel {d:.2e}"));
        }
    }
    println!("{compared} layer sums compared");
    assert!(compared > 0);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
