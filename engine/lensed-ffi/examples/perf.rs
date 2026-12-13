// Measures the plugin frame through the C ABI over a fixed matrix of rigs, scenes, and sizes, and checks that a build draws the same images as a saved reference.
//
// perf bench [options] times every case and prints a table of medians: the ABI stages (plate, extract, render, layer) and, with LENSED_PROFILE=1, the named stages the engine records (lensed_core::profile) with GPU stage times from timestamp queries; --json PATH writes every number.
// perf reference [options] renders every case and saves the composite and every layer as raw float32 under --dir (out/perf/reference by default).
// perf compare [options] renders every case with this build and compares each layer with the reference in --dir; it exits with status 1 when a layer is past the threshold.
//
// Options:
//   --rigs a,b       rig files from the repository root (the matrix's seven by default)
//   --scenes a,b     static, moving, twenty, tracking (all by default)
//   --sizes WxH,...  1920x1080,3840x2160 by default
//   --frames N       measured frames of bench, after the warmup frames (8)
//   --warmup N       frames of bench left out of the medians (2)
//   --layer NAME     the layer bench reads back (composite); "all" reads every layer
//   --json PATH      where bench writes its numbers
//   --dir PATH       the reference folder of reference and compare
//   --max-rel X      compare: largest relative RMS difference a layer may have (default below)
//   --max-peak X     compare: largest absolute difference over the layer's peak a layer may have (default below)
//   --repeat N       compare: also draws the last frame N - 1 more times on the same engine and reports the spread against the first draw
//
// Scenes, on a plate of a dim gradient with bright discs, extracted at threshold 4:
//   static    two discs, the same plate every frame
//   moving    two discs, the second 16 pixels further right every frame, so every frame repacks the scene
//   twenty    twenty discs, the first moving 16 pixels every frame
//   tracking  moving, extracted through the tracker
// The reference and the compare draw frames 0, 1, and 2 of a case on a new engine: the composite of frames 0 and 1, and every layer of frame 2.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lensed_ffi::*;

const RIGS: [&str; 7] = [
    "lenses/dgauss.50mm.json",
    "lenses/masterprime-2004.50mm.json",
    "lenses/cooke-anamorphic-zoom-2013.40mm.json",
    "lenses/patents/photo/US20150146085_Example01P.json",
    "lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json",
    "lenses/lookalike/canon-sumire/canon-sumire.50mm.json",
    "lenses/patents/photo/JP2001-083421_Example01P.json",
];

const SCENES: [&str; 4] = ["static", "moving", "twenty", "tracking"];

const SIZES: [[usize; 2]; 2] = [[1920, 1080], [3840, 2160]];

const THRESHOLD: f64 = 4.0;

// Frames the reference and the compare draw; the last one reads back every layer.
const GATE_FRAMES: u32 = 3;

// Gate thresholds; the measured spread of the unmodified engine they rest on is in the profile notes.
const MAX_REL: f64 = 1e-5;
const MAX_PEAK: f64 = 1e-4;

