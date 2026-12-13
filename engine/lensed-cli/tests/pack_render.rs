// A scene that names its rig by pack reference packs to the same GPU tables as the same lens file named by path, byte for byte, and renders the same layers; once the pack is removed the same render is refused with the pack's name.
// Two renders of one packed scene differ in the last digits from run to run (the order of the GPU's float accumulation), so the renders are compared within RENDER_TOLERANCE relative and the packed scenes exactly.
// The fixture pack (tests/fixtures/packs/lensed-test.fixture) is installed into a temporary user folder given through APPDATA, HOME, and XDG_DATA_HOME; the renders use the GPU.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use exr::prelude::*;

const ID: &str = "lensed-test.fixture";
const LENS: &str = "tessar-1902.50mm.json";
// Largest relative difference of a layer's sum or peak between the two renders, the tolerance of engine/lensed-gpu/tests/equivalence.rs; two renders of the same file differed by up to 1.8e-5 on the development machine.
const RENDER_TOLERANCE: f64 = 1e-4;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn lensed(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lensed"))
        .args(args)
        .env("APPDATA", home)
        .env("HOME", home)
        .env("XDG_DATA_HOME", home)
        .env_remove("LENSED_LENS_PATH")
        .current_dir(root())
        .output()
        .expect("lensed runs")
}

fn ok(home: &Path, args: &[&str]) -> String {
    let out = lensed(home, args);
    assert!(out.status.success(), "lensed {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

// A scene of one manual source whose rig is named by `rig`, a path or a lens reference.
fn scene(dir: &Path, name: &str, rig: &str) -> PathBuf {
    let doc = serde_json::json!({
        "lensed": 1,
        "kind": "scene",
        "name": "pack render",
        "rig": { "path": rig },
        "emitters": { "mode": "manual", "manual": [{ "on": true, "xDeg": 6, "yDeg": 4, "intensity": 24, "sizeDeg": 0.3 }] },
        "frame": 3,
    });
    let path = dir.join(format!("{name}.lensedscene.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    path
}

fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        0.0
    } else {
        (a - b).abs() / a.abs().max(b.abs()).max(1e-30)
    }
}

// The channel names and sizes of the first layer of an EXR file.
fn channels(path: &Path) -> Vec<(String, usize)> {
    let image = read_all_flat_layers_from_file(path).unwrap();
    image.layer_data[0].channel_data.list.iter().map(|c| (c.name.to_string(), c.sample_data.len())).collect()
}

#[test]
fn a_pack_reference_renders_as_its_file_and_is_refused_once_removed() {
    let home = std::env::temp_dir().join(format!("lensed-cli-pack-render-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let fixture = root().join("tests/fixtures/packs").join(ID);
    ok(&home, &["pack", "install", fixture.to_str().unwrap()]);
    let user = if cfg!(windows) {
        home.join("Lensed")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Lensed")
    } else {
        home.join("lensed")
    };
    let installed = user.join("packs").join(ID).join("lenses").join(LENS);
    let by_ref = scene(&home, "by_ref", &format!("pack:{ID}/{LENS}"));
    let by_path = scene(&home, "by_path", installed.to_str().unwrap());
    let (packed_ref, packed_path) = (home.join("ref.packed.json"), home.join("path.packed.json"));
    ok(&home, &["pack", by_ref.to_str().unwrap(), "--out", packed_ref.to_str().unwrap()]);
    ok(&home, &["pack", by_path.to_str().unwrap(), "--out", packed_path.to_str().unwrap()]);
    assert!(std::fs::read(&packed_ref).unwrap() == std::fs::read(&packed_path).unwrap(), "the packed scenes differ");
    let (out_ref, out_path) = (home.join("out_ref"), home.join("out_path"));
    let (stats_ref, stats_path) = (home.join("ref.json"), home.join("path.json"));
    ok(&home, &["render", by_ref.to_str().unwrap(), "--out", out_ref.to_str().unwrap(), "--stats", stats_ref.to_str().unwrap()]);
    ok(&home, &["render", by_path.to_str().unwrap(), "--out", out_path.to_str().unwrap(), "--stats", stats_path.to_str().unwrap()]);
    let read = |p: &Path| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap() };
    let (a, b) = (read(&stats_ref), read(&stats_path));
    let (la, lb) = (a["layers"].as_object().unwrap(), b["layers"].as_object().unwrap());
    assert_eq!(la.keys().collect::<Vec<_>>(), lb.keys().collect::<Vec<_>>(), "the layers differ");
    for (key, x) in la {
        let y = &lb[key];
        if x.is_null() || y.is_null() {
            assert_eq!(x.is_null(), y.is_null(), "{key}: drawn on one side only");
            continue;
        }
        for q in ["sum", "peak"] {
            let r = relative(x[q].as_f64().unwrap(), y[q].as_f64().unwrap());
            assert!(r <= RENDER_TOLERANCE, "{key} {q}: relative difference {r:e}");
        }
    }
    for file in ["Tessar_50mm_f_5.5_beauty.exr", "Tessar_50mm_f_5.5_ghosts.exr"] {
        let (a, b) = (out_ref.join(file), out_path.join(file));
        assert!(a.is_file(), "{} was not written", a.display());
        assert_eq!(channels(&a), channels(&b), "{file}: the channels differ");
    }

    ok(&home, &["pack", "remove", ID]);
    let out = lensed(&home, &["render", by_ref.to_str().unwrap(), "--out", home.join("out_gone").to_str().unwrap()]);
    assert!(!out.status.success());
    let e = String::from_utf8_lossy(&out.stderr);
    assert!(e.contains(&format!("lens pack {ID} is not installed (lens {LENS}). Install it, or add its folder to LENSED_LENS_PATH.")), "{e}");
    assert!(!home.join("out_gone").exists());
    let _ = std::fs::remove_dir_all(&home);
}
