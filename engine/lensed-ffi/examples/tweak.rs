// Times the frames a Nuke user's tweaks cook, through the C ABI calls the OpenFX plugin makes per render (plugins/ofx/src/lensed_ofx_render.cpp), on one pooled engine held between frames.
//
// tweak RIG PLATE_EXR WIDTH HEIGHT OUT_JSON [dof QUALITY]
//
// The plate is read with its Z channel (meters) and scaled to WIDTH by HEIGHT; the host image is held as RGBA rows bottom first, as Nuke hands it over.
// Each cook does what the plugin's render does: copy the plate (flip, sanitize), set overrides, patch, and view rows when their text changed, sensor size, frame, plate, the depth layer when depth of field is on (copied and set every cook, as the plugin does), extraction, render of the composite, layer read, and the output write.
// The rows and switches start as a Nuke node with Sources on and the default Layers rows on (Switch sections on, as lensed_nuke_build._link_inner sets it).
// Run with LENSED_PROFILE=1 for the engine's named stages.
// TWEAK_THRESHOLD sets the extraction threshold (1 when unset), TWEAK_DOF_FIRST runs the depth of field edits before the condition and sensor response, TWEAK_PATTERN adds edits of the pattern layer and the bloom at the end, TWEAK_SHARE sets the GPU memory share (lensed_engine_set_memory_share), TWEAK_SHORT runs the short sequence of the memory share runs, TWEAK_FIRST_TWO renders the first depth of field frame twice in one process, and TWEAK_KERNELS names the kernels folder (the repository's when unset).

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::time::Instant;

use lensed_ffi::*;
use serde_json::{json, Value};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn last_error() -> String {
    unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy().into_owned()
}

fn check(status: LensedStatus, step: &str) {
    if status != LENSED_OK {
        panic!("{step}: {}", last_error());
    }
}

// Registry layers in the plugin's order (gLayers of the OpenFX plugin): the layer rows and their gains.
const LAYERS: [&str; 14] = ["primary", "ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation", "dust", "plate", "response", "noise", "grain"];
const VIEW_ROWS: [&str; 15] = ["lensBlur", "primary", "ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation", "dust", "noise", "grain", "hood", "sensorResponse"];

#[derive(Clone)]
struct State {
    overrides: Value,
    flare_tint: bool,
    exposure: f64,
    threshold: f64,
    rows: BTreeMap<&'static str, bool>,
    gains: BTreeMap<&'static str, f32>,
    depth: bool,
}

struct Host {
    w: usize,
    h: usize,
    // RGBA rows bottom first, as an OpenFX host hands the source image.
    rgba: Vec<f32>,
    // Depth in meters, rows bottom first.
    z: Vec<f32>,
}

struct Cache {
    overrides: String,
    patch: String,
    rows: String,
}

// The buffers a cook fills and hands to the engine: the plate, and the depth layer's RGBA and depth in millimeters.
struct Buffers {
    plate: Vec<f32>,
    depth_rgba: Vec<f32>,
    depth_mm: Vec<f32>,
}

