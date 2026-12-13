// Checks of the calls a host with many engines uses (docs/PLUGINS.md, Memory): the memory policy, the render cache, the engine pool, and the GPU release.
// Every test here opens a GPU device.
// Results are compared at the tolerance of two independent draws of the same scene, measured in each test (docs/PLUGINS.md: the GPU blends ghosts in no fixed order).

use lensed_ffi::*;
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::SceneInput;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};

// The scene with the sensor noise and grain off.
// A noise or grain sample is quantized, so the last-bit differences of two draws (DRAWS) move a few samples by a whole quantum; without them two draws differ by those last bits alone.
fn quiet(mut input: SceneInput) -> SceneInput {
    input.rig.sensor.noise.enabled = false;
    input.rig.sensor.grain.enabled = false;
    input
}

// Every test here plans its engines against one shared GPU device (most of its memory at the default share), so the tests take this lock and run one at a time.
static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Takes the lock of GPU, also when a test that failed while holding it poisoned it.
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|p| p.into_inner())
}

fn repo() -> PathBuf {
    std::env::var_os("LENSED_REPO").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

fn last_error() -> String {
    unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy().into_owned()
}

fn check(status: LensedStatus, what: &str) {
    assert_eq!(status, LENSED_OK, "{what}: {}", last_error());
}

fn dgauss() -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap()).unwrap()
}

// A gate scene of the Double Gauss (lensed_pack::gate::scene) at frame `frame`: "plate" is the synthetic window plate with its extracted emitters, "emitter" one test emitter, "many" 24 emitters on a spiral.
fn scene(kind: &str, frame: u32) -> SceneInput {
    quiet(gate::scene(kind, &dgauss(), &STAGE_FLAGS, 24, frame).unwrap())
}

// An engine made by lensed_engine_create, or by lensed_engine_create_pooled when `pooled`.
fn engine(pooled: bool) -> *mut LensedEngine {
    let e = unsafe {
        if pooled {
            lensed_engine_create_pooled(std::ptr::null())
        } else {
            lensed_engine_create(std::ptr::null())
        }
    };
    assert!(!e.is_null(), "engine: {}", last_error());
    e
}

// Sets every input of `input` on an engine: the rig, the plate in linear Rec. 709, the emitters, and the frame.
fn set(e: *mut LensedEngine, input: &SceneInput) {
    let rig = CString::new(input.rig.to_json()).unwrap();
    let emitters: Vec<LensedEmitter> = input
        .emitters
        .iter()
        .map(|m| LensedEmitter { dir: m.dir, distance_mm: m.distance_mm.unwrap_or(0.0), radiance: m.radiance, angular_radius: m.angular_radius })
        .collect();
    unsafe {
        check(lensed_scene_set_rig_json(e, rig.as_ptr()), "rig");
        match &input.plate {
            Some(p) => check(lensed_scene_set_plate(e, p.width, p.height, 3, p.data.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate"),
            None => check(lensed_scene_set_plate(e, 0, 0, 0, std::ptr::null(), LENSED_COLORSPACE_LINEAR_REC709), "no plate"),
        }
        check(lensed_scene_set_emitters(e, emitters.as_ptr(), emitters.len()), "emitters");
        check(lensed_scene_set_frame(e, input.frame), "frame");
    }
}

// Renders the composite at exposure `exposure` and returns it.
fn render(e: *mut LensedEngine, exposure: f64) -> Vec<f32> {
    let name = c"composite";
    let layers = [name.as_ptr()];
    let view = LensedView {
        exposure,
        use_rig_exposure: 0,
        per_ghost: 0,
        gains: std::ptr::null(),
        gain_count: 0,
        cancel: None,
        cancel_user: std::ptr::null_mut(),
        layers: layers.as_ptr(),
        layer_count: 1,
    };
    unsafe { check(lensed_render(e, &view), "render") };
    get(e, "composite").expect("composite")
}

// One layer of the last render, or None when the engine holds none of that name.
fn get(e: *mut LensedEngine, name: &str) -> Option<Vec<f32>> {
    let c = CString::new(name).unwrap();
    let (mut w, mut h, mut ch) = (0u32, 0u32, 0u32);
    unsafe {
        let st = lensed_layer_get(e, c.as_ptr(), &mut w, &mut h, &mut ch, std::ptr::null_mut(), 0);
        if st == LENSED_NOT_FOUND {
            return None;
        }
        check(st, "layer size");
        let mut data = vec![0f32; (w * h * ch) as usize];
        check(lensed_layer_get(e, c.as_ptr(), &mut w, &mut h, &mut ch, data.as_mut_ptr(), data.len()), "layer data");
        Some(data)
    }
}

fn names(e: *mut LensedEngine) -> Vec<String> {
    let mut len = 0usize;
    unsafe {
        check(lensed_layer_names(e, std::ptr::null_mut(), 0, &mut len), "names length");
        let mut buf = vec![0u8; len + 1];
        check(lensed_layer_names(e, buf.as_mut_ptr() as *mut _, buf.len(), &mut len), "names");
        CStr::from_bytes_until_nul(&buf).unwrap().to_str().unwrap().lines().map(String::from).collect()
    }
}

// The largest absolute difference of two images of the same size.
fn max_diff(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len(), "image sizes differ");
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max)
}

