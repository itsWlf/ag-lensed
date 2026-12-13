// Times single edits of the everything on scene through the native viewport, split by step, as the desktop app draws them (docs/RENDERING.md, Stage order and the layer cache).
// The scene is the one of everything_on.rs: the attic plate with its depth layer from the folder LENSED_DEPTH_SAMPLES names, every stage on, 64 emitters, 1920 by 1080, depth of field at low.
// Each edit sets STEPS new values one after another; the table holds the median over them of each step, in milliseconds, and the stages the first one ran.
// Run by hand: LENSED_DEPTH_SAMPLES=<folder> LENSED_PROFILE=1 cargo test --release --test edit_timing -- --ignored --nocapture
// LENSED_TIMING_LENS names a lens file from the repository root (the double Gauss by default).

use std::path::PathBuf;
use std::time::Instant;

use app_lib::native::render::Renderer;
use app_lib::native::viewport::{ScenePatch, ViewRequest};
use serde_json::{Value, json};

// The steps of each edit, each a new value.
const STEPS: usize = 6;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn view(exposure: f64) -> ViewRequest {
    serde_json::from_value(json!({ "exposure": exposure, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": 1200, "height": 675, "display": "rolloff" })).unwrap()
}

fn patch(v: Value) -> ScenePatch {
    serde_json::from_value(v).unwrap()
}

// The everything on rig of everything_on.rs.
fn rig(lens: &PathBuf) -> Value {
    let mut r: Value = serde_json::from_str(&std::fs::read_to_string(lens).unwrap()).unwrap();
    r["sensor"]["cols"] = json!(1920);
    r["sensor"]["rows"] = json!(1080);
    r["sensor"]["height"] = json!(36.0 * 1080.0 / 1920.0);
    r["sensor"]["focusDistanceMm"] = json!(3000.0);
    r["depthOfField"] = json!({ "enabled": true, "quality": "low" });
    r["lensBlur"] = json!({ "enabled": true });
    r["render"]["ghosts"] = json!(true);
    r["render"]["primary"] = json!(true);
    r["lens"]["barrel"] = json!({ "enabled": true });
    r["lens"]["hood"] = json!({ "enabled": true });
    r["lens"]["edgeFinish"] = json!("inked");
    r["starburst"] = json!({ "enabled": true });
    r["glare"] = json!({ "enabled": true });
    r["edgeScatter"] = json!({ "enabled": true });
    let side = json!({ "dust": { "enabled": true }, "scratches": { "enabled": true }, "smudge": { "enabled": true }, "haze": { "enabled": true } });
    r["contamination"] = json!({ "enabled": true, "front": side, "rear": side });
    for k in ["bloom", "halation", "dust", "noise", "grain"] {
        r["sensor"][k]["enabled"] = json!(true);
    }
    r
}

fn emitters(n: usize) -> Vec<Value> {
    lensed_pack::gate::many_emitters(n, 0.3).iter().map(|e| serde_json::to_value(e).unwrap()).collect()
}

// One edit: a name, the change to the rig at step k (None for a view change alone), and whether the view exposure changes.
// Every step sets a value no step before it set, as a drag or a typed value does, so no cache holds the value already.
struct Edit {
    name: &'static str,
    rig: Option<fn(&mut Value, usize)>,
    exposure: bool,
}

fn set(r: &mut Value, path: &[&str], v: Value) {
    let mut at = r;
    for p in &path[..path.len() - 1] {
        at = &mut at[*p];
    }
    at[path[path.len() - 1]] = v;
}

fn edits() -> Vec<Edit> {
    vec![
        Edit { name: "grain preset (sensor.grain.radiusUm)", rig: Some(|r, k| set(r, &["sensor", "grain", "radiusUm"], json!([0.12 + 0.02 * k as f64, 0.1 + 0.02 * k as f64, 0.16 + 0.02 * k as f64]))), exposure: false },
        Edit { name: "grain gain", rig: Some(|r, k| set(r, &["sensor", "grain", "gain"], json!(1.0 + 0.1 * k as f64))), exposure: false },
        Edit { name: "exposure, view only", rig: None, exposure: true },
        Edit { name: "exposure, rig after the settle time", rig: Some(|r, k| set(r, &["render", "exposure"], json!(0.1 * k as f64))), exposure: true },
        Edit { name: "bloom gain", rig: Some(|r, k| set(r, &["sensor", "bloom", "gain"], json!(0.02 + 0.005 * k as f64))), exposure: false },
        Edit { name: "halation gain", rig: Some(|r, k| set(r, &["sensor", "halation", "gain"], json!(0.01 + 0.002 * k as f64))), exposure: false },
        Edit { name: "flare tint", rig: Some(|r, k| set(r, &["render", "flareTint"], json!({ "enabled": true, "color": [1.0, 1.0 - 0.05 * k as f64, 1.0 - 0.08 * k as f64] }))), exposure: false },
        Edit { name: "starburst size", rig: Some(|r, k| set(r, &["starburst", "size"], json!(40.0 + 2.0 * k as f64))), exposure: false },
        Edit { name: "starburst gain", rig: Some(|r, k| set(r, &["starburst", "gain"], json!(1.0 - 0.05 * k as f64))), exposure: false },
        Edit { name: "glare gain", rig: Some(|r, k| set(r, &["glare", "gain"], json!(1.0 - 0.05 * k as f64))), exposure: false },
        // A switch has two values, so its steps alternate.
        Edit { name: "ghost edge diffraction", rig: Some(|r, k| set(r, &["ghosts", "edgeDiffraction"], json!(k % 2 == 0))), exposure: false },
        Edit { name: "lens blur mix", rig: Some(|r, k| set(r, &["lensBlur", "mix"], json!(1.0 - 0.05 * k as f64))), exposure: false },
        Edit { name: "focus distance (depth of field on)", rig: Some(|r, k| set(r, &["sensor", "focusDistanceMm"], json!(3000.0 - 100.0 * k as f64))), exposure: false },
    ]
}

// The stages that ran between two counts of Renderer::stage_runs.
fn ran(before: &[(&'static str, u64)], after: &[(&'static str, u64)]) -> Vec<&'static str> {
    before.iter().zip(after).filter(|(a, b)| b.1 > a.1).map(|(a, _)| a.0).collect()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() { 0.0 } else { v[v.len() / 2] }
}

// The summed profile spans of one frame by name.
fn spans() -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = Vec::new();
    for (name, ms) in lensed_core::profile::take() {
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some(e) => e.1 += ms,
            None => out.push((name, ms)),
        }
    }
    out
}

