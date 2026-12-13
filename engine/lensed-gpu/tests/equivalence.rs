// Equivalence gate: renders the gate scenes with the native engine and compares every layer's sum and peak with the browser's export of the same scene.
// The scenes are packed in Rust (lensed_pack::gate and lensed_pack::pack_scene, as lensed render does).
// The browser numbers are the tracked files of tests/equiv/ (<scene>.js.json, referenceStats of tools/gatescenes.mjs in the browser, written by tools/refs.mjs): the same engine compiled to WebAssembly on the browser's WebGPU.
// Every test runs on each of Vulkan, DirectX 12, and Metal that has an adapter on the machine, or on those LENSED_BACKEND names.
// The noise layer is excepted, since its random numbers are hashed on the GPU and may differ in the last bits between backends.
// The browser compiles the shared kernels without fusing a plain multiply-add or reordering a sum, and the native backends do both, so the trace, the grid points, and the ghost quads are written so that every backend computes the same (the headers of kernels/trace.wgsl and kernels/ghost_quads.wgsl): the traced vertices of the plate scene are bit equal between Vulkan and the browser, and only the throughput differs, by a few hundred float32 steps at most.
// Measured 2026-11-20 against a browser draw of the same tree: every layer within 4.4e-5 (Vulkan, a dust peak) and 3.8e-5 (DirectX 12, the response sum), and every ghost sum and peak within 1.1e-5.
// The sensor response layer of the emitter scene peaks on one edge pixel after the demosaic, so its peak has an allowance of its own, listed in ALLOWANCES and printed when used.
// The response layer of the relensed scene peaks on an edge pixel too, so its peak has the same allowance.
// The sensor ghost s-1 of the bare scene peaks on a disc edge pixel with the non-negative spectral weights, so its peak has the same allowance as the response layer's.
// The grain layer of the emitter scene is a nonlinear function of the image, which magnifies those per pixel differences in its sum (1.0e-4 measured with the curved scratches and wipes of the default contamination), so its sum has an allowance too.
// The response layer is a difference of the sensor response from the image and is near zero on average, so its sum is a small remainder of the noise; with the long tail of the default smudge on every pixel of the plate scenes the noise's last bit differences between backends move that sum by up to 1.7e-2 of itself (about 5e-4 absolute against a peak of 0.72), so the plate and relensed scenes' response sums have an allowance.

use lensed_gpu::{pack, Engine, EngineOptions, LayerRequest, PackedScene};
use lensed_pack::gate::{self, STAGE_FLAGS};
use std::collections::BTreeMap;
use std::path::PathBuf;

// Largest relative difference of a sum or peak.
const TOLERANCE: f64 = 1e-4;

// Layers left out of the comparison.
const EXCEPTED: &[&str] = &["noise"];

const SCENES: &[&str] = &["bare", "emitter", "plate", "relensed", "textured"];

// (scene, layer, quantity, tolerance) of the comparisons with an allowance above TOLERANCE.
const ALLOWANCES: &[(&str, &str, &str, f64)] = &[
    ("emitter", "response", "peak", 5e-4),
    // The emitter scene's response sum is a difference of sums of order 1e3; with the extended source grids of lod_grid_size (meshes.rs) it differs from the browser by 1.22e-4 to 1.30e-4 over three runs on Vulkan.
    ("emitter", "response", "sum", 3e-4),
    ("emitter", "grain", "sum", 2e-4),
    ("plate", "response", "sum", 3e-2),
    ("relensed", "response", "sum", 3e-2),
    // The relensed scene's response peak is on an edge pixel; measured 2026-12-09: DirectX 12 0.9030936 and Vulkan 0.9030890 against the browser's 0.9030027 (relative 1.01e-4 and 9.56e-5).
    ("relensed", "response", "peak", 5e-4),
    ("bare", "ghost:s-1", "peak", 5e-4),
];