fn peak(a: &[f32]) -> f64 {
    a.iter().map(|x| x.abs() as f64).fold(0.0, f64::max)
}

// Two draws of one scene differ: the cell lists of the ghost and primary paths and the bloom tiles are compacted with atomic counters (cullCells in kernels/ghost_quads.wgsl, sensor.wgsl), so the order of the additive blends, and the last bits of their sums, change from draw to draw on one engine as on two.
// A comparison with a draw therefore allows the largest difference of any pair among DRAWS independent draws, times MARGIN.
const DRAWS: usize = 12;
const MARGIN: f64 = 1.25;

// The largest difference of any pair of `draws`.
fn spread(draws: &[Vec<f32>]) -> f64 {
    let mut worst = 0.0f64;
    for i in 0..draws.len() {
        for j in i + 1..draws.len() {
            worst = worst.max(max_diff(&draws[i], &draws[j]));
        }
    }
    worst
}

// The difference of `candidate` from the nearest of `draws`: a draw that only reorders the blends of a reference draw lies within the spread of the references from one of them, and a draw that differs in its content lies away from all of them.
fn nearest(candidate: &[f32], draws: &[Vec<f32>]) -> f64 {
    draws.iter().map(|d| max_diff(candidate, d)).fold(f64::INFINITY, f64::min)
}

// DRAWS draws of `input`, two on each of DRAWS / 2 engines of their own, and the tolerance of a comparison with them (nearest): MARGIN times their spread, and at least 1e-6 of the image's peak.
// Half the references are second draws on their engine, which carry the engine's record of meshes that drew nothing (the mesh skip of lensed-gpu trace.rs), as every draw of a kept or pooled engine after its first does; the skip moves a draw in the last bits as the blend order does.
fn floor(input: &SceneInput, exposure: f64) -> (Vec<Vec<f32>>, f64) {
    let draws: Vec<Vec<f32>> = (0..DRAWS / 2)
        .flat_map(|_| {
            let e = engine(false);
            set(e, input);
            let first = render(e, exposure);
            unsafe { check(lensed_layers_release(e), "release") };
            let second = render(e, exposure);
            unsafe { lensed_engine_destroy(e) };
            [first, second]
        })
        .collect();
    let d = spread(&draws);
    let p = peak(&draws[0]);
    let tol = (MARGIN * d).max(1e-6 * p);
    eprintln!("{DRAWS} draws of one scene differ by at most {d:.3e} ({:.3e} of the peak {p:.3e}); tolerance {tol:.3e}", d / p);
    (draws, tol)
}

#[test]
fn memory_policy_keeps_the_output_alone() {
    let _gpu = one_at_a_time();
    let input = scene("plate", 3);
    let (refs, tol) = floor(&input, 0.0);
    let plain = engine(false);
    set(plain, &input);
    let want = render(plain, 0.0);
    assert!(names(plain).len() > 1, "the default policy keeps the layers of the composite");

    let lean = engine(false);
    unsafe { check(lensed_engine_set_memory_policy(lean, LENSED_MEMORY_KEEP_REQUESTED_LAYERS | LENSED_MEMORY_RELEASE_READBACK), "policy") };
    assert_eq!(unsafe { lensed_engine_set_memory_policy(lean, 4) }, LENSED_INVALID_ARGUMENT);
    set(lean, &input);
    let got = render(lean, 0.0);
    assert!(nearest(&got, &refs) <= tol && nearest(&want, &refs) <= tol, "composite differs by {:.3e}", nearest(&got, &refs));
    assert_eq!(names(lean), vec!["composite".to_string()]);
    assert!(get(lean, "primary").is_none(), "a summed layer is kept");

    // A second render after the readback buffers were released reads back as the first.
    let input2 = scene("many", 4);
    let (refs2, tol2) = floor(&input2, 0.0);
    set(lean, &input2);
    set(plain, &input2);
    let (got2, want2) = (render(lean, 0.0), render(plain, 0.0));
    let d2 = nearest(&got2, &refs2).max(nearest(&want2, &refs2));
    assert!(d2 <= tol2, "second render differs by {d2:.3e}");

    unsafe { check(lensed_layers_release(lean), "release") };
    assert!(get(lean, "composite").is_none(), "released layers are still found");
    unsafe {
        lensed_engine_destroy(plain);
        lensed_engine_destroy(lean);
    }
}

