// lensed render end to end with no JavaScript step: a scene document with the synthetic window plate as an EXR file, and a rig file with a test emitter, rendered by the lensed binary and compared with the browser export of the same scenes.
// The browser numbers are tests/equiv/plate.js.json and emitter.js.json (referenceStats in tools/gatescenes.mjs, run in the browser by tools/refs.mjs).
// The comparison is that of engine/lensed-gpu/tests/equivalence.rs: every layer's sum and peak within 1e-4 relative, the noise layer excepted, with the emitter scene's response peak allowance.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use exr::prelude::*;
use lensed_pack::gate::{self, STAGE_FLAGS};
use serde_json::{json, Value};

const TOLERANCE: f64 = 1e-4;

// (layer, quantity, tolerance) of the emitter scene's comparisons above TOLERANCE, as in engine/lensed-gpu/tests/equivalence.rs.
const EMITTER_ALLOWANCES: &[(&str, &str, f64)] = &[("response", "peak", 5e-4), ("grain", "sum", 2e-4)];

// (layer, quantity, tolerance) of the plate scene's comparisons above TOLERANCE, as in engine/lensed-gpu/tests/equivalence.rs.
const PLATE_ALLOWANCES: &[(&str, &str, f64)] = &[("response", "sum", 3e-2)];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn reference(name: &str) -> Value {
    let path = root().join("tests/equiv").join(format!("{name}.js.json"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn dgauss() -> Value {
    serde_json::from_str(&std::fs::read_to_string(root().join("lenses/dgauss.50mm.json")).unwrap()).unwrap()
}

fn lensed(args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_lensed")).args(args).current_dir(root()).output().expect("lensed runs");
    println!("{}", String::from_utf8_lossy(&out.stdout));
    assert!(out.status.success(), "lensed {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr));
}

fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        0.0
    } else {
        (a - b).abs() / a.abs().max(b.abs()).max(1e-30)
    }
}

// Compares the stats lensed render wrote with the browser's, layer by layer.
fn compare(name: &str, stats: &Path, js: &Value, allowances: &[(&str, &str, f64)]) {
    let native: Value = serde_json::from_str(&std::fs::read_to_string(stats).unwrap()).unwrap();
    let (ours, theirs) = (native["layers"].as_object().unwrap(), js["layers"].as_object().unwrap());
    assert_eq!(native["emitters"], js["emitters"], "{name}: emitter count");
    let keys: BTreeSet<_> = ours.keys().chain(theirs.keys()).collect();
    let mut failures = vec![];
    for key in keys {
        let (a, b) = (ours.get(key.as_str()).unwrap_or(&Value::Null), theirs.get(key.as_str()).unwrap_or(&Value::Null));
        if a.is_null() || b.is_null() {
            if a.is_null() != b.is_null() {
                failures.push(format!("{key}: drawn on one side only"));
            }
            continue;
        }
        assert_eq!((&a["width"], &a["height"]), (&b["width"], &b["height"]), "{name} {key}: size");
        let rs = relative(a["sum"].as_f64().unwrap(), b["sum"].as_f64().unwrap());
        let rp = relative(a["peak"].as_f64().unwrap(), b["peak"].as_f64().unwrap());
        println!("  {key:<12} sum rel {rs:.2e}  peak rel {rp:.2e}");
        if key == "noise" {
            continue;
        }
        let tol = |q: &str| allowances.iter().find(|x| x.0 == key && x.1 == q).map_or(TOLERANCE, |x| x.2);
        if rs > tol("sum") || rp > tol("peak") {
            failures.push(format!("{key}: sum rel {rs:.2e}, peak rel {rp:.2e}"));
        }
    }
    assert!(failures.is_empty(), "{name}: layers outside {TOLERANCE:e} relative:\n{}", failures.join("\n"));
}

// The layer names of the first part of an EXR file, without the channel suffix.
fn exr_layers(path: &Path) -> BTreeSet<String> {
    let meta = exr::meta::MetaData::read_from_file(path, false).unwrap();
    meta.headers[0].channels.list.iter().map(|c| c.name.to_string()).map(|n| n.rsplit_once('.').map_or(String::new(), |(l, _)| l.to_string())).collect()
}

// The window plate scene (tools/gatescenes.mjs plate): a scene document whose plate is a float EXR file and whose emitters are extracted from it.
#[test]
fn window_plate_scene_matches_the_browser_export() {
    let js = reference("plate");
    let dir = work_dir("plate");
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
        "frame": 3,
        "view": { "exposure": 0, "layers": null },
    });
    let scene_path = dir.join("window.lensedscene.json");
    std::fs::write(&scene_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let out = dir.join("out");
    let stats = dir.join("stats.json");
    lensed(&["render", scene_path.to_str().unwrap(), "--out", out.to_str().unwrap(), "--stats", stats.to_str().unwrap()]);
    compare("plate", &stats, &js, PLATE_ALLOWANCES);
    // The layered EXR holds the browser export's layer names: every layer drawn, and per ghost ghost_<id> with the dashes of the id as underscores.
    let names = exr_layers(&out.join("Double_Gauss_50mm_ghosts.exr"));
    for want in ["primary", "ghosts", "starburst", "glare", "bloom", "halation", "dust", "plate", "response", "noise", "grain", "ghost_s_9", "ghost_6_10"] {
        assert!(names.contains(want), "layered EXR lacks {want}: {names:?}");
    }
    assert_eq!(exr_layers(&out.join("Double_Gauss_50mm_beauty.exr")), BTreeSet::from([String::new()]), "beauty EXR holds bare R, G, B");
}

// The test emitter scene (tools/gatescenes.mjs emitter) from a rig file and --emitter, with no scene file.
#[test]
fn rig_and_test_emitter_match_the_browser_export() {
    let js = reference("emitter");
    let dir = work_dir("emitter");
    let rig = gate::scene_rig(&dgauss(), "emitters", &STAGE_FLAGS).unwrap();
    let rig_path = dir.join("rig.json");
    std::fs::write(&rig_path, rig.to_json_pretty()).unwrap();
    let out = dir.join("out");
    let stats = dir.join("stats.json");
    lensed(&[
        "render",
        "--rig",
        rig_path.to_str().unwrap(),
        "--emitter",
        "6,4,24,0.3",
        "--frame",
        "3",
        "--out",
        out.to_str().unwrap(),
        "--stats",
        stats.to_str().unwrap(),
    ]);
    compare("emitter", &stats, &js, EMITTER_ALLOWANCES);
}

// A depth layer at the focus distance (docs/schema/depthoffield.md), given by a scene document's inputs.depth and by --depth-layer: both render the same plate layer, at the layer's level.
#[test]
fn depth_layers_from_a_scene_and_from_the_flags_match() {
    let dir = work_dir("depth");
    let (w, h) = (96usize, 54usize);
    let mut raw = dgauss();
    raw["sensor"]["cols"] = json!(w);
    raw["sensor"]["rows"] = json!(h);
    raw["sensor"]["height"] = json!(36.0 * h as f64 / w as f64);
    raw["sensor"]["focusDistanceMm"] = json!(3000.0);
    raw["render"]["wavelengths"] = json!(3);
    raw["render"]["ghosts"] = json!(false);
    raw["depthOfField"] = json!({ "enabled": true, "nodePx": 16, "pupilSamples": 32});
    let rig = lensed_core::Rig::from_value(&raw).unwrap();
    let rig_path = dir.join("rig.json");
    std::fs::write(&rig_path, rig.to_json_pretty()).unwrap();
    // One layer of gray in cm: 300 cm, the focus distance.
    let n = w * h;
    let channel = |name: &str, v: f32| AnyChannel::new(name, FlatSamples::F32(vec![v; n]));
    let channels = vec![channel("R", 0.25), channel("G", 0.25), channel("B", 0.25), channel("A", 1.0), channel("Z", 300.0)];
    let layer = Layer::new((w, h), LayerAttributes::default(), Encoding::SMALL_LOSSLESS, AnyChannels::sort(channels.into()));
    Image::from_layer(layer).write().to_file(dir.join("bg.0003.exr")).unwrap();
    let doc = json!({
        "lensed": 1,
        "kind": "scene",
        "rig": { "path": "rig.json" },
        "inputs": { "depth": { "layers": [{ "path": "bg.%04d.exr" }], "depthUnit": "cm" } },
        "emitters": { "mode": "manual", "manual": [] },
        "frame": 3,
    });
    let scene_path = dir.join("depth.lensedscene.json");
    std::fs::write(&scene_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let (a, b) = (dir.join("a.json"), dir.join("b.json"));
    lensed(&["render", scene_path.to_str().unwrap(), "--out", dir.join("out_a").to_str().unwrap(), "--layers", "plate", "--stats", a.to_str().unwrap()]);
    let layer_flag = dir.join("bg.####.exr");
    lensed(&[
        "render",
        "--rig",
        rig_path.to_str().unwrap(),
        "--depth-layer",
        layer_flag.to_str().unwrap(),
        "--depth-unit",
        "cm",
        "--frame",
        "3",
        "--out",
        dir.join("out_b").to_str().unwrap(),
        "--layers",
        "plate",
        "--stats",
        b.to_str().unwrap(),
    ]);
    let read = |p: &Path| -> Value { serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap() };
    let (sa, sb) = (read(&a)["layers"]["plate"]["sum"].as_f64().unwrap(), read(&b)["layers"]["plate"]["sum"].as_f64().unwrap());
    println!("plate layer sum from the scene {sa:.4}, from the flags {sb:.4}");
    assert!(relative(sa, sb) < 1e-5, "{sa} {sb}");
    // The brightest pixel, at the frame center, keeps the layer's level; the Double Gauss at f/2 vignettes the rest down to 16 percent in the corners (lensed-gpu tests/dof_parity.rs checks that falloff against the CPU trace).
    let peak = read(&a)["layers"]["plate"]["peak"].as_f64().unwrap();
    assert!((peak - 0.25).abs() < 0.0075, "peak {peak}");
}
