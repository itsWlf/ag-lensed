// Every stage on at once through the native viewport (docs/RENDERING.md, GPU memory): the frame completes, the process's GPU memory stays within the memory model's prediction and the budget, an edit re-runs only the stages it reaches, the idle trim and switching stages off release what the model says, and forced budgets of 1 to 12 GB complete or refuse cleanly with the same picture.
// The plate is attic_shot01_depth.exr (1920 by 1080, RGBA and Z) from the folder LENSED_DEPTH_SAMPLES names; every test is skipped when it is unset.
// Process memory is sampled from the Windows GPU Process Memory counter (about once a second) while frames are drawn, and the engine's allocator report is read too; a sample above STOP_MIB stops the test.
// The 4K case (everything_on_4k_once) is ignored and also needs LENSED_GPU_4K=1; it is run once by hand after the 1080p battery passes with memory to spare, never at depth of field quality full.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_lib::native::render::Renderer;
use app_lib::native::viewport::{ScenePatch, ViewRequest};
use lensed_session::{BudgetSetting, Trim};
use serde_json::{Value, json};

const MIB: u64 = 1 << 20;
// The process's GPU memory past which a test stops at once.
const STOP_MIB: u64 = 13 * 1024;
// The memory beyond the model a process holds: the driver's context and the compiled pipelines (the baseline, measured), and the free space of the allocator's memory blocks, which measured 0.59 GB (26 percent of the 2.26 GB allocated) after the everything on frame at 1920 by 1080; the battery allows SLACK of the model for it and MARGIN more.
const MARGIN: u64 = 256 * MIB;
const SLACK: f64 = 0.35;

// The memory a process may hold beyond the baseline for a model of `bytes`.
fn allowance(bytes: u64) -> u64 {
    bytes + (bytes as f64 * SLACK) as u64 + MARGIN
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn samples() -> Option<PathBuf> {
    match std::env::var_os("LENSED_DEPTH_SAMPLES") {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => {
            println!("skipped: LENSED_DEPTH_SAMPLES is unset");
            None
        }
    }
}

// The lenses of the battery: the SIGMA Cine FF Classic 50mm lookalike and the Double Gauss.
fn lenses() -> Vec<PathBuf> {
    vec![repo().join("lenses/lookalike/sigma-cine-ff-classic/sigma-cine-ff-classic.50mm.json"), repo().join("lenses/dgauss.50mm.json")]
}

// The process's dedicated GPU memory in bytes from the Windows counter GPU Process Memory (Dedicated Usage), else from nvidia-smi, None when neither reports it.
// nvidia-smi reports no per process memory under the Windows display driver model, so the counter is read first; a read takes about a second.
fn process_bytes() -> Option<u64> {
    let pid = std::process::id();
    let query = format!("(Get-Counter '\\GPU Process Memory(pid_{pid}_*)\\Dedicated Usage' -ErrorAction SilentlyContinue).CounterSamples | Measure-Object CookedValue -Sum | ForEach-Object {{ [int64]$_.Sum }}");
    if let Ok(out) = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &query]).output()
        && let Ok(b) = String::from_utf8_lossy(&out.stdout).trim().parse::<u64>()
        && b > 0
    {
        return Some(b);
    }
    let out = std::process::Command::new("nvidia-smi").args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
        let mut parts = l.split(',').map(str::trim);
        let p: u32 = parts.next()?.parse().ok()?;
        let mib: u64 = parts.next()?.parse().ok()?;
        (p == pid).then_some(mib * MIB)
    })
}

// Samples the process's GPU memory on a thread as often as process_bytes answers, keeping the largest.
struct Sampler {
    stop: Arc<AtomicBool>,
    peak: Arc<AtomicU64>,
    over: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Sampler {
    fn start() -> Sampler {
        let (stop, peak, over) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let (s, p, o) = (stop.clone(), peak.clone(), over.clone());
        let thread = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                if let Some(b) = process_bytes() {
                    p.fetch_max(b, Ordering::Relaxed);
                    if b > STOP_MIB * MIB {
                        o.store(true, Ordering::Relaxed);
                    }
                }
            }
        });
        Sampler { stop, peak, over, thread: Some(thread) }
    }

    // The largest sample, and a panic when a sample passed STOP_MIB.
    fn finish(mut self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        assert!(!self.over.load(Ordering::Relaxed), "the process passed {STOP_MIB} MiB of GPU memory; the battery stops");
        self.peak.load(Ordering::Relaxed)
    }
}