fn tolerance(scene: &str, layer: &str, quantity: &str) -> f64 {
    ALLOWANCES.iter().find(|a| a.0 == scene && a.1 == layer && a.2 == quantity).map_or(TOLERANCE, |a| a.3)
}

// The folder of the browser reference numbers.
fn refs_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/equiv")
}

fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        return 0.0;
    }
    (a - b).abs() / a.abs().max(b.abs()).max(1e-30)
}

// Sum and peak of a layer's values, as floatStats in tools/gatescenes.mjs.
fn stats(values: &[f32]) -> (f64, f64) {
    let mut sum = 0.0f64;
    let mut peak = 0.0f64;
    for &v in values {
        sum += v as f64;
        peak = peak.max(v as f64);
    }
    (sum, peak)
}

// The gate scene packed in Rust: the Double Gauss rig of lenses/, with every artifact section on except in "bare", and the texture images of "textured" read from the repository.
fn rust_scene(name: &str) -> PackedScene {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let (scene, stages): (&str, &[&str]) = if name == "bare" { ("emitter", &[]) } else { (name, &STAGE_FLAGS) };
    lensed_pack::pack_scene(&gate::scene_with_images(scene, &raw, stages, 512, 3, &root).expect("gate scene")).expect("pack")
}

#[test]
fn layers_match_the_browser_export() {
    compare(false, &|scene, layer, quantity| tolerance(scene, layer, quantity));
}

// The rgba16float path of devices without float32-blendable (ghost layer pre-scaled), against the browser on a device without the feature (<scene>.f16.js.json).
// Float16 blending rounds each addition, so the result depends on the order fragments arrive in, which the cell lists' atomic counters leave open; repeats of one engine differ by about 1 percent, so this check is a loose one.
// The sensor response difference layers (response, noise, grain) are differences of such sums and are left out of it.
#[test]
fn float16_layers_track_the_browser_export() {
    compare(true, &|scene, layer, quantity| F16_ALLOWANCES.iter().find(|a| a.0 == scene && a.1 == layer && a.2 == quantity).map_or(F16_TOLERANCE, |a| a.3));
}

// Largest relative difference of a sum or peak on the float16 path.
const F16_TOLERANCE: f64 = 5e-2;

// (scene, layer, quantity, tolerance) of the float16 comparisons with an allowance above F16_TOLERANCE.
// The emitter scene's bloom peak sits on the bloom of one point source, where float16 rounding of the summed layer moves it by 2.9 to 5.6 percent between runs of the same build on DX12.
// Ghosts 1-9 and 4-8 of the plate and relensed scenes peak on a few cells of the extended source grid, where float16 rounding moves the peak by 5.5 to 6.5 percent (1-9) and 5.5 to 8.5 percent (4-8) between runs on Vulkan, with the sums within 0.7 percent.
const F16_ALLOWANCES: &[(&str, &str, &str, f64)] =
    &[("emitter", "bloom", "peak", 8e-2), ("plate", "ghost:1-9", "peak", 8e-2), ("relensed", "ghost:1-9", "peak", 8e-2), ("plate", "ghost:4-8", "peak", 1.2e-1), ("relensed", "ghost:4-8", "peak", 1.2e-1)];

// Layers left out of the float16 comparison.
const F16_EXCEPTED: &[&str] = &["response", "noise", "grain"];

// Runs the comparison on each of Vulkan, DirectX 12, and Metal that has an adapter here (or those LENSED_BACKEND names), so a fault of one backend fails the gate.
fn compare(force_f16: bool, tol: &dyn Fn(&str, &str, &str) -> f64) {
    let backends = lensed_gpu::gpu::available_backends().expect("backends");
    assert!(!backends.is_empty(), "no Vulkan, DirectX 12, or Metal adapter");
    let mut failures = Vec::new();
    for b in backends {
        failures.extend(compare_on(b, force_f16, tol).into_iter().map(|f| format!("{b:?} {f}")));
    }
    assert!(failures.is_empty(), "layers outside {TOLERANCE:e} relative:\n{}", failures.join("\n"));
}