fn repo() -> PathBuf {
    std::env::var_os("LENSED_REPO").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

struct Case {
    rig: String,
    scene: &'static str,
    size: [usize; 2],
}

impl Case {
    fn name(&self) -> String {
        let stem = Path::new(&self.rig).file_stem().map_or("rig".into(), |s| s.to_string_lossy().into_owned());
        format!("{}_{}_{}x{}", stem.replace('.', "-"), self.scene, self.size[0], self.size[1])
    }
}

// The discs of a scene at a frame: center x and y in pixels, radius in pixels, and RGB radiance.
fn discs(scene: &str, w: usize, h: usize, frame: u32) -> Vec<(f64, f64, f64, [f32; 3])> {
    let (wf, hf) = (w as f64, h as f64);
    let shift = if scene == "static" { 0.0 } else { 16.0 * frame as f64 };
    if scene == "twenty" {
        return (0..20)
            .map(|i| {
                let x = (0.12 + 0.19 * (i % 5) as f64) * wf + if i == 0 { shift } else { 0.0 };
                let y = (0.2 + 0.2 * (i / 5) as f64 + 0.03 * ((i * 7) % 3) as f64) * hf;
                let v = 30.0 + ((i * 13) % 50) as f32;
                (x, y, 3.0 + (i % 4) as f64, [v, v * 0.9, v * 0.75])
            })
            .collect();
    }
    vec![(0.3 * wf, 0.4 * hf, 6.0, [50.0, 50.0, 50.0]), (0.5 * wf + shift, 0.62 * hf, 4.0, [80.0, 60.0, 40.0])]
}

// The plate of a scene at a frame: a dim gradient below the threshold and the scene's discs, RGB rows top first.
fn plate(scene: &str, w: usize, h: usize, frame: u32) -> Vec<f32> {
    let mut out = vec![0f32; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let g = 0.02 + 0.03 * x as f32 / w as f32;
            let o = (y * w + x) * 3;
            out[o..o + 3].copy_from_slice(&[g, g, g]);
        }
    }
    for (cx, cy, r, c) in discs(scene, w, h, frame) {
        let (x0, x1) = (((cx - r).floor().max(0.0)) as usize, ((cx + r).ceil().min(w as f64)) as usize);
        let (y0, y1) = (((cy - r).floor().max(0.0)) as usize, ((cy + r).ceil().min(h as f64)) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
                if dx * dx + dy * dy <= r * r {
                    let o = (y * w + x) * 3;
                    out[o..o + 3].copy_from_slice(&c);
                }
            }
        }
    }
    out
}

fn last_error() -> String {
    unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy().into_owned()
}

fn check(status: LensedStatus, step: &str) {
    if status != LENSED_OK {
        panic!("{step}: {}", last_error());
    }
}

// One engine with a case's rig and sensor size.
struct Engine(*mut LensedEngine);

impl Engine {
    fn new(case: &Case) -> Engine {
        let kernels = CString::new(repo().join("kernels").to_string_lossy().as_bytes()).unwrap();
        let options = LensedEngineOptions { kernels_dir: kernels.as_ptr(), force_f16: 0 };
        let e = unsafe { lensed_engine_create(&options) };
        assert!(!e.is_null(), "engine: {}", last_error());
        let text = std::fs::read_to_string(repo().join(&case.rig)).unwrap_or_else(|err| panic!("{}: {err}", case.rig));
        let rig = CString::new(text).unwrap();
        unsafe {
            check(lensed_scene_set_rig_json(e, rig.as_ptr()), "rig");
            check(lensed_scene_set_sensor_size(e, case.size[0] as u32, case.size[1] as u32), "sensor size");
        }
        Engine(e)
    }

