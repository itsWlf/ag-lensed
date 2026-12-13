// CPU and GPU of the depth of field stage (docs/schema/depthoffield.md): the GPU frame against the CPU reference (lensed_pack::stages::dof_reference), which traces every plate pixel through its own pupil grid.
// Full mode with every pixel over its threshold is the GPU's exact splat for every pixel, the reference's own model; draft adds the interpolated kernels and the band composite, whose approximations take a wider tolerance.
// The plate is two layers at 120 by 68 pixels: a card with bright dots 8 m away behind a half covering square 1.5 m away; the Double Gauss at f/2 is focused at 0.8 m, and three wavelengths are traced.
// With depthOfField.compensateVignetting on, each path divides its frame by its own flat field, and the frames are compared the same way.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const W: u32 = 120;
const H: u32 = 68;
const GRID: u32 = 64;

fn rig(mode: &str, compensate: bool) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(800.0);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": mode, "pupilSamples": GRID, "nodePx": std::env::var("DOF_PARITY_NODE").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(16), "bandPx": 0.5, "exactThreshold": 1e-6, "exactBlurPx": 0, "compensateVignetting": compensate });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

fn plate() -> DepthPlateImage {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; 2 * n * 4];
    let mut depth = vec![0.0f32; 2 * n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let dots_only = std::env::var("DOF_PARITY_DOTS").is_ok();
            if !dots_only && (30..62).contains(&x) && (20..48).contains(&y) {
                rgba[4 * i..4 * i + 4].copy_from_slice(&[0.3, 0.15, 0.08, 1.0]);
                depth[i] = 1500.0;
            }
            let j = n + i;
            let dot = x % 12 == 6 && y % 12 == 6;
            let v = if dot { 20.0 } else if dots_only { 0.0 } else { 0.2 };
            rgba[4 * j..4 * j + 4].copy_from_slice(&[v, 0.8 * v, 0.6 * v, 1.0]);
            depth[j] = 8000.0;
        }
    }
    DepthPlateImage { width: W, height: H, layers: 2, rgba, depth_mm: depth }
}

// The mean of 6 by 6 pixel blocks of one channel.
fn blocks(img: &[f32], c: usize) -> Vec<f64> {
    let (bw, bh) = (W as usize / 6, H as usize / 6);
    let mut out = vec![0.0f64; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let mut s = 0.0;
            for y in 0..6 {
                for x in 0..6 {
                    s += img[((by * 6 + y) * W as usize + bx * 6 + x) * 3 + c] as f64;
                }
            }
            out[by * bw + bx] = s / 36.0;
        }
    }
    out
}

// The light ratio per channel and the largest relative difference of a 6 by 6 block, of GPU frame a against reference b.
fn compare(a: &[f32], b: &[f32]) -> ([f64; 3], f64) {
    let mut ratio = [0.0; 3];
    let mut worst = 0.0f64;
    for (c, r) in ratio.iter_mut().enumerate() {
        let (sa, sb): (f64, f64) = (a.iter().skip(c).step_by(3).map(|&v| v as f64).sum(), b.iter().skip(c).step_by(3).map(|&v| v as f64).sum());
        *r = sa / sb;
        let (ba, bb) = (blocks(a, c), blocks(b, c));
        for (x, y) in ba.iter().zip(&bb) {
            worst = worst.max((x - y).abs() / y.abs().max(0.05));
        }
    }
    (ratio, worst)
}

#[test]
fn the_gpu_frame_follows_the_cpu_reference() {
    parity(false);
}

#[test]
fn the_compensated_gpu_frame_follows_the_compensated_cpu_reference() {
    parity(true);
}

fn parity(compensate: bool) {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let p = depth_plate(&plate()).expect("plate");
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let (rgba, inv_z) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
    let gp = DofPlate { id: 1, width: W, height: H, layers: 2, rgba: rgba.clone(), inv_z: inv_z.clone() };
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let full_rig = rig("full", compensate);
    let shot = dof_shot(&full_rig).expect("shot");
    let section = dof_frame(&full_rig, &shot, &g).expect("section");
    let reference = reference_frame(&full_rig, &section, &RefPlate { width: W as usize, height: H as usize, layers: 2, rgba: &rgba, inv_z: &inv_z }, GRID as usize, threads).expect("reference");
    // The draft without compensation takes a block bound of 0.4: the band composite leaves out the hiding of part of the pupil, and its largest block differences lie along the near square's edge.
    let draft_block = if compensate { 0.35 } else { 0.4 };
    for (mode, light_tol, block_tol) in [("full", 0.015, 0.1), ("draft", 0.02, draft_block)] {
        let rg = rig(mode, compensate);
        let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
        let gpu_frame = r.render(&gpu, &s, &gp, [W, H]).expect("render");
        if let Ok(dir) = std::env::var("DOF_PARITY_DUMP") {
            let put = |name: &str, v: &[f32]| std::fs::write(format!("{dir}/{name}.f32"), v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
            put("reference", &reference);
            put(mode, &gpu_frame);
        }
        let (ratio, worst) = compare(&gpu_frame, &reference);
        println!("{mode}, compensation {compensate}: light over the reference {:.4} {:.4} {:.4}, largest 6 by 6 block difference {worst:.4}", ratio[0], ratio[1], ratio[2]);
        if std::env::var("DOF_PARITY_DUMP").is_ok() {
            continue;
        }
        assert!(ratio.iter().all(|x| (x - 1.0).abs() < light_tol), "{mode}: light {ratio:?} within {light_tol}");
        assert!(worst < block_tol, "{mode}: block difference {worst} under {block_tol}");
    }
}
