// A focus rack through the depth of field stage holds as still as the CPU reference (lensed_pack::stages::dof_reference) on the same rack.
// The plate is one layer, 160 by 90 pixels: a textured wall 5 m away with five bright points, a thin wire 0.9 m away across it, and an opaque card 0.6 m away with a hard vertical edge over the left third.
// The Double Gauss at f/2 is racked over 14 focus distances evenly spaced in inverse depth from 0.6 m to 5 m, three wavelengths.
// Per frame the green channel is taken; a tile is 8 by 8 pixels.
// The frame mean's largest second difference over the rack, over the rack's mean, stays under the reference's own plus 0.003.
// An isolated tile jump is a tile whose change in one step exceeds 2 percent of the rack's mean and three times its change in both neighboring steps; the GPU rack has at most 2 more of them than the reference's.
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
const GRID: usize = 32;
const STEPS: usize = 14;
const TILE: usize = 8;
const MEAN_MARGIN: f64 = 0.003;
const JUMP_MARGIN: usize = 2;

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
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "extendEdges": true });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

fn plate() -> DepthPlateImage {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; n * 4];
    let mut depth = vec![0.0f32; n];
    let lights = [(100, 20), (130, 30), (115, 60), (145, 75), (95, 80)];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let (mut c, mut z) = (0.12 + 0.08 * (((x * 7 + y * 13) % 11) as f32 / 10.0) + if (x / 6 + y / 5) % 2 == 0 { 0.1 } else { 0.0 }, 5000.0);
            if lights.iter().any(|&(lx, ly)| x == lx && y == ly) {
                c = 40.0;
            }
            if y == 45 && x > 50 {
                c = 0.5;
                z = 900.0;
            }
            if x < 53 {
                c = 0.3;
                z = 600.0;
            }
            rgba[4 * i..4 * i + 4].copy_from_slice(&[c, c * 0.95, c * 0.9, 1.0]);
            depth[i] = z;
        }
    }
    DepthPlateImage { width: W, height: H, layers: 1, rgba, depth_mm: depth }
}

// The tile means of the green channel of a frame.
fn tiles(f: &[f32]) -> Vec<f64> {
    let (tw, th) = (W as usize / TILE, H as usize / TILE);
    let mut out = vec![0.0f64; tw * th];
    for y in 0..th * TILE {
        for x in 0..tw * TILE {
            out[(y / TILE) * tw + x / TILE] += f[3 * (y * W as usize + x) + 1] as f64 / (TILE * TILE) as f64;
        }
    }
    out
}

// The rack's largest second difference of the frame mean over the rack's mean, and its isolated tile jumps.
fn stability(rack: &[Vec<f32>]) -> (f64, usize) {
    let t: Vec<Vec<f64>> = rack.iter().map(|f| tiles(f)).collect();
    let means: Vec<f64> = t.iter().map(|v| v.iter().sum::<f64>() / v.len() as f64).collect();
    let mean = means.iter().sum::<f64>() / means.len() as f64;
    let jerk = (1..means.len() - 1).map(|i| (means[i - 1] - 2.0 * means[i] + means[i + 1]).abs() / mean).fold(0.0f64, f64::max);
    let d: Vec<Vec<f64>> = (0..t.len() - 1).map(|s| t[s].iter().zip(&t[s + 1]).map(|(a, b)| (b - a).abs()).collect()).collect();
    let mut jumps = 0;
    for s in 0..d.len() {
        for k in 0..d[s].len() {
            let before = if s > 0 { d[s - 1][k] } else { 0.0 };
            let after = if s + 1 < d.len() { d[s + 1][k] } else { 0.0 };
            if d[s][k] > 0.02 * mean && d[s][k] > 3.0 * before.max(after) {
                jumps += 1;
            }
        }
    }
    (jerk, jumps)
}

#[test]
fn a_focus_rack_holds_as_still_as_the_reference() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let p = depth_plate(&plate()).expect("plate");
    let (rgba, inv_z) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
    let gp = DofPlate { id: 1, width: W, height: H, layers: 1, rgba: rgba.clone(), inv_z: inv_z.clone() };
    let (mut gpu_rack, mut ref_rack) = (vec![], vec![]);
    for k in 0..STEPS {
        let q = 1.0 / 0.6 + (1.0 / 5.0 - 1.0 / 0.6) * k as f64 / (STEPS - 1) as f64;
        let rg = rig(1000.0 / q);
        let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
        gpu_rack.push(r.render(&gpu, &s, &gp, [W, H]).expect("render"));
        ref_rack.push(reference_frame(&rg, &s, &RefPlate { width: W as usize, height: H as usize, layers: 1, rgba: &rgba, inv_z: &inv_z }, GRID, threads).expect("reference"));
    }
    let (gj, gn) = stability(&gpu_rack);
    let (rj, rn) = stability(&ref_rack);
    println!("frame mean's largest second difference over the mean: GPU {gj:.5}, reference {rj:.5}; isolated tile jumps: GPU {gn}, reference {rn}");
    assert!(gj < rj + MEAN_MARGIN, "mean second difference {gj} over the reference's {rj} plus {MEAN_MARGIN}");
    assert!(gn <= rn + JUMP_MARGIN, "{gn} tile jumps over the reference's {rn} plus {JUMP_MARGIN}");
}