    // Sets the case's plate for `frame` and extracts its sources.
    fn input(&self, case: &Case, frame: u32, data: &[f32]) {
        let [w, h] = case.size;
        unsafe {
            check(lensed_scene_set_plate(self.0, w as u32, h as u32, 3, data.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
            check(lensed_scene_set_frame(self.0, frame), "frame");
        }
    }

    fn extract(&self, case: &Case) {
        let track = (case.scene == "tracking") as i32;
        unsafe { check(lensed_scene_extract_emitters(self.0, THRESHOLD, track, std::ptr::null_mut(), 0, std::ptr::null_mut()), "extract") };
    }

    // Renders with exposure 0 and unit gains, reading back `layers` (every layer when empty).
    fn render(&self, layers: &[CString]) {
        let ptrs: Vec<*const std::ffi::c_char> = layers.iter().map(|l| l.as_ptr()).collect();
        let (lp, lc) = if ptrs.is_empty() { (std::ptr::null(), 0) } else { (ptrs.as_ptr(), ptrs.len()) };
        let view = LensedView {
            exposure: 0.0,
            use_rig_exposure: 0,
            per_ghost: 0,
            gains: std::ptr::null(),
            gain_count: 0,
            cancel: None,
            cancel_user: std::ptr::null_mut(),
            layers: lp,
            layer_count: lc,
        };
        unsafe { check(lensed_render(self.0, &view), "render") };
    }

    fn layer_names(&self) -> Vec<String> {
        let mut len = 0usize;
        unsafe { check(lensed_layer_names(self.0, std::ptr::null_mut(), 0, &mut len), "layer names") };
        let mut buf = vec![0u8; len + 1];
        unsafe { check(lensed_layer_names(self.0, buf.as_mut_ptr() as *mut std::ffi::c_char, buf.len(), &mut len), "layer names") };
        String::from_utf8_lossy(&buf[..len]).lines().map(str::to_string).filter(|s| !s.is_empty()).collect()
    }

    fn layer(&self, name: &str, out: &mut Vec<f32>) -> [usize; 2] {
        let n = CString::new(name).unwrap();
        let (mut w, mut h, mut c) = (0u32, 0u32, 0u32);
        unsafe { check(lensed_layer_get(self.0, n.as_ptr(), &mut w, &mut h, &mut c, std::ptr::null_mut(), 0), "layer size") };
        out.resize((w * h * c) as usize, 0.0);
        unsafe { check(lensed_layer_get(self.0, n.as_ptr(), &mut w, &mut h, &mut c, out.as_mut_ptr(), out.len()), "layer") };
        [w as usize, h as usize]
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { lensed_engine_destroy(self.0) };
    }
}

struct Options {
    rigs: Vec<String>,
    scenes: Vec<&'static str>,
    sizes: Vec<[usize; 2]>,
    frames: usize,
    warmup: usize,
    layer: String,
    json: Option<PathBuf>,
    dir: PathBuf,
    max_rel: f64,
    max_peak: f64,
    repeat: usize,
}

fn parse(args: &[String]) -> Options {
    let mut o = Options {
        rigs: RIGS.iter().map(|s| s.to_string()).collect(),
        scenes: SCENES.to_vec(),
        sizes: SIZES.to_vec(),
        frames: 8,
        warmup: 2,
        layer: "composite".into(),
        json: None,
        dir: repo().join("out/perf/reference"),
        max_rel: MAX_REL,
        max_peak: MAX_PEAK,
        repeat: 1,
    };
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_else(|| panic!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--rigs" => o.rigs = v.split(',').map(str::to_string).collect(),
            "--scenes" => o.scenes = v.split(',').map(|s| *SCENES.iter().find(|k| **k == s).unwrap_or_else(|| panic!("unknown scene {s}"))).collect(),
            "--sizes" => {
                o.sizes = v
                    .split(',')
                    .map(|s| {
                        let (a, b) = s.split_once('x').expect("size WxH");
                        [a.parse().unwrap(), b.parse().unwrap()]
                    })
                    .collect()
            }
            "--frames" => o.frames = v.parse().unwrap(),
            "--warmup" => o.warmup = v.parse().unwrap(),
            "--layer" => o.layer = v,
            "--json" => o.json = Some(PathBuf::from(v)),
            "--dir" => o.dir = PathBuf::from(v),
            "--max-rel" => o.max_rel = v.parse().unwrap(),
            "--max-peak" => o.max_peak = v.parse().unwrap(),
            "--repeat" => o.repeat = v.parse::<usize>().unwrap().max(1),
            other => panic!("unknown option {other}"),
        }
        i += 2;
    }
    o
}

fn cases(o: &Options) -> Vec<Case> {
    let mut out = Vec::new();
    for size in &o.sizes {
        for rig in &o.rigs {
            for scene in &o.scenes {
                out.push(Case { rig: rig.clone(), scene, size: *size });
            }
        }
    }
    out
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if s.is_empty() {
        return f64::NAN;
    }
    s[s.len() / 2]
}

// The named stage times recorded since the last call (lensed_core::profile), summed per name, with the number of records of each.
fn profile_records() -> BTreeMap<String, (f64, usize)> {
    let mut out: BTreeMap<String, (f64, usize)> = BTreeMap::new();
    for (name, ms) in lensed_core::profile::take() {
        let e = out.entry(name).or_default();
        e.0 += ms;
        e.1 += 1;
    }
    out
}

fn bench(o: &Options) {
    let wanted: Vec<CString> = if o.layer == "all" { Vec::new() } else { vec![CString::new(o.layer.as_str()).unwrap()] };
    let mut results = Vec::new();
    let started = Instant::now();
    let mut info = String::new();
    for case in cases(o) {
        let [w, h] = case.size;
        let plates: Vec<Vec<f32>> = (0..(o.warmup + o.frames) as u32).map(|f| plate(case.scene, w, h, f)).collect();
        let t = Instant::now();
        let e = Engine::new(&case);
        let create_ms = t.elapsed().as_secs_f64() * 1e3;
        if info.is_empty() {
            info = unsafe { CStr::from_ptr(lensed_engine_info(e.0)) }.to_string_lossy().into_owned();
        }
        let _ = profile_records();
        let names = ["plate", "extract", "render", "layer", "total"];
        let mut abi: Vec<Vec<f64>> = vec![Vec::new(); names.len()];
        let mut stages: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut out = Vec::new();
        for (frame, data) in plates.iter().enumerate() {
            let t0 = Instant::now();
            e.input(&case, frame as u32, data);
            let t1 = t0.elapsed().as_secs_f64();
            e.extract(&case);
            let t2 = t0.elapsed().as_secs_f64();
            e.render(&wanted);
            let t3 = t0.elapsed().as_secs_f64();
            let read = if o.layer == "all" { "composite" } else { o.layer.as_str() };
            e.layer(read, &mut out);
            let t4 = t0.elapsed().as_secs_f64();
            let records = profile_records();
            if frame < o.warmup {
                continue;
            }
            for (i, v) in [t1, t2 - t1, t3 - t2, t4 - t3, t4].iter().enumerate() {
                abi[i].push(v * 1e3);
            }
            for (name, (ms, n)) in records {
                stages.entry(name.clone()).or_default().push(ms);
                counts.insert(name, n);
            }
        }
        let frames_seen = o.frames;
        let medians: BTreeMap<&str, f64> = names.iter().zip(&abi).map(|(n, v)| (*n, median(v))).collect();
        // A stage missing from some frames counts 0 ms in them.
        let stage_medians: BTreeMap<String, f64> = stages
            .into_iter()
            .map(|(k, mut v)| {
                v.resize(frames_seen, 0.0);
                (k, median(&v))
            })
            .collect();
        println!(
            "{:<58} total {:8.1}  plate {:6.1}  extract {:6.1}  render {:8.1}  layer {:6.1}  (create {:.0} ms)",
            case.name(),
            medians["total"],
            medians["plate"],
            medians["extract"],
            medians["render"],
            medians["layer"],
            create_ms
        );
        print_stages(&stage_medians, medians["total"]);
        std::io::stdout().flush().ok();
        results.push(serde_json::json!({
            "case": case.name(),
            "rig": case.rig,
            "scene": case.scene,
            "width": w,
            "height": h,
            "createMs": create_ms,
            "abi": medians,
            "stages": stage_medians,
            "counts": counts,
        }));
        drop(e);
    }
    let elapsed = started.elapsed().as_secs_f64();
    println!("{} cases in {:.0} s on {info}", results.len(), elapsed);
    if let Some(path) = &o.json {
        let doc = serde_json::json!({
            "engine": info,
            "frames": o.frames,
            "warmup": o.warmup,
            "layer": o.layer,
            "profile": std::env::var("LENSED_PROFILE").unwrap_or_default(),
            "seconds": elapsed,
            "cases": results,
        });
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(path, serde_json::to_string_pretty(&doc).unwrap()).expect("write json");
        println!("wrote {}", path.display());
    }
}

// Prints the stage medians in name order, indented by their depth in the dotted name, with their share of the frame; a count.* record is a number, not a time.
fn print_stages(stages: &BTreeMap<String, f64>, total: f64) {
    for (name, ms) in stages {
        if name.starts_with("count.") {
            println!("    {name:<44} {ms:8.0}");
            continue;
        }
        let depth = name.matches('.').count();
        println!("    {:indent$}{:<width$} {:8.2} ms {:5.1}%", "", name, ms, 100.0 * ms / total, indent = depth * 2, width = 44 - depth * 2);
    }
}

// Draws the gate frames of a case on a new engine and hands each layer to `sink` with its frame, name, and size.
fn gate_frames(case: &Case, mut sink: impl FnMut(&Engine, u32, &str, [usize; 2], &[f32])) -> Engine {
    let [w, h] = case.size;
    let e = Engine::new(case);
    let composite = [CString::new("composite").unwrap()];
    let mut buf = Vec::new();
    for frame in 0..GATE_FRAMES {
        let data = plate(case.scene, w, h, frame);
        e.input(case, frame, &data);
        e.extract(case);
        let last = frame + 1 == GATE_FRAMES;
        e.render(if last { &[] } else { &composite });
        let names = if last { e.layer_names() } else { vec!["composite".to_string()] };
        for name in names {
            let size = e.layer(&name, &mut buf);
            sink(&e, frame, &name, size, &buf);
        }
    }
    e
}

fn reference(o: &Options) {
    let started = Instant::now();
    let mut bytes = 0u64;
    for case in cases(o) {
        let dir = o.dir.join(case.name());
        std::fs::create_dir_all(&dir).expect("reference folder");
        let mut layers = Vec::new();
        drop(gate_frames(&case, |_, frame, name, size, data| {
            let file = format!("f{frame}_{name}.f32");
            let raw: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
            bytes += raw.len() as u64;
            std::fs::write(dir.join(&file), raw).expect("write layer");
            layers.push(serde_json::json!({ "frame": frame, "name": name, "file": file, "width": size[0], "height": size[1], "channels": 3 }));
        }));
        let manifest =
            serde_json::json!({ "case": case.name(), "rig": case.rig, "scene": case.scene, "width": case.size[0], "height": case.size[1], "layers": layers });
        std::fs::write(dir.join("manifest.json"), serde_json::to_string_pretty(&manifest).unwrap()).expect("write manifest");
        println!("{} {} layers", case.name(), layers.len());
        std::io::stdout().flush().ok();
    }
    println!("wrote {:.1} GB under {} in {:.0} s", bytes as f64 / 1e9, o.dir.display(), started.elapsed().as_secs_f64());
}

// The difference of a layer from a reference: the largest absolute difference, the reference's peak absolute value, the relative RMS difference, and whether the finite values agree.
#[derive(Clone, Copy, Default)]
struct Diff {
    max_abs: f64,
    peak: f64,
    rel_rms: f64,
    finite_match: bool,
}

impl Diff {
    fn of(a: &[f32], reference: &[f32]) -> Diff {
        let (mut max_abs, mut peak, mut d2, mut r2) = (0f64, 0f64, 0f64, 0f64);
        let mut finite_match = a.len() == reference.len();
        for (x, r) in a.iter().zip(reference) {
            if x.is_finite() != r.is_finite() {
                finite_match = false;
                continue;
            }
            if !r.is_finite() {
                continue;
            }
            let d = (*x as f64 - *r as f64).abs();
            max_abs = max_abs.max(d);
            peak = peak.max((*r as f64).abs());
            d2 += d * d;
            r2 += *r as f64 * *r as f64;
        }
        let rel_rms = if r2 > 0.0 {
            (d2 / r2).sqrt()
        } else if d2 > 0.0 {
            f64::INFINITY
        } else {
            0.0
        };
        Diff { max_abs, peak, rel_rms, finite_match }
    }