fn merge(a: &mut Value, b: &Value) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                if v.is_null() {
                    a.remove(k);
                } else {
                    merge(a.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (a, b) => *a = b.clone(),
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn cook(e: *mut LensedEngine, host: &Host, s: &State, c: &mut Cache, frame: u32, buffers: &mut Buffers) -> BTreeMap<String, f64> {
    let Buffers { plate, depth_rgba, depth_mm } = buffers;
    let mut t = BTreeMap::new();
    let (w, h) = (host.w, host.h);
    let t0 = Instant::now();
    // Rig overrides, rig patch (flare tint and the fields the plugin always sends), view rows: sent only when their text changed.
    let ov = if s.overrides.as_object().is_some_and(|o| o.is_empty()) { "null".to_string() } else { s.overrides.to_string() };
    if ov != c.overrides {
        let text = CString::new(ov.clone()).unwrap();
        unsafe { check(lensed_scene_set_rig_overrides(e, text.as_ptr()), "overrides") };
        c.overrides = ov;
    }
    let patch = json!({"render": {"flareTint": {"enabled": s.flare_tint, "color": [1.0, 0.8, 0.6]}}, "sources": {"plateSqueeze": "desqueezed", "gain": 1.0}}).to_string();
    if patch != c.patch {
        let text = CString::new(patch.clone()).unwrap();
        unsafe { check(lensed_scene_patch_rig(e, text.as_ptr()), "patch") };
        c.patch = patch;
    }
    let rows = Value::Object(s.rows.iter().map(|(k, v)| (k.to_string(), Value::Bool(*v))).collect()).to_string();
    if rows != c.rows {
        let text = CString::new(rows.clone()).unwrap();
        unsafe { check(lensed_scene_set_view_rows(e, text.as_ptr()), "rows") };
        c.rows = rows;
    }
    t.insert("abi.rig".into(), ms(t0));
    // copyPlate: rows flipped to top first, NaN and infinities sanitized, linear transfer.
    let t1 = Instant::now();
    plate.resize(w * h * 3, 0.0);
    for row in 0..h {
        let src = &host.rgba[(h - 1 - row) * w * 4..(h - row) * w * 4];
        let dst = &mut plate[row * w * 3..(row + 1) * w * 3];
        for x in 0..w {
            for ch in 0..3 {
                let mut v = src[x * 4 + ch];
                if v.is_nan() || v == f32::NEG_INFINITY {
                    v = 0.0;
                } else if v == f32::INFINITY {
                    v = 65504.0;
                }
                dst[x * 3 + ch] = v;
            }
        }
    }
    t.insert("host.plateCopy".into(), ms(t1));
    let t2 = Instant::now();
    unsafe {
        check(lensed_scene_set_sensor_size(e, w as u32, h as u32), "sensor size");
        check(lensed_scene_set_frame(e, frame), "frame");
        check(lensed_scene_set_plate(e, w as u32, h as u32, 3, plate.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
    }
    t.insert("abi.setPlate".into(), ms(t2));
    if s.depth {
        // The depth layer loop of the plugin: the layer's RGBA (the Source) and its depth (Z in meters, unit m), rows flipped, every cook.
        let t3 = Instant::now();
        depth_rgba.resize(w * h * 4, 0.0);
        depth_mm.resize(w * h, 0.0);
        for row in 0..h {
            let sr = (h - 1 - row) * w;
            for x in 0..w {
                let i = row * w + x;
                for ch in 0..4 {
                    let v = host.rgba[(sr + x) * 4 + ch];
                    depth_rgba[i * 4 + ch] = if v.is_finite() { v } else { 0.0 };
                }
                depth_mm[i] = (host.z[sr + x] as f64 * 1000.0) as f32;
            }
        }
        t.insert("host.depthCopy".into(), ms(t3));
        let t4 = Instant::now();
        unsafe { check(lensed_scene_set_depth_plate(e, w as u32, h as u32, 1, depth_rgba.as_ptr(), depth_mm.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "depth") };
        t.insert("abi.setDepth".into(), ms(t4));
    }
    let t5 = Instant::now();
    let mut extracted = 0usize;
    unsafe { check(lensed_scene_extract_emitters(e, s.threshold, 0, std::ptr::null_mut(), 0, &mut extracted), "extract") };
    t.insert("abi.extract".into(), ms(t5));
    t.insert("sources".into(), extracted as f64);
    let names: Vec<CString> = LAYERS.iter().map(|l| CString::new(*l).unwrap()).collect();
    let gains: Vec<LensedLayerGain> = LAYERS
        .iter()
        .enumerate()
        .map(|(i, l)| LensedLayerGain { name: names[i].as_ptr(), gain: s.gains.get(l).copied().unwrap_or(1.0) })
        .collect();
    let composite = CString::new("composite").unwrap();
    let layers = [composite.as_ptr()];
    let view = LensedView {
        exposure: s.exposure,
        use_rig_exposure: 0,
        per_ghost: 0,
        gains: gains.as_ptr(),
        gain_count: gains.len(),
        cancel: None,
        cancel_user: std::ptr::null_mut(),
        layers: layers.as_ptr(),
        layer_count: 1,
    };
    let t6 = Instant::now();
    let status = unsafe { lensed_render(e, &view) };
    if status != LENSED_OK {
        // A failed render (such as one over the GPU memory budget) is recorded and the sequence goes on.
        let msg = last_error();
        println!("    render failed: {msg}");
        t.insert("abi.render".into(), ms(t6));
        t.insert("failed".into(), 1.0);
        for k in ["abi.layerGet", "host.outputWrite", "checksum"] {
            t.insert(k.into(), 0.0);
        }
        t.insert("total".into(), ms(t0));
        for (name, v) in lensed_core::profile::take() {
            *t.entry(format!("p.{name}")).or_insert(0.0) += v;
        }
        return t;
    }
    t.insert("abi.render".into(), ms(t6));
    let t7 = Instant::now();
    let (mut lw, mut lh, mut lc) = (0u32, 0u32, 0u32);
    unsafe { check(lensed_layer_get(e, composite.as_ptr(), &mut lw, &mut lh, &mut lc, std::ptr::null_mut(), 0), "layer size") };
    let mut pixels = vec![0f32; (lw * lh * lc) as usize];
    unsafe { check(lensed_layer_get(e, composite.as_ptr(), &mut lw, &mut lh, &mut lc, pixels.as_mut_ptr(), pixels.len()), "layer") };
    t.insert("abi.layerGet".into(), ms(t7));
    // The output write: rows flipped back, RGBA with the source alpha.
    let t8 = Instant::now();
    let mut out = vec![0f32; w * h * 4];
    for y in 0..h {
        let ly = h - 1 - y;
        for x in 0..w {
            let p = &pixels[(ly * w + x) * 3..(ly * w + x) * 3 + 3];
            let o = (y * w + x) * 4;
            out[o..o + 3].copy_from_slice(p);
            out[o + 3] = host.rgba[o + 3];
        }
    }
    std::hint::black_box(&out);
    t.insert("host.outputWrite".into(), ms(t8));
    t.insert("total".into(), ms(t0));
    let sum: f64 = pixels.iter().map(|v| *v as f64).sum();
    t.insert("checksum".into(), sum);
    for (name, v) in lensed_core::profile::take() {
        *t.entry(format!("p.{name}")).or_insert(0.0) += v;
    }
    t
}

fn load_host(path: &Path, w: usize, h: usize) -> Host {
    let file = lensed_pack::plate::read_plate(path, &lensed_pack::plate::PlateOptions { layer: None, colorspace: Some("linear_rec709".into()) }, Default::default()).expect("plate");
    let img = file.image;
    let depth = lensed_pack::plate::read_depth_plate(
        &[lensed_pack::plate::DepthLayerFile { path: path.to_path_buf(), layer: None, depth_channel: Some("Z".into()), depth: None }],
        &lensed_pack::plate::DepthPlateOptions { colorspace: Some("linear_rec709".into()), unit_mm: 1000.0, inverse: false, ..Default::default() },
        Default::default(),
    )
    .expect("depth");
    let (sw, sh) = (img.width as usize, img.height as usize);
    let mut rgba = vec![0f32; w * h * 4];
    let mut z = vec![0f32; w * h];
    // Bilinear for color, nearest for depth; output rows bottom first.
    for y in 0..h {
        let fy = ((y as f64 + 0.5) * sh as f64 / h as f64 - 0.5).clamp(0.0, (sh - 1) as f64);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..w {
            let fx = ((x as f64 + 0.5) * sw as f64 / w as f64 - 0.5).clamp(0.0, (sw - 1) as f64);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let o = ((h - 1 - y) * w + x) * 4;
            for ch in 0..3 {
                let p = |xx: usize, yy: usize| img.data[(yy * sw + xx) * 3 + ch] as f64;
                let v = (p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx) * (1.0 - ty) + (p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx) * ty;
                rgba[o + ch] = v as f32;
            }
            rgba[o + 3] = 1.0;
            let (nx, ny) = (((fx + 0.5) as usize).min(sw - 1), ((fy + 0.5) as usize).min(sh - 1));
            z[(h - 1 - y) * w + x] = depth.depth_mm[ny * sw + nx] / 1000.0;
        }
    }
    Host { w, h, rgba, z }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rig = &args[0];
    let plate_path = PathBuf::from(&args[1]);
    let (w, h): (usize, usize) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    let out_json = PathBuf::from(&args[4]);
    let dof = args.get(5).map(|s| s == "dof").unwrap_or(false);
    let quality = args.get(6).cloned().unwrap_or_else(|| "medium".into());
    let host = load_host(&plate_path, w, h);
    let kernels_dir = std::env::var("TWEAK_KERNELS").map(PathBuf::from).unwrap_or_else(|_| repo().join("kernels"));
    let kernels = CString::new(kernels_dir.to_string_lossy().as_bytes()).unwrap();
    let options = LensedEngineOptions { kernels_dir: kernels.as_ptr(), force_f16: 0 };
    let t = Instant::now();
    let e = unsafe { lensed_engine_create_pooled(&options) };
    assert!(!e.is_null(), "engine: {}", last_error());
    unsafe { check(lensed_engine_set_memory_policy(e, LENSED_MEMORY_KEEP_REQUESTED_LAYERS | LENSED_MEMORY_RELEASE_READBACK), "policy") };
    if let Some(share) = std::env::var("TWEAK_SHARE").ok().and_then(|v| v.parse::<f64>().ok()) {
        unsafe { check(lensed_engine_set_memory_share(e, share), "memory share") };
    }
    let create_ms = ms(t);
    let text = std::fs::read_to_string(repo().join(rig)).unwrap();
    let rigc = CString::new(text).unwrap();
    unsafe { check(lensed_scene_set_rig_json(e, rigc.as_ptr()), "rig") };
    // A Nuke node with Sources on (Plate) and the default rows on: primary, ghosts, starburst, glare, bloom, edge scatter; the other rows off.
    let on = ["primary", "ghosts", "starburst", "glare", "bloom", "edgeScatter"];
    let mut rows = BTreeMap::new();
    for r in VIEW_ROWS {
        rows.insert(r, on.contains(&r));
    }
    let mut gains = BTreeMap::new();
    for l in LAYERS {
        gains.insert(l, if on.contains(&l) || l == "plate" { 1.0 } else { 0.0 });
    }
    let mut overrides = json!({});
    if dof {
        let rung = lensed_core::rig::depth_of_field_rung(&quality).expect("rung");
        let mut d = rung.fields();
        d["enabled"] = json!(true);
        d["quality"] = json!(quality);
        overrides = json!({"depthOfField": d, "sensor": {"focusDistanceMm": 6000.0, "z": "auto"}, "iris": {"fNumber": 2.8}});
    }
    let th: f64 = std::env::var("TWEAK_THRESHOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let mut s = State { overrides, flare_tint: false, exposure: 0.0, threshold: th, rows, gains, depth: dof };
    let mut c = Cache { overrides: String::new(), patch: String::new(), rows: String::new() };
    let mut buffers = Buffers { plate: Vec::new(), depth_rgba: Vec::new(), depth_mm: Vec::new() };
    let _ = lensed_core::profile::take();
    let mut steps: Vec<(String, BTreeMap<String, f64>)> = Vec::new();
    let mut run = |label: &str, s: &State, c: &mut Cache, steps: &mut Vec<(String, BTreeMap<String, f64>)>| {
        let r = cook(e, &host, s, c, 1, &mut buffers);
        println!("{:<34} total {:8.1} ms  render {:8.1}  plate {:5.1}+{:5.1}  extract {:6.1}  layer {:5.1}  out {:5.1}  sources {}", label, r["total"], r["abi.render"], r["host.plateCopy"], r["abi.setPlate"], r["abi.extract"], r["abi.layerGet"], r["host.outputWrite"], r["sources"]);
        steps.push((label.to_string(), r));
        let partial = json!({"partial": true, "steps": steps.iter().map(|(l, r)| json!({"step": l, "times": r})).collect::<Vec<_>>()});
        std::fs::write(out_json.with_extension("partial.json"), serde_json::to_string_pretty(&partial).unwrap()).ok();
    };
    run("first frame", &s, &mut c, &mut steps);
    // The first frame twice: depth of field off, which releases the stage's buffers and kept values but not its pipelines, then on again, which renders it in full.
    if dof && std::env::var("TWEAK_FIRST_TWO").is_ok() {
        let on = s.overrides.clone();
        merge(&mut s.overrides, &json!({"depthOfField": {"enabled": false}}));
        run("depth of field off", &s, &mut c, &mut steps);
        s.overrides = on;
        run("depth of field on again", &s, &mut c, &mut steps);
        finish(e, rig, &plate_path, w, h, dof, th, &quality, create_ms, &steps, &out_json);
        return;
    }
    // The short sequence of the memory share runs: a view change, the sensor response, and with depth of field the vignetting compensation, each followed by a view change.
    if std::env::var("TWEAK_SHORT").is_ok() {
        s.exposure = 1.0;
        run("exposure 0 to 1", &s, &mut c, &mut steps);
        if dof {
            merge(&mut s.overrides, &json!({"depthOfField": {"compensateVignetting": true}}));
            run("compensate vignetting on", &s, &mut c, &mut steps);
            s.exposure = 0.5;
            run("exposure 1 to 0.5", &s, &mut c, &mut steps);
        }
        s.rows.insert("sensorResponse", true);
        merge(&mut s.overrides, &json!({"sensor": {"olpf": {"enabled": true}, "mosaic": {"enabled": true}, "highlights": {"enabled": true}}}));
        run("sensor response on", &s, &mut c, &mut steps);
        s.exposure = 0.0;
        run("exposure after the sensor response", &s, &mut c, &mut steps);
        finish(e, rig, &plate_path, w, h, dof, th, &quality, create_ms, &steps, &out_json);
        return;
    }
    run("second frame, nothing changed", &s, &mut c, &mut steps);
    run("again, nothing changed", &s, &mut c, &mut steps);
    s.exposure = 1.0;
    run("exposure 0 to 1", &s, &mut c, &mut steps);
    s.exposure = 0.5;
    run("exposure 1 to 0.5", &s, &mut c, &mut steps);
    s.gains.insert("ghosts", 0.5);
    run("ghosts mix 1 to 0.5", &s, &mut c, &mut steps);
    s.gains.insert("glare", 2.0);
    run("glare mix 1 to 2", &s, &mut c, &mut steps);
    s.flare_tint = true;
    run("flare tint on", &s, &mut c, &mut steps);
    s.threshold = th * 2.0;
    run("threshold x2", &s, &mut c, &mut steps);
    let f0 = if dof { 2.8 } else { 1.3 };
    merge(&mut s.overrides, &json!({"iris": {"fNumber": f0 * 2.0}}));
    run("f-number x2", &s, &mut c, &mut steps);
    merge(&mut s.overrides, &json!({"sensor": {"focusDistanceMm": 3000.0, "z": "auto"}}));
    run("focus to 3 m", &s, &mut c, &mut steps);
    if dof && std::env::var("TWEAK_DOF_FIRST").is_ok() {
        merge(&mut s.overrides, &json!({"depthOfField": {"compensateVignetting": true}}));
        run("compensate vignetting on", &s, &mut c, &mut steps);
        merge(&mut s.overrides, &json!({"depthOfField": {"fill": true}}));
        run("fill on", &s, &mut c, &mut steps);
        merge(&mut s.overrides, &json!({"depthOfField": {"fill": false}}));
        run("fill off", &s, &mut c, &mut steps);
        s.exposure = 0.0;
        run("exposure 0.5 to 0 (with DoF)", &s, &mut c, &mut steps);
    }
    // Condition: a wear choice switches the Contamination row on and writes contamination sections (lensed_nuke_condition.wear_chosen); here the row and a front dust and smudge.
    s.rows.insert("contamination", true);
    s.gains.insert("contamination", 1.0);
    merge(&mut s.overrides, &json!({"contamination": {"front": {"dust": {"enabled": true}, "smudge": {"enabled": true}}}}));
    run("condition: wear on (contamination)", &s, &mut c, &mut steps);
    s.rows.insert("sensorResponse", true);
    merge(&mut s.overrides, &json!({"sensor": {"olpf": {"enabled": true}, "mosaic": {"enabled": true}, "highlights": {"enabled": true}}}));
    run("sensor response on", &s, &mut c, &mut steps);
    if dof && std::env::var("TWEAK_DOF_FIRST").is_err() {
        merge(&mut s.overrides, &json!({"depthOfField": {"fill": true}}));
        run("fill on", &s, &mut c, &mut steps);
        merge(&mut s.overrides, &json!({"depthOfField": {"compensateVignetting": true}}));
        run("compensate vignetting on", &s, &mut c, &mut steps);
        s.exposure = 0.0;
        run("exposure 0.5 to 0 (with DoF)", &s, &mut c, &mut steps);
    }
    // Edits of the pattern layer alone (glare, starburst size) and of the finishing stages alone (bloom), through the rig overrides as the Nuke rig panel sends them; with TWEAK_PATTERN set.
    if std::env::var("TWEAK_PATTERN").is_ok() {
        merge(&mut s.overrides, &json!({"starburst": {"size": 60.0}}));
        run("starburst size 40 to 60", &s, &mut c, &mut steps);
        merge(&mut s.overrides, &json!({"glare": {"exponent": 3.0}}));
        run("glare exponent 3", &s, &mut c, &mut steps);
        merge(&mut s.overrides, &json!({"sensor": {"bloom": {"gain": 0.05}}}));
        run("bloom gain 0.05", &s, &mut c, &mut steps);
    }
    finish(e, rig, &plate_path, w, h, dof, th, &quality, create_ms, &steps, &out_json);
}

// Writes the run's JSON record and destroys the engine.
#[allow(clippy::too_many_arguments)]
fn finish(e: *mut LensedEngine, rig: &str, plate_path: &Path, w: usize, h: usize, dof: bool, th: f64, quality: &str, create_ms: f64, steps: &[(String, BTreeMap<String, f64>)], out_json: &Path) {
    let doc = json!({
        "rig": rig,
        "plate": plate_path,
        "width": w,
        "height": h,
        "dof": dof,
        "threshold": th,
        "quality": if dof { quality.to_string() } else { String::new() },
        "share": std::env::var("TWEAK_SHARE").ok(),
        "createMs": create_ms,
        "engine": unsafe { CStr::from_ptr(lensed_engine_info(e)) }.to_string_lossy(),
        "steps": steps.iter().map(|(l, r)| json!({"step": l, "times": r})).collect::<Vec<_>>(),
    });
    std::fs::write(out_json, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    unsafe { lensed_engine_destroy(e) };
}
