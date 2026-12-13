// The depth of field stage on the GPU with depthOfField.useDepth off (docs/schema/depthoffield.md, Flat plate): the plate packed by pack_scene against the CPU reference (lensed_pack::stages::dof_reference) of the same packed plate.
// The plate is the one layer plate of dof_fill_gpu.rs, a square 1.5 m away in front of a card 8 m away, 120 by 68 pixels, the Double Gauss at f/2, three wavelengths, focused at 1.5 m.
// With useDepth off every pixel lies at depthOfField.flatDepthMm: 1500 mm (in focus) and 8000 mm (out of focus).
// The packed plate is drawn at its own size, which depthOfField.extendEdges makes larger than the frame.
// Runs on the first backend with an adapter.

use std::path::PathBuf;
use std::sync::Arc;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::{pack_scene, DepthPlateImage, SceneInput};

const W: u32 = 120;
const H: u32 = 68;
const GRID: u32 = 64;

fn rig(mode: &str, flat_mm: f64) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1500.0);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": mode, "pupilSamples": GRID, "nodePx": 16, "bandPx": 0.5, "exactThreshold": 1e-6, "exactBlurPx": 0, "useDepth": false, "flatDepthMm": flat_mm });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

// The one layer plate: the square where it covers, else the card.
fn layered_plate() -> DepthPlateImage {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; n * 4];
    let mut depth = vec![0.0f32; n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            if (30..62).contains(&x) && (20..48).contains(&y) {
                rgba[4 * i..4 * i + 4].copy_from_slice(&[0.3, 0.15, 0.08, 1.0]);
                depth[i] = 1500.0;
            } else {
                rgba[4 * i..4 * i + 4].copy_from_slice(&[0.2, 0.16, 0.12, 1.0]);
                depth[i] = 8000.0;
            }
        }
    }
    DepthPlateImage { width: W, height: H, layers: 1, rgba, depth_mm: depth }
}

fn sums(img: &[f32]) -> [f64; 3] {
    let mut s = [0.0f64; 3];
    for (c, v) in s.iter_mut().enumerate() {
        *v = img.iter().skip(c).step_by(3).map(|&x| x as f64).sum();
    }
    s
}

// The largest relative difference of a 6 by 6 pixel block of one channel, of frame a against frame b.
fn worst_block(a: &[f32], b: &[f32]) -> f64 {
    let (bw, bh) = (W as usize / 6, H as usize / 6);
    let mut worst = 0.0f64;
    for c in 0..3 {
        for by in 0..bh {
            for bx in 0..bw {
                let (mut sa, mut sb) = (0.0f64, 0.0f64);
                for y in 0..6 {
                    for x in 0..6 {
                        let i = ((by * 6 + y) * W as usize + bx * 6 + x) * 3 + c;
                        sa += a[i] as f64;
                        sb += b[i] as f64;
                    }
                }
                worst = worst.max((sa - sb).abs() / 36.0 / (sb / 36.0).abs().max(0.05));
            }
        }
    }
    worst
}

#[test]
fn the_flat_plate_follows_the_cpu_reference() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let plate = Arc::new(layered_plate());
    let pack = |rg: &lensed_core::Rig| {
        let input = SceneInput { rig: rg.clone(), emitters: vec![], plate: None, depth_plate: Some(plate.clone()), frame: 0, source: serde_json::Value::Null, options: Default::default(), images: Default::default() };
        pack_scene(&input).expect("pack")
    };
    let mut id = 1;
    for flat in [1500.0, 8000.0] {
        let full = pack(&rig("full", flat));
        let dp = full.depth_plate.as_ref().expect("the depth plate");
        assert_eq!(dp.layers, 1);
        let (rgba, inv_z) = (f32s(&dp.rgba.0), f32s(&dp.inv_z.0));
        assert!(inv_z.iter().all(|&q| q == (1000.0 / flat) as f32), "every pixel at the flat depth");
        let reference = reference_frame(&rig("full", flat), full.stages.depth_of_field.as_ref().unwrap(), &RefPlate { width: dp.width as usize, height: dp.height as usize, layers: 1, rgba: &rgba, inv_z: &inv_z }, GRID as usize, threads).expect("reference");
        let ref_sum = sums(&reference);
        for (mode, light_tol, block_tol) in [("full", 0.015, 0.1), ("draft", 0.02, 0.35)] {
            let packed = pack(&rig(mode, flat));
            let p = packed.depth_plate.as_ref().unwrap();
            let gp = DofPlate { id, width: p.width, height: p.height, layers: p.layers, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) };
            id += 1;
            let frame = r.render(&gpu, packed.stages.depth_of_field.as_ref().unwrap(), &gp, [W, H]).expect("render");
            let s = sums(&frame);
            let to_ref: Vec<f64> = (0..3).map(|c| s[c] / ref_sum[c]).collect();
            let worst = worst_block(&frame, &reference);
            println!("flat depth {flat} mm, {mode}: over the reference {:.4} {:.4} {:.4}, block {worst:.4}", to_ref[0], to_ref[1], to_ref[2]);
            assert!(to_ref.iter().all(|x| (x - 1.0).abs() < light_tol), "{mode} at {flat} mm: light {to_ref:?} within {light_tol} of the reference");
            assert!(worst < block_tol, "{mode} at {flat} mm: block difference {worst} under {block_tol}");
        }
    }
}