#[test]
#[ignore]
fn edit_timing_1080p() {
    let Some(dir) = std::env::var_os("LENSED_DEPTH_SAMPLES").filter(|d| !d.is_empty()).map(PathBuf::from) else {
        println!("skipped: LENSED_DEPTH_SAMPLES is unset");
        return;
    };
    let lens = repo().join(std::env::var("LENSED_TIMING_LENS").unwrap_or_else(|_| "lenses/dgauss.50mm.json".into()));
    println!("lens {}, budget {:?}, profile {}", lens.display(), std::env::var("LENSED_GPU_BUDGET").ok(), lensed_core::profile::enabled());
    let mut r = Renderer::new(repo());
    let path = dir.join("attic_shot01_depth.exr");
    let plate = lensed_pack::plate::read_plate(&path, &Default::default(), lensed_core::color::WorkingSpace::Rec709).expect("plate").image;
    r.viewport.set_plate(Some(plate));
    r.viewport.set_depth(Some(json!({ "layers": [{ "path": path.to_string_lossy() }], "depthUnit": "m" }))).expect("depth layers");
    let base = rig(&lens);
    let t = Instant::now();
    r.viewport.set_scene(&patch(json!({ "rig": base, "emitters": emitters(64), "frame": 1 }))).unwrap();
    let f = r.view_frame(&view(0.0)).unwrap();
    println!("first frame {:.0} ms (pack {:.0}, upload {:.0}, display {:.0})", t.elapsed().as_secs_f64() * 1e3, f.pack_ms, f.upload_ms, f.render_ms);
    spans();
    // The second frame of the same scene draws from the layer cache.
    r.view_frame(&view(0.0)).unwrap();
    spans();

    let mut rows = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for edit in edits() {
        let mut steps: Vec<(String, Vec<f64>)> = Vec::new();
        let add = |name: &str, ms: f64, steps: &mut Vec<(String, Vec<f64>)>| match steps.iter_mut().find(|(n, _)| n == name) {
            Some(e) => e.1.push(ms),
            None => steps.push((name.to_string(), vec![ms])),
        };
        let mut stages = Vec::new();
        // The edit starts from the scene with every edit before it undone, drawn once.
        r.viewport.set_scene(&patch(json!({ "rig": base }))).unwrap();
        r.view_frame(&view(0.0)).unwrap();
        spans();
        for k in 0..STEPS {
            let mut doc = base.clone();
            if let Some(f) = edit.rig {
                f(&mut doc, k + 1);
            }
            let exposure = if edit.exposure { 0.1 * (k + 1) as f64 } else { 0.0 };
            let before = r.stage_runs();
            let t0 = Instant::now();
            if edit.rig.is_some() {
                r.viewport.set_scene(&patch(json!({ "rig": doc }))).unwrap();
            }
            let set_ms = t0.elapsed().as_secs_f64() * 1e3;
            let f = r.view_frame(&view(exposure)).unwrap();
            let total = t0.elapsed().as_secs_f64() * 1e3;
            let after = r.stage_runs();
            if k == 0 {
                stages = ran(&before, &after);
            }
            // A step without a span recorded spent no time in it.
            for (_, v) in steps.iter_mut() {
                v.resize(k, 0.0);
            }
            add("total", total, &mut steps);
            add("viewport.setScene", set_ms, &mut steps);
            add("frame.pack", f.pack_ms as f64, &mut steps);
            add("frame.upload", f.upload_ms as f64, &mut steps);
            add("frame.display", f.render_ms as f64, &mut steps);
            for (name, ms) in spans() {
                if !name.starts_with("count.") {
                    add(&name, ms, &mut steps);
                }
            }
        }
        let row: Vec<(String, f64)> = steps
            .into_iter()
            .map(|(n, mut v)| {
                v.resize(STEPS, 0.0);
                (n, median(v))
            })
            .collect();
        for (n, _) in &row {
            if !names.contains(n) {
                names.push(n.clone());
            }
        }
        rows.push((edit.name, row, stages));
    }
    // One column per edit, one row per step; steps under 0.5 ms in every edit are left out.
    let keep: Vec<&String> = names.iter().filter(|n| rows.iter().any(|(_, row, _)| row.iter().any(|(m, v)| m == *n && *v >= 0.5))).collect();
    println!();
    println!("| Step | {} |", rows.iter().map(|(n, _, _)| *n).collect::<Vec<_>>().join(" | "));
    println!("|---|{}", "---|".repeat(rows.len()));
    for n in keep {
        let cells: Vec<String> = rows.iter().map(|(_, row, _)| row.iter().find(|(m, _)| m == n).map_or("".into(), |(_, v)| format!("{v:.1}"))).collect();
        println!("| {n} | {} |", cells.join(" | "));
    }
    let cells: Vec<String> = rows.iter().map(|(_, _, s)| if s.is_empty() { "none".into() } else { s.join(", ") }).collect();
    println!("| stages run | {} |", cells.join(" | "));
    // The peak readout the page asks for once the view has rested (measurePeak in host/web/panes/viewport.js), which holds the renderer while it reads.
    let mut times = Vec::new();
    for k in 0..STEPS / 2 {
        r.view_frame(&view(0.1 * (k + 1) as f64)).unwrap();
        spans();
        let t = Instant::now();
        r.view_readback(&view(0.1 * (k + 1) as f64), 0.0).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    println!();
    println!("peak readback after a frame: {:.1} ms; spans {:?}", median(times), spans());
}