// A pointer to an engine that a test hands to one other thread, which alone uses it until the thread is joined.
struct Handle(*mut LensedEngine);
// SAFETY: an engine may be used from any thread, one at a time (include/lensed.h); each Handle is used by exactly one thread.
unsafe impl Send for Handle {}

#[test]
fn engines_on_one_device_render_at_once() {
    let _gpu = one_at_a_time();
    // Each engine waits only for its own submissions; two threads that render at the same time each get their own scene.
    let scenes = [scene("plate", 2), scene("many", 5)];
    let floors: Vec<(Vec<Vec<f32>>, f64)> = scenes.iter().map(|s| floor(s, 0.0)).collect();
    let solo: Vec<Vec<f32>> = scenes
        .iter()
        .map(|s| {
            let e = engine(false);
            set(e, s);
            let out = render(e, 0.0);
            unsafe { lensed_engine_destroy(e) };
            out
        })
        .collect();
    let threads: Vec<_> = scenes
        .iter()
        .cloned()
        .map(|s| {
            let h = Handle(engine(false));
            std::thread::spawn(move || {
                let h = h;
                set(h.0, &s);
                let mut outs = Vec::new();
                for _ in 0..4 {
                    // Released layers make every render draw again.
                    unsafe { check(lensed_layers_release(h.0), "release") };
                    outs.push(render(h.0, 0.0));
                }
                unsafe { lensed_engine_destroy(h.0) };
                outs
            })
        })
        .collect();
    for (i, t) in threads.into_iter().enumerate() {
        let outs = t.join().unwrap();
        let d = outs.iter().map(|o| nearest(o, &floors[i].0)).fold(nearest(&solo[i], &floors[i].0), f64::max);
        assert!(d <= floors[i].1, "scene {i} rendered at once with another differs by {d:.3e}");
        assert!(outs.iter().all(|o| peak(o) > 0.0), "scene {i} drew nothing");
    }
}

#[test]
fn pooled_engines_draw_as_engines_of_their_own() {
    let _gpu = one_at_a_time();
    // More pooled engines than the pool has GPU engines (LENSED_ENGINES, 2 when unset), each rendering its own scene in turn.
    let inputs = [scene("plate", 3), scene("many", 4), scene("emitter", 5), scene("plate", 6)];
    let floors: Vec<(Vec<Vec<f32>>, f64)> = inputs.iter().map(|s| floor(s, 0.0)).collect();
    let pooled: Vec<*mut LensedEngine> = inputs.iter().map(|_| engine(true)).collect();
    for round in 0..2 {
        for (k, input) in inputs.iter().enumerate() {
            set(pooled[k], input);
            // Released layers make the render draw again, on whichever GPU engine of the pool is free.
            unsafe { check(lensed_layers_release(pooled[k]), "release") };
            let got = render(pooled[k], 0.0);
            let d = nearest(&got, &floors[k].0);
            assert!(d <= floors[k].1, "pooled engine {k} differs by {d:.3e} in round {round}");
        }
    }
    // An unchanged render answers from the layers it holds, without a GPU engine.
    for (k, input) in inputs.iter().enumerate() {
        set(pooled[k], input);
        let before = get(pooled[k], "composite").unwrap();
        assert_eq!(render(pooled[k], 0.0), before, "pooled engine {k} drew an unchanged render again");
    }
    for e in pooled {
        unsafe { lensed_engine_destroy(e) };
    }
}

#[test]
fn release_gpu_keeps_the_inputs_and_the_tracker() {
    let _gpu = one_at_a_time();
    let input = scene("plate", 3);
    let (refs, tol) = floor(&input, 0.0);
    for pooled in [false, true] {
        let e = engine(pooled);
        set(e, &input);
        // A tracked extraction of frames 1 and 2 fills the tracker's history.
        let mut latest = -1i64;
        unsafe {
            for f in [1u32, 2] {
                check(lensed_scene_set_frame(e, f), "frame");
                check(lensed_scene_extract_emitters(e, -1.0, 1, std::ptr::null_mut(), 0, std::ptr::null_mut()), "tracked extraction");
            }
            check(lensed_scene_track_latest_before(e, -1.0, 3, &mut latest), "latest");
        }
        assert_eq!(latest, 2);
        set(e, &input);
        let before = render(e, 0.0);
        unsafe { check(lensed_engine_release_gpu(e), "release") };
        assert!(get(e, "composite").is_none(), "the layers outlived the release");
        let mut after_latest = -1i64;
        unsafe { check(lensed_scene_track_latest_before(e, -1.0, 3, &mut after_latest), "latest after") };
        assert_eq!(after_latest, 2, "the release dropped the tracker's history");
        let after = render(e, 0.0);
        let d = nearest(&after, &refs).max(nearest(&before, &refs));
        assert!(d <= tol, "a render after the release differs by {d:.3e} (pooled {pooled})");
        unsafe { lensed_engine_destroy(e) };
    }
}
