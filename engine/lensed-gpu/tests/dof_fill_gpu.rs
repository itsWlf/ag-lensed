// The depth of field stage on the GPU with depthOfField.fill (docs/schema/depthoffield.md, Fill): a one layer plate through its fill layer (lensed_pack::stages::depth_fill) against the CPU reference (lensed_pack::stages::dof_reference) of the same filled plate, and its light against the plate without the fill.
// The plate is the scene of dof_parity.rs without its bright dots, flattened to one layer: a square 1.5 m away in front of a card 8 m away, 120 by 68 pixels, the Double Gauss at f/2, three wavelengths.
// The frame is drawn with the square in focus and with the card in focus.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_fill::depth_fill;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_fill_slope, dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const W: u32 = 120;
const H: u32 = 68;
const GRID: u32 = 64;

fn rig(mode: &str, focus_mm: f64) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": mode, "pupilSamples": GRID, "nodePx": 16, "bandPx": 0.5, "exactThreshold": 1e-6, "exactBlurPx": 0, "fill": true });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

// The one layer plate: the square where it covers, else the card.
fn flat_plate() -> DepthPlateImage {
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
fn the_filled_plate_follows_the_cpu_reference_and_keeps_its_light() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let flat = flat_plate();
    for focus in [1500.0, 8000.0] {
        let full_rig = rig("full", focus);
        let filled = depth_fill(&flat, dof_fill_slope(&full_rig, &g).expect("slope"));
        assert_eq!(filled.layers, 2, "the fill adds one layer");
        let pf = depth_plate(&filled).expect("plate");
        let po = depth_plate(&flat).expect("plate");
        let (rgba_f, inv_f) = (f32s(&pf.rgba.0), f32s(&pf.inv_z.0));
        let (rgba_o, inv_o) = (f32s(&po.rgba.0), f32s(&po.inv_z.0));
        let gp_f = DofPlate { id: 1, width: W, height: H, layers: 2, rgba: rgba_f.clone(), inv_z: inv_f.clone() };
        let gp_o = DofPlate { id: 2, width: W, height: H, layers: 1, rgba: rgba_o, inv_z: inv_o };
        let section = dof_frame(&full_rig, &dof_shot(&full_rig).unwrap(), &g).expect("section");
        let reference = reference_frame(&full_rig, &section, &RefPlate { width: W as usize, height: H as usize, layers: 2, rgba: &rgba_f, inv_z: &inv_f }, GRID as usize, threads).expect("reference");
        let ref_sum = sums(&reference);
        for (mode, light_tol, block_tol) in [("full", 0.015, 0.1), ("draft", 0.02, 0.35)] {
            let rg = rig(mode, focus);
            let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
            let on = r.render(&gpu, &s, &gp_f, [W, H]).expect("render");
            let off = r.render(&gpu, &s, &gp_o, [W, H]).expect("render");
            let (son, soff) = (sums(&on), sums(&off));
            let to_ref: Vec<f64> = (0..3).map(|c| son[c] / ref_sum[c]).collect();
            let gain: Vec<f64> = (0..3).map(|c| son[c] / soff[c]).collect();
            let worst = worst_block(&on, &reference);
            let change = worst_block(&on, &off);
            println!("focus {focus} mm, {mode}: fill on over the reference {:.4} {:.4} {:.4}, block {worst:.4}; fill on over fill off {:.4} {:.4} {:.4}, block {change:.4}", to_ref[0], to_ref[1], to_ref[2], gain[0], gain[1], gain[2]);
            assert!(to_ref.iter().all(|x| (x - 1.0).abs() < light_tol), "{mode} at {focus} mm: light {to_ref:?} within {light_tol} of the reference");
            assert!(worst < block_tol, "{mode} at {focus} mm: block difference {worst} under {block_tol}");
            assert!(gain.iter().all(|x| *x < 1.01), "{mode} at {focus} mm: fill on gains {gain:?} over fill off");
        }
    }
}
