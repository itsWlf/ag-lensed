// Backend agreement: the engine draws the same layers on every backend the machine has.
// It renders the gate scenes (lensed_pack::gate, packed by lensed_pack::pack_scene) on each of Vulkan, DirectX 12, and Metal that has an adapter, and compares every layer's sum and peak between backends, with no browser reference.
// This catches a fault of one backend's shader compiler or device setup on a machine with two backends, such as the Vulkan stop UV fault in kernels/ghost_quads.wgsl (engine/lensed-gpu/README.md).
// The noise layer is excepted, since its random numbers are hashed on the GPU and may differ in the last bits between backends.
// irisLod in kernels/ghost_quads.wgsl takes the fine derivatives: dpdx and dpdy are fine on Vulkan and coarse on DirectX 12 unless the kernel says which, which moves the iris mask level of a ghost fragment and the peaks of ghosts with it (5.3e-4 measured).
// kernels/trace.wgsl and ghost_grid.wgsl write every product that is added to another value on the way to a traced position as an fma call, and dot products, lengths, and normalization with it (the header of trace.wgsl).
// A compiler fuses a multiply into the add after it or leaves the two apart, per expression, and the two backends chose differently for the builtins and for plain sums such as dot(p, d) - r d.z and eta d + f n, which left the traced vertices a few float32 steps apart on about half of every path's vertices.
// A dim ghost drawn on the coarse culled grid has its peak in a few large cells, whose area moves with those vertices: the peaks of ghosts 1-4 and 3-8 (peaks of 4e-8 and below) then differed by up to 1.2e-3 between the backends while their sums agreed within 8e-7.
// With the fma calls the traced positions, stop UV, relRadius, and alive, and the density and Jacobian buffers made from them, agree bit for bit on both backends (backends_trace_the_same_vertices), on the gate scenes and on an asphere and a cylinder lens.
// Throughput differs by up to 45 float32 steps (about 5e-6 relative) after a reflection at a quarter wave coating, from cos in its phase term, which WGSL leaves to the implementation.
// Measured 2026-11-19 on an NVIDIA adapter: every ghost layer of the bare and emitter scenes agrees within 1.1e-5 on its peak and 2.4e-6 on its sum, the primary and beauty layers within 1.5e-5 and 1.1e-5, the sensor dust layer within 5.7e-5 on its peak, and the response layer within 1.1e-5 on its sum, so no layer needs an allowance.

use lensed_gpu::gpu::{available_backends, parse_backends};
use lensed_gpu::{Engine, EngineOptions, LayerRequest, PackedScene};
use lensed_pack::gate::{self, STAGE_FLAGS};
use std::collections::BTreeMap;
use std::path::PathBuf;

// Largest relative difference of a sum or peak between two backends.
const TOLERANCE: f64 = 1e-4;

// Layers left out of the comparison.
const EXCEPTED: &[&str] = &["noise"];

// (scene, layer, quantity, tolerance) of the comparisons with an allowance above TOLERANCE, as in tests/equivalence.rs; none since the trace writes its dot products out (the header), where the emitter scene's response peak and the bare scene's sensor ghost s-1 peak had 5e-4.
const ALLOWANCES: &[(&str, &str, &str, f64)] = &[];

fn tolerance(scene: &str, layer: &str, quantity: &str) -> f64 {
    ALLOWANCES.iter().find(|a| a.0 == scene && a.1 == layer && a.2 == quantity).map_or(TOLERANCE, |a| a.3)
}

// The emitter alone (in focus disc cells on the primary layer, defocused ghosts) and the emitter with every artifact section on.
const SCENES: &[&str] = &["bare", "emitter"];

// The gate scene packed in Rust: the Double Gauss rig of lenses/, with every artifact section on except in "bare".
fn gate_scene(name: &str) -> PackedScene {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let (scene, stages): (&str, &[&str]) = if name == "bare" { ("emitter", &[]) } else { (name, &STAGE_FLAGS) };
    lensed_pack::pack_scene(&gate::scene(scene, &raw, stages, 512, 3).expect("gate scene")).expect("pack")
}

fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        return 0.0;
    }
    (a - b).abs() / a.abs().max(b.abs()).max(1e-30)
}

// Sum and peak of every drawn layer of a scene on one backend.
fn layers(backend: wgpu::Backends, scene: &PackedScene) -> BTreeMap<String, (f64, f64)> {
    let mut e = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    let frame = scene.frame;
    e.set_scene(scene.clone()).expect("set_scene");
    let mut request = LayerRequest::all();
    request.frame = Some(frame);
    let set = e.read_layers(&request).expect("read_layers");
    let mut out = BTreeMap::new();
    for l in &set.layers {
        if l.data.is_none() {
            continue;
        }
        let key = match &l.id {
            Some(id) => format!("ghost:{id}"),
            None => l.key.clone(),
        };
        let (mut sum, mut peak) = (0.0f64, 0.0f64);
        for v in l.floats() {
            sum += v as f64;
            peak = peak.max(v as f64);
        }
        out.insert(key, (sum, peak));
    }
    out
}