fn gb(b: u64) -> String {
    format!("{:.2} GB", b as f64 / 1e9)
}

fn view(width: u32, height: u32, exposure: f64) -> ViewRequest {
    serde_json::from_value(json!({ "exposure": exposure, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": width, "height": height })).unwrap()
}

fn patch(v: Value) -> ScenePatch {
    serde_json::from_value(v).unwrap()
}

// The stages that may be switched, in the order of the reproduced failure, then the others.
const FAILURE_ORDER: [&str; 5] = ["depthOfField", "lensBlur", "ghosts", "barrel", "hood"];

// A rig of `lens` at `size` with the sections of `on` enabled (every one of ALL for everything on) and the depth of field at `quality`.
fn rig(lens: &PathBuf, size: [u32; 2], quality: &str, on: &[&str]) -> Value {
    let mut r: Value = serde_json::from_str(&std::fs::read_to_string(lens).unwrap()).unwrap();
    let has = |s: &str| on.contains(&s);
    r["sensor"]["cols"] = json!(size[0]);
    r["sensor"]["rows"] = json!(size[1]);
    r["sensor"]["height"] = json!(36.0 * size[1] as f64 / size[0] as f64);
    r["sensor"]["focusDistanceMm"] = json!(3000.0);
    r["depthOfField"] = json!({ "enabled": has("depthOfField"), "quality": quality });
    r["lensBlur"] = json!({ "enabled": has("lensBlur") });
    r["render"]["ghosts"] = json!(has("ghosts"));
    r["render"]["primary"] = json!(true);
    r["lens"]["barrel"] = json!({ "enabled": has("barrel") });
    r["lens"]["hood"] = json!({ "enabled": has("hood") });
    r["lens"]["edgeFinish"] = json!(if has("edgeScatter") { "inked" } else { "none" });
    r["starburst"] = json!({ "enabled": has("starburst") });
    r["glare"] = json!({ "enabled": has("glare") });
    r["edgeScatter"] = json!({ "enabled": has("edgeScatter") });
    let side = json!({ "dust": { "enabled": has("contamination") }, "scratches": { "enabled": has("contamination") }, "smudge": { "enabled": has("contamination") }, "haze": { "enabled": has("contamination") } });
    r["contamination"] = json!({ "enabled": has("contamination"), "front": side, "rear": side });
    for (k, s) in [("bloom", "bloom"), ("halation", "halation"), ("dust", "sensorDust"), ("noise", "response"), ("grain", "response")] {
        r["sensor"][k]["enabled"] = json!(has(s));
    }
    r
}

const ALL: [&str; 13] = ["depthOfField", "lensBlur", "ghosts", "barrel", "hood", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation", "sensorDust", "response"];

// `n` emitters on a spiral, as the many gate scene places them.
fn emitters(n: usize) -> Vec<Value> {
    lensed_pack::gate::many_emitters(n, 0.3).iter().map(|e| serde_json::to_value(e).unwrap()).collect()
}

// A renderer with the attic plate and its depth layer, or None when the engine did not start.
fn renderer(dir: &std::path::Path, file: &str) -> Renderer {
    let mut r = Renderer::new(repo());
    let path = dir.join(file);
    let plate = lensed_pack::plate::read_plate(&path, &Default::default(), lensed_core::color::WorkingSpace::Rec709).expect("plate").image;
    r.viewport.set_plate(Some(plate));
    r.viewport.set_depth(Some(json!({ "layers": [{ "path": path.to_string_lossy() }], "depthUnit": "m" }))).expect("depth layers");
    r
}

// Draws one frame, sampled; returns the frame time in ms and the largest process memory sample.
fn frame(r: &mut Renderer, v: &ViewRequest) -> Result<(f64, u64), String> {
    let s = Sampler::start();
    let t = Instant::now();
    let out = r.view_frame(v);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    // A frame shorter than one sample is read once after it; what it made is still held then.
    let peak = s.finish().max(process_bytes().unwrap_or(0));
    out.map(|_| (ms, peak)).map_err(|e| e.message)
}

// The stages that ran between two counts of Renderer::stage_runs.
fn ran(before: &[(&'static str, u64)], after: &[(&'static str, u64)]) -> Vec<&'static str> {
    before.iter().zip(after).filter(|(a, b)| b.1 > a.1).map(|(a, _)| a.0).collect()
}

const FINISHING: [&str; 3] = ["sensorDust", "sensorStage", "response"];

// The process memory once the engine has drawn an empty frame: the driver's context and the pipelines.
fn baseline(r: &mut Renderer, lens: &PathBuf) -> u64 {
    r.viewport.set_scene(&patch(json!({ "rig": rig(lens, [1920, 1080], "low", &[]), "emitters": [], "frame": 1 }))).unwrap();
    frame(r, &view(1200, 675, 0.0)).expect("empty frame");
    r.trim(Trim::Scene);
    std::thread::sleep(Duration::from_millis(2500));
    process_bytes().unwrap_or(0)
}

#[test]
fn everything_on_1080p() {
    let Some(dir) = samples() else { return };
    for lens in lenses() {
        println!("lens {}", lens.display());
        let mut r = renderer(&dir, "attic_shot01_depth.exr");
        let base = baseline(&mut r, &lens);
        println!("baseline {}", gb(base));
        let v = view(1200, 675, 0.0);
        for quality in ["low", "high"] {
            r.viewport.set_scene(&patch(json!({ "rig": rig(&lens, [1920, 1080], quality, &ALL), "emitters": emitters(64), "frame": 1 }))).unwrap();
            let (ms, peak) = frame(&mut r, &v).unwrap_or_else(|e| panic!("everything on at {quality}: {e}"));
            let m = r.engine_memory().expect("engine");
            println!(
                "{quality}: {ms:.0} ms, process peak {}, model peak {}, held {}, allocator {:?} (blocks {:?}), budget {}, cuts {:?}",
                gb(peak),
                gb(m.predicted_peak),
                gb(m.predicted_held),
                m.allocated.map(gb),
                m.reserved.map(gb),
                gb(m.budget.bytes),
                m.cuts
            );
            println!("{quality}: allocations by label: {:?}", m.allocations.iter().take(24).map(|(n, b)| format!("{n} {:.0} MB", *b as f64 / 1e6)).collect::<Vec<_>>());
            println!("{quality}: model by stage: {:?}", m.by_stage.iter().map(|(n, b)| format!("{n} {:.0} MB", *b as f64 / 1e6)).collect::<Vec<_>>());
            if peak > 0 {
                assert!(peak <= allowance(m.predicted_peak) + base, "measured {} over the model's {} plus the baseline and slack", gb(peak), gb(m.predicted_peak));
                // The engine's own allocations against the model, without the allocator's free space.
                if let Some(a) = m.allocated {
                    assert!(a <= m.predicted_peak + 64 * MIB, "the allocator holds {} over the model's {}", gb(a), gb(m.predicted_peak));
                }
                assert!(peak <= m.budget.bytes + base + MARGIN, "measured {} over the budget", gb(peak));
            }
            // An exposure change and a grain change re-run the finishing stages alone; a starburst change re-runs the stages before them.
            let before = r.stage_runs();
            let (t_exposure, _) = frame(&mut r, &view(1200, 675, 1.0)).unwrap();
            let after = r.stage_runs();
            assert!(ran(&before, &after).iter().all(|s| FINISHING.contains(s)), "exposure re-ran {:?}", ran(&before, &after));
            let mut grain = rig(&lens, [1920, 1080], quality, &ALL);
            grain["sensor"]["grain"]["gain"] = json!(2.0);
            r.viewport.set_scene(&patch(json!({ "rig": grain }))).unwrap();
            let before = r.stage_runs();
            let (t_grain, _) = frame(&mut r, &v).unwrap();
            let after = r.stage_runs();
            assert!(ran(&before, &after).iter().all(|s| FINISHING.contains(s)), "grain re-ran {:?}", ran(&before, &after));
            let mut star = grain.clone();
            star["starburst"]["gain"] = json!(0.3);
            r.viewport.set_scene(&patch(json!({ "rig": star }))).unwrap();
            let before = r.stage_runs();
            let (t_star, _) = frame(&mut r, &v).unwrap();
            let after = r.stage_runs();
            assert!(ran(&before, &after).contains(&"starburst"), "starburst did not re-run");
            println!("{quality}: second frame after exposure {t_exposure:.0} ms, after grain {t_grain:.0} ms, after starburst {t_star:.0} ms");
            // The idle trim: the scratch, then the scene.
            r.trim(Trim::Scratch);
            std::thread::sleep(Duration::from_millis(2500));
            let scratch = process_bytes().unwrap_or(0);
            let m = r.engine_memory().unwrap();
            println!("{quality}: after Trim::Scratch {} (model held {}), allocator {:?}", gb(scratch), gb(m.predicted_held), m.allocated.map(gb));
            r.trim(Trim::Scene);
            std::thread::sleep(Duration::from_millis(2500));
            let idle = process_bytes().unwrap_or(0);
            println!("{quality}: after Trim::Scene {} (baseline {}), allocator {:?}", gb(idle), gb(base), r.engine_memory().and_then(|m| m.allocated).map(gb));
            if idle > 0 {
                assert!(idle <= base + MARGIN, "the idle footprint {} is over the baseline {} plus the margin", gb(idle), gb(base));
            }
        }
        // The stages switched on one at a time in the order of the reproduced failure, then the rest.
        let mut on: Vec<&str> = Vec::new();
        for s in FAILURE_ORDER.iter().chain(ALL.iter().filter(|s| !FAILURE_ORDER.contains(s))) {
            on.push(s);
            r.viewport.set_scene(&patch(json!({ "rig": rig(&lens, [1920, 1080], "low", &on), "emitters": emitters(64) }))).unwrap();
            let (ms, peak) = frame(&mut r, &v).unwrap_or_else(|e| panic!("with {on:?}: {e}"));
            let m = r.engine_memory().unwrap();
            println!("+{s}: {ms:.0} ms, process peak {}, model peak {}", gb(peak), gb(m.predicted_peak));
            if peak > 0 {
                assert!(peak <= allowance(m.predicted_peak) + base, "+{s}: measured {} over the model's {}", gb(peak), gb(m.predicted_peak));
            }
        }
        // Each stage switched off releases about its modeled bytes.
        for s in ALL {
            let all: Vec<&str> = ALL.to_vec();
            let without: Vec<&str> = ALL.iter().copied().filter(|x| *x != s).collect();
            r.viewport.set_scene(&patch(json!({ "rig": rig(&lens, [1920, 1080], "low", &all) }))).unwrap();
            // Held between frames, as the model's held bytes count them: no trim between.
            frame(&mut r, &v).unwrap();
            std::thread::sleep(Duration::from_millis(2500));
            let (with_bytes, with_model) = (process_bytes().unwrap_or(0), r.engine_memory().unwrap().predicted_held);
            r.viewport.set_scene(&patch(json!({ "rig": rig(&lens, [1920, 1080], "low", &without) }))).unwrap();
            frame(&mut r, &v).unwrap();
            std::thread::sleep(Duration::from_millis(2500));
            let (without_bytes, without_model) = (process_bytes().unwrap_or(0), r.engine_memory().unwrap().predicted_held);
            let modeled = with_model.saturating_sub(without_model);
            let measured = with_bytes.saturating_sub(without_bytes);
            println!("-{s}: measured drop {}, modeled {}", gb(measured), gb(modeled));
            // The allocator returns memory by whole blocks, so a drop is checked once it spans several.
            if modeled > 256 * MIB && with_bytes > 0 {
                assert!(measured * 2 >= modeled, "-{s}: dropped {} of a modeled {}", gb(measured), gb(modeled));
            }
        }
        // A drag: an emitter moved 20 times, with the frame time and what the engine made per frame.
        let mut times = Vec::new();
        let made_before = r.engine_memory().unwrap().made.1;
        for k in 0..20 {
            let mut list = emitters(64);
            list[0]["dir"] = json!([-0.2 + 0.02 * k as f64, 0.05, -1.0]);
            r.viewport.set_scene(&patch(json!({ "emitters": list }))).unwrap();
            times.push(frame(&mut r, &v).unwrap().0);
        }
        let made = r.engine_memory().unwrap().made.1 - made_before;
        times.sort_by(f64::total_cmp);
        println!("drag: median {:.0} ms, max {:.0} ms, made {} over 20 frames", times[10], times[19], gb(made));
        // Closing the plate and trimming returns to the baseline.
        r.viewport.set_plate(None);
        r.viewport.set_depth(None).unwrap();
        frame(&mut r, &v).unwrap();
        r.trim(Trim::Scene);
        std::thread::sleep(Duration::from_millis(2500));
        let closed = process_bytes().unwrap_or(0);
        println!("plate closed and trimmed: {} (baseline {})", gb(closed), gb(base));
        if closed > 0 {
            assert!(closed <= base + MARGIN);
        }
    }
}

#[test]
fn forced_budgets_1080p() {
    let Some(dir) = samples() else { return };
    let lens = lenses().pop().unwrap();
    let mut reference = None;
    for budget_gb in [None, Some(12u64), Some(8), Some(6), Some(4), Some(3), Some(2), Some(1)] {
        let mut r = renderer(&dir, "attic_shot01_depth.exr");
        let base = baseline(&mut r, &lens);
        if let Some(g) = budget_gb {
            r.set_budget(BudgetSetting { bytes: Some(g << 30), ..Default::default() });
        }
        r.viewport.set_scene(&patch(json!({ "rig": rig(&lens, [1920, 1080], "low", &ALL), "emitters": emitters(64), "frame": 1 }))).unwrap();
        let v = view(1200, 675, 0.0);
        match frame(&mut r, &v) {
            Ok((ms, peak)) => {
                let m = r.engine_memory().unwrap();
                println!("{budget_gb:?} GB: {ms:.0} ms, process peak {}, allocator {:?}, cuts {:?}", gb(peak), m.allocated.map(gb), m.cuts);
                if let (Some(g), Some(a)) = (budget_gb, m.allocated) {
                    assert!(a <= g << 30, "the allocator holds {} over the forced budget", gb(a));
                    if peak > 0 {
                        assert!(peak <= (g << 30) + base + MARGIN, "measured {} over the forced budget", gb(peak));
                    }
                }
                let (stats, _) = r.view_readback(&v, 0.0).unwrap();
                match reference {
                    None => reference = Some(stats.sum),
                    Some(s) => {
                        let rel = (stats.sum - s).abs() / s.abs().max(1e-12);
                        println!("  sum {} against the unconstrained {s}: {rel:.2e}", stats.sum);
                        assert!(rel <= 1e-4, "the picture changed with the budget: {rel:.2e}");
                    }
                }
            }
            Err(e) => {
                println!("{budget_gb:?} GB: refused: {e}");
                assert!(e.starts_with("GPU memory:"), "a failure that is not a clean refusal: {e}");
            }
        }
    }
}

#[test]
fn reused_depth_of_field_buffers_draw_the_same_frame() {
    let Some(dir) = samples() else { return };
    let lens = lenses().pop().unwrap();
    let mut r = renderer(&dir, "attic_shot01_depth.exr");
    let v = view(1200, 675, 0.0);
    let mut sums = Vec::new();
    for quality in ["low", "preview", "low"] {
        r.viewport.set_scene(&patch(json!({ "rig": rig(&lens, [1920, 1080], quality, &["depthOfField"]), "emitters": [], "frame": 1 }))).unwrap();
        frame(&mut r, &v).unwrap();
        sums.push(r.view_readback(&v, 0.0).unwrap().0.sum);
    }
    let rel = (sums[2] - sums[0]).abs() / sums[0].abs().max(1e-12);
    println!("low {} then low again after preview {}: {rel:.2e}", sums[0], sums[2]);
    assert!(rel <= 4e-5);
}

#[test]
#[ignore]
fn everything_on_4k_once() {
    let Some(dir) = samples() else { return };
    if std::env::var("LENSED_GPU_4K").ok().as_deref() != Some("1") {
        println!("skipped: LENSED_GPU_4K is not 1");
        return;
    }
    let lens = lenses().remove(0);
    let mut r = renderer(&dir, "attic_shot01_4k_depth.exr");
    r.viewport.set_scene(&patch(json!({ "rig": rig(&lens, [3840, 2160], "low", &ALL), "emitters": emitters(64), "frame": 1 }))).unwrap();
    match frame(&mut r, &view(1200, 675, 0.0)) {
        Ok((ms, peak)) => {
            let m = r.engine_memory().unwrap();
            println!("4K: {ms:.0} ms, process peak {}, model peak {}, cuts {:?}", gb(peak), gb(m.predicted_peak), m.cuts);
            assert!(peak < 12 << 30, "4K peak {}", gb(peak));
        }
        Err(e) => {
            println!("4K refused: {e}");
            assert!(e.starts_with("GPU memory:"), "{e}");
        }
    }
}
