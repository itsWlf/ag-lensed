// Plates of two and three layers through the depth of field stage against the CPU reference (lensed_pack::stages::dof_reference), which walks every ray through the plates.
// Two layers: a bright opaque card 2.95 m away on layer 0 over a gray wall 3 m away on layer 1, so card and wall share a depth band at every pixel the card covers.
// Three layers: the same with a dark opaque post 1.2 m away on layer 0 in front of the card, on layers 1 and 2.
// The Double Gauss at f/2 is focused at 3 m (the card and the wall in focus, the post blurred) and at 1.2 m (the post in focus).
// Where the card covers the wall the frame shows the card alone: the frame's light is within 2 percent of the reference's and the mean over the card's middle within 2 percent.
// The largest difference of an 8 by 8 block from the reference, relative to the larger of the reference's block and a tenth of its mean, is under the bound measured with a margin (see the table in docs/schema/depthoffield.md, Measured).
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const W: u32 = 160;
const H: u32 = 90;
const GRID: usize = 48;
const CELL: usize = 8;

fn rig(focus_mm: f64) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "custom", "mode": "draft", "bandPx": 2, "nodePx": 16, "pupilSamples": GRID, "maxConvRadiusPx": 32, "exactThreshold": 4, "exactBlurPx": 1, "extendEdges": false });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

fn in_card(x: usize, y: usize) -> bool {
    (40..120).contains(&x) && (25..65).contains(&y)
}

fn in_post(x: usize, _y: usize) -> bool {
    (74..86).contains(&x)
}

// The plate: with `post` three layers (post, card, wall), else two (card, wall).
fn plate(post: bool) -> DepthPlateImage {
    let n = (W * H) as usize;
    let layers = if post { 3 } else { 2 };
    let mut rgba = vec![0.0f32; layers * n * 4];
    let mut depth = vec![0.0f32; layers * n];
    let (card_l, wall_l) = if post { (1, 2) } else { (0, 1) };
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            if post && in_post(x, y) {
                rgba[4 * i..4 * i + 4].copy_from_slice(&[0.02, 0.02, 0.02, 1.0]);
                depth[i] = 1200.0;
            }
            if in_card(x, y) {
                let c = card_l * n + i;
                rgba[4 * c..4 * c + 4].copy_from_slice(&[0.8, 0.7, 0.6, 1.0]);
                depth[c] = 2950.0;
            }
            let w = wall_l * n + i;
            let v = if (x / 8 + y / 8) % 2 == 0 { 0.25 } else { 0.1 };
            rgba[4 * w..4 * w + 4].copy_from_slice(&[v, v, v, 1.0]);
            depth[w] = 3000.0;
        }
    }
    DepthPlateImage { width: W, height: H, layers: layers as u32, rgba, depth_mm: depth }
}

fn cells(img: &[f32]) -> Vec<f64> {
    let (bw, bh) = (W as usize / CELL, H as usize / CELL);
    let mut out = vec![0.0f64; bw * bh];
    for y in 0..bh * CELL {
        for x in 0..bw * CELL {
            out[(y / CELL) * bw + x / CELL] += img[3 * (y * W as usize + x) + 1] as f64 / (CELL * CELL) as f64;
        }
    }
    out
}

// The green mean over the card's middle, away from its edges and from the post.
fn card_middle(img: &[f32]) -> f64 {
    let mut s = (0.0f64, 0usize);
    for y in 33..57 {
        for x in (50..70).chain(90..110) {
            s.0 += img[3 * (y * W as usize + x) + 1] as f64;
            s.1 += 1;
        }
    }
    s.0 / s.1 as f64
}

#[test]
fn layers_that_share_a_band_hide_what_lies_behind_them() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let mut id = 1u64;
    for post in [false, true] {
        let p = depth_plate(&plate(post)).expect("plate");
        let (rgba, inv_z) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
        let layers = p.layers;
        for focus in [3000.0, 1200.0] {
            if !post && focus == 1200.0 {
                continue;
            }
            let rg = rig(focus);
            let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
            let reference = reference_frame(&rg, &s, &RefPlate { width: W as usize, height: H as usize, layers: layers as usize, rgba: &rgba, inv_z: &inv_z }, GRID, threads).expect("reference");
            let gp = DofPlate { id, width: W, height: H, layers, rgba: rgba.clone(), inv_z: inv_z.clone() };
            id += 1;
            let frame = r.render(&gpu, &s, &gp, [W, H]).expect("render");
            let (a, b) = (cells(&frame), cells(&reference));
            let mean = b.iter().sum::<f64>() / b.len() as f64;
            let light = a.iter().sum::<f64>() / b.iter().sum::<f64>();
            let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs() / y.max(0.1 * mean)).fold(0.0f64, f64::max);
            let middle = card_middle(&frame) / card_middle(&reference);
            println!("{} layers, focus {focus} mm: light over the reference {light:.4}, card middle over the reference {middle:.4}, largest {CELL} by {CELL} block difference {worst:.4}", layers);
            assert!((light - 1.0).abs() < 0.02, "{layers} layers at {focus} mm: light {light}");
            assert!((middle - 1.0).abs() < 0.02, "{layers} layers at {focus} mm: card middle {middle}");
            assert!(worst < BLOCK_BOUND, "{layers} layers at {focus} mm: block difference {worst} under {BLOCK_BOUND}");
        }
    }
}

// The bound on the largest block difference: 0.155, the largest measured over the three cases (docs/schema/depthoffield.md, Measured), plus a margin of 0.045.
const BLOCK_BOUND: f64 = 0.2;