#[test]
fn backend_names_parse() {
    assert_eq!(parse_backends("vulkan").unwrap(), wgpu::Backends::VULKAN);
    assert_eq!(parse_backends(" VK , d3d12 ").unwrap(), wgpu::Backends::VULKAN | wgpu::Backends::DX12);
    assert_eq!(parse_backends("dx12,metal,gl").unwrap(), wgpu::Backends::DX12 | wgpu::Backends::METAL | wgpu::Backends::GL);
    assert!(parse_backends("directx").is_err());
    assert!(parse_backends(",").is_err());
}

#[test]
fn backends_draw_the_same_layers() {
    let backends = available_backends().expect("backends");
    if backends.len() < 2 {
        eprintln!("skip: one backend here ({backends:?})");
        return;
    }
    let mut failures = Vec::new();
    let mut compared = 0;
    for name in SCENES {
        let scene = gate_scene(name);
        let reference = layers(backends[0], &scene);
        for &b in &backends[1..] {
            let other = layers(b, &scene);
            println!("{name}: {:?} against {b:?}", backends[0]);
            for (key, &(sum, peak)) in &reference {
                let Some(&(s, p)) = other.get(key) else {
                    failures.push(format!("{name} {key}: missing on {b:?}"));
                    continue;
                };
                let (rs, rp) = (relative(sum, s), relative(peak, p));
                let excepted = EXCEPTED.contains(&key.as_str());
                println!(
                    "  {key:<12} sum {sum:>16.6e} {s:>16.6e} rel {rs:.2e}   peak {peak:>13.6e} {p:>13.6e} rel {rp:.2e}{}",
                    if excepted { "  (excepted)" } else { "" }
                );
                if excepted {
                    continue;
                }
                compared += 1;
                let (ts, tp) = (tolerance(name, key, "sum"), tolerance(name, key, "peak"));
                for (q, r, t) in [("sum", rs, ts), ("peak", rp, tp)] {
                    if r > TOLERANCE && r <= t {
                        println!("  allowance: {name} {key} {q} rel {r:.2e} within {t:.0e}");
                    }
                }
                if rs > ts || rp > tp {
                    failures.push(format!("{name} {key} on {b:?}: sum rel {rs:.2e}, peak rel {rp:.2e}"));
                }
            }
            for key in other.keys().filter(|k| !reference.contains_key(*k)) {
                failures.push(format!("{name} {key}: drawn on {b:?} only"));
            }
        }
    }
    println!("{compared} layers compared");
    assert!(failures.is_empty(), "layers differ between backends by more than their tolerance:\n{}", failures.join("\n"));
}

// The grid, density, and Jacobian buffers the trace leaves after one export frame of a scene on one backend.
fn grid(backend: wgpu::Backends, scene: &PackedScene) -> Vec<Vec<u8>> {
    let mut e = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    e.set_scene(scene.clone()).expect("set_scene");
    let mut request = LayerRequest::all();
    request.frame = Some(scene.frame);
    e.read_layers(&request).expect("read_layers");
    e.read_grid()
}

// The traced grid vertices agree bit for bit between backends in position, stop UV, relRadius, and alive, and so do the density and Jacobian buffers made from them.
// The throughput word is left out: it holds the reflectances, whose cos WGSL leaves to the implementation.
// In the edge scene relRadius is left out too: the iris front face takes its edge radius from atan2 and cos (faceEdgeRadius in kernels/trace.wgsl), which differ in the last bits between backends on 106 vertices.
#[test]
fn backends_trace_the_same_vertices() {
    let backends = available_backends().expect("backends");
    if backends.len() < 2 {
        eprintln!("skip: one backend here ({backends:?})");
        return;
    }
    // Words of a GridVertex of kernels/ghost_grid.wgsl: pos.x, pos.y, stopUV, throughput, relRadius, alive.
    const WORDS: usize = 6;
    const THROUGHPUT: usize = 3;
    const REL_RADIUS: usize = 4;
    let word = |b: &[u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
    // The edge scene adds the walls, the iris front face, and the edge scatter to the encounters traced.
    for name in SCENES.iter().chain(&["edge"]) {
        let scene = gate_scene(name);
        let reference = grid(backends[0], &scene);
        for &b in &backends[1..] {
            let other = grid(b, &scene);
            let vertices = reference[0].len() / (WORDS * 4);
            let (mut differing, mut throughput, mut steps) = ([0usize; WORDS], 0usize, 0u32);
            for v in 0..vertices {
                for (f, d) in differing.iter_mut().enumerate() {
                    let (x, y) = (word(&reference[0], v * WORDS + f), word(&other[0], v * WORDS + f));
                    if x == y {
                        continue;
                    }
                    if f == THROUGHPUT {
                        throughput += 1;
                        steps = steps.max(x.abs_diff(y));
                    } else {
                        *d += 1;
                    }
                }
            }
            println!("{name}: {:?} against {b:?}: {vertices} grid vertices, words that differ (pos.x, pos.y, stopUV, throughput, relRadius, alive) {differing:?}, throughput differs in {throughput} by up to {steps} float32 steps", backends[0]);
            if *name == "edge" {
                differing[REL_RADIUS] = 0;
            }
            assert_eq!(differing.iter().sum::<usize>(), 0, "{name}: traced vertices differ between {:?} and {b:?}", backends[0]);
            assert!(*name == "edge" || reference[1] == other[1], "{name}: the density buffers differ between {:?} and {b:?}", backends[0]);
            assert!(*name == "edge" || reference[2] == other[2], "{name}: the Jacobian buffers differ between {:?} and {b:?}", backends[0]);
        }
    }
}