// The comparison on one backend, returning the failures.
fn compare_on(backend: wgpu::Backends, force_f16: bool, tol: &dyn Fn(&str, &str, &str) -> f64) -> Vec<String> {
    let refs = refs_dir();
    let mut engine: Option<Engine> = None;
    let mut failures = Vec::new();
    let mut compared = 0;
    for name in SCENES {
        let js_path = refs.join(if force_f16 { format!("{name}.f16.js.json") } else { format!("{name}.js.json") });
        let scene = rust_scene(name);
        assert_eq!(pack::grid_params(&scene), scene.uniforms.grid_params.0, "{name}: derived GridParams differ from the packed upload");
        assert_eq!(pack::iris_params(&scene), scene.uniforms.iris_params.0, "{name}: derived IrisParams differ from the packed upload");
        let js: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&js_path).unwrap_or_else(|e| panic!("{}: {e}", js_path.display()))).unwrap();
        let e = engine.get_or_insert_with(|| {
            let mut o = EngineOptions::default();
            o.device.force_f16 = force_f16;
            Engine::on_backends(o, Some(backend)).expect("engine")
        });
        let frame = scene.frame;
        e.set_scene(scene).expect("set_scene");
        let mut request = LayerRequest::all();
        request.frame = Some(frame);
        let set = e.read_layers(&request).expect("read_layers");
        let mut native = BTreeMap::new();
        for l in &set.layers {
            let key = match &l.id {
                Some(id) => format!("ghost:{id}"),
                None => l.key.clone(),
            };
            if l.data.is_some() {
                native.insert(key, (stats(&l.floats()), l.width, l.height));
            }
        }
        let js_layers = js["layers"].as_object().expect("js layers");
        let st = e.stats();
        println!(
            "{name}: {} native layers, {} browser layers ({}, {})",
            native.len(),
            js_layers.values().filter(|v| !v.is_null()).count(),
            st.backend,
            st.layer_format
        );
        for (key, v) in js_layers {
            if v.is_null() {
                assert!(!native.contains_key(key), "{name} {key}: drawn natively, empty in the browser");
                continue;
            }
            let Some(((sum, peak), w, h)) = native.get(key) else {
                failures.push(format!("{name} {key}: missing"));
                continue;
            };
            let (js_sum, js_peak) = (v["sum"].as_f64().unwrap(), v["peak"].as_f64().unwrap());
            assert_eq!((*w as u64, *h as u64), (v["width"].as_u64().unwrap(), v["height"].as_u64().unwrap()), "{name} {key}: size");
            let (rs, rp) = (relative(*sum, js_sum), relative(*peak, js_peak));
            let excepted = EXCEPTED.contains(&key.as_str()) || (force_f16 && F16_EXCEPTED.contains(&key.as_str()));
            println!(
                "  {key:<12} sum {sum:>16.6e} js {js_sum:>16.6e} rel {rs:.2e}   peak {peak:>13.6e} js {js_peak:>13.6e} rel {rp:.2e}{}",
                if excepted { "  (excepted)" } else { "" }
            );
            if excepted {
                continue;
            }
            compared += 1;
            let (ts, tp) = (tol(name, key, "sum"), tol(name, key, "peak"));
            for (q, r, t) in [("sum", rs, ts), ("peak", rp, tp)] {
                if !force_f16 && r > TOLERANCE && r <= t {
                    println!("  allowance: {name} {key} {q} rel {r:.2e} within {t:.0e}");
                }
            }
            if !(rs <= ts && rp <= tp) {
                failures.push(format!("{name} {key}: sum rel {rs:.2e}, peak rel {rp:.2e}"));
            }
        }
        for key in native.keys() {
            if !js_layers.contains_key(key) || js_layers[key].is_null() {
                failures.push(format!("{name} {key}: drawn natively, absent in the browser"));
            }
        }
    }
    println!("{backend:?}: {compared} layers compared");
    failures
}