    fn peak_fraction(&self) -> f64 {
        if self.peak > 0.0 {
            self.max_abs / self.peak
        } else if self.max_abs > 0.0 {
            f64::INFINITY
        } else {
            0.0
        }
    }

    fn passes(&self, o: &Options) -> bool {
        self.finite_match && self.rel_rms <= o.max_rel && self.peak_fraction() <= o.max_peak
    }
}

fn compare(o: &Options) -> bool {
    let started = Instant::now();
    let mut failed = 0usize;
    let mut checked = 0usize;
    // The largest of each measure over every layer, against the reference and between draws on one engine.
    let mut worst = [0f64; 2];
    let mut worst_case = [String::new(), String::new()];
    let mut spread = [0f64; 2];
    for case in cases(o) {
        let dir = o.dir.join(case.name());
        let manifest: serde_json::Value = match std::fs::read_to_string(dir.join("manifest.json")) {
            Ok(t) => serde_json::from_str(&t).expect("manifest"),
            Err(_) => {
                println!("{} FAIL no reference in {}", case.name(), dir.display());
                failed += 1;
                continue;
            }
        };
        let listed: Vec<(u64, String, String)> = manifest["layers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (l["frame"].as_u64().unwrap(), l["name"].as_str().unwrap().to_string(), l["file"].as_str().unwrap().to_string()))
            .collect();
        let mut seen = Vec::new();
        let mut lines = Vec::new();
        let mut last_draw: BTreeMap<String, Vec<f32>> = BTreeMap::new();
        let e = gate_frames(&case, |_, frame, name, _, data| {
            seen.push((frame as u64, name.to_string()));
            if frame + 1 == GATE_FRAMES && o.repeat > 1 {
                last_draw.insert(name.to_string(), data.to_vec());
            }
            let Some((_, _, file)) = listed.iter().find(|(f, n, _)| *f == frame as u64 && n == name) else {
                lines.push(format!("  f{frame} {name:<16} FAIL not in the reference"));
                failed += 1;
                return;
            };
            let raw = std::fs::read(dir.join(file)).expect("reference layer");
            let r: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let d = Diff::of(data, &r);
            checked += 1;
            let ok = d.passes(o);
            if !ok {
                failed += 1;
            }
            if d.rel_rms > worst[0] {
                worst[0] = d.rel_rms;
                worst_case[0] = format!("{} f{frame} {name}", case.name());
            }
            if d.peak_fraction() > worst[1] {
                worst[1] = d.peak_fraction();
                worst_case[1] = format!("{} f{frame} {name}", case.name());
            }
            lines.push(format!(
                "  f{frame} {name:<16} max abs {:.3e}  peak {:.3e}  max/peak {:.3e}  rel rms {:.3e}{}",
                d.max_abs,
                d.peak,
                d.peak_fraction(),
                d.rel_rms,
                if ok { "" } else { "  FAIL" }
            ));
        });
        for (f, n, _) in &listed {
            if !seen.iter().any(|(sf, sn)| sf == f && sn == n) {
                lines.push(format!("  f{f} {n:<16} FAIL in the reference, not drawn"));
                failed += 1;
            }
        }
        // Draws the last frame again on the same engine, which repacks nothing, and compares each draw with the first.
        for _ in 1..o.repeat {
            e.render(&[]);
            let mut buf = Vec::new();
            for (name, first) in &last_draw {
                e.layer(name, &mut buf);
                let d = Diff::of(&buf, first);
                spread[0] = spread[0].max(d.rel_rms);
                spread[1] = spread[1].max(d.peak_fraction());
            }
        }
        drop(e);
        let bad = lines.iter().any(|l| l.contains("FAIL"));
        println!("{} {}", case.name(), if bad { "FAIL" } else { "ok" });
        for l in lines {
            println!("{l}");
        }
        std::io::stdout().flush().ok();
    }
    println!("largest relative RMS difference {:.3e} ({})", worst[0], worst_case[0]);
    println!("largest max abs over peak {:.3e} ({})", worst[1], worst_case[1]);
    if o.repeat > 1 {
        println!("redraws on one engine: largest relative RMS {:.3e}, largest max abs over peak {:.3e}", spread[0], spread[1]);
    }
    println!(
        "{checked} layers checked, {failed} failed, thresholds rel rms {:.1e} and max/peak {:.1e}, {:.0} s",
        o.max_rel,
        o.max_peak,
        started.elapsed().as_secs_f64()
    );
    failed == 0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first() else {
        eprintln!("perf bench|reference|compare [options]");
        std::process::exit(2);
    };
    let o = parse(&args[1..]);
    match command.as_str() {
        "bench" => bench(&o),
        "reference" => reference(&o),
        "compare" => {
            if !compare(&o) {
                std::process::exit(1);
            }
        }
        other => {
            eprintln!("unknown command {other}: perf bench|reference|compare [options]");
            std::process::exit(2);
        }
    }
}
