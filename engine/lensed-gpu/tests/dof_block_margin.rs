// The block convolution of the depth of field stage against the CPU reference (lensed_pack::stages::dof_reference) for a lens whose kernels reach far past the thin lens blur.
// The lens is a plano convex singlet at f/2.2 with its flat side to the scene, whose spherical aberration and coma spread an in focus point over tens of output pixels while the thin lens blur is under one.
// The plate is one layer of points every 3 pixels in vertical bars on the left half and horizontal bars on the right half, at the focus distance, drawn in draft mode at the settings of quality low.
// A block whose kernel margin is smaller than its kernels' reach wraps their light around its transform, which shows as seams and patches on the block grid.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const W: u32 = 640;
const H: u32 = 360;
const GRID: u32 = 48;
const FOCUS_MM: f64 = 3000.0;
// Side of the blocks the frames are compared over, in output pixels.
const CELL: usize = 8;

fn rig() -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["lens"]["surfaces"] = serde_json::json!([
        { "type": "stop", "radius": 0, "thickness": 2.0, "glass": "air", "semiDiameter": 12.0, "coating": { "type": "none" } },
        { "type": "sphere", "radius": 1e5, "thickness": 8.0, "glass": "N-BK7", "semiDiameter": 12.6, "coating": { "type": "none" } },
        { "type": "sphere", "radius": -26.0, "thickness": 0.0, "glass": "air", "semiDiameter": 12.6, "coating": { "type": "none" } }
    ]);
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(FOCUS_MM);
    // The sensor sits on the paraxial image (sensor.focusPlane "paraxial"), where the spherical aberration spreads an in focus point over tens of output pixels.
    raw["sensor"]["focusPlane"] = serde_json::json!("paraxial");
    raw["iris"]["fNumber"] = serde_json::json!(2.2);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": "draft", "bandPx": 2, "nodePx": 384, "pupilSamples": GRID, "maxConvRadiusPx": 32, "exactThreshold": 4, "exactBlurPx": 1 });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

fn plate() -> DepthPlateImage {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; n * 4];
    let mut depth = vec![0.0f32; n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let bar = if x < W as usize / 2 { (x / 16) % 3 == 0 } else { (y / 16) % 3 == 0 };
            if bar && x % 3 == 1 && y % 3 == 1 {
                let i = y * W as usize + x;
                rgba[4 * i..4 * i + 4].copy_from_slice(&[4.0, 3.2, 2.4, 1.0]);
                depth[i] = FOCUS_MM as f32;
            }
        }
    }
    DepthPlateImage { width: W, height: H, layers: 1, rgba, depth_mm: depth }
}

// The mean of each CELL by CELL block of the luminance of a frame.
fn cells(img: &[f32]) -> Vec<f64> {
    let (bw, bh) = (W as usize / CELL, H as usize / CELL);
    let mut out = vec![0.0f64; bw * bh];
    for y in 0..bh * CELL {
        for x in 0..bw * CELL {
            let o = (y * W as usize + x) * 3;
            out[(y / CELL) * bw + x / CELL] += (0.2126 * img[o] + 0.7152 * img[o + 1] + 0.0722 * img[o + 2]) as f64 / (CELL * CELL) as f64;
        }
    }
    out
}

#[test]
fn wide_kernels_do_not_wrap_around_their_blocks() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let p = depth_plate(&plate()).expect("plate");
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let (rgba, inv_z) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
    let gp = DofPlate { id: 1, width: W, height: H, layers: 1, rgba: rgba.clone(), inv_z: inv_z.clone() };
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let rg = rig();
    let section = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let reference = reference_frame(&rg, &section, &RefPlate { width: W as usize, height: H as usize, layers: 1, rgba: &rgba, inv_z: &inv_z }, GRID as usize, threads).expect("reference");
    let frame = r.render(&gpu, &section, &gp, [W, H]).expect("render");
    if let Ok(dir) = std::env::var("DOF_BLOCK_DUMP") {
        let put = |name: &str, v: &[f32]| std::fs::write(format!("{dir}/{name}.f32"), v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        put("block_margin_reference", &reference);
        put("block_margin_gpu", &frame);
    }
    let (a, b) = (cells(&frame), cells(&reference));
    let mean = b.iter().sum::<f64>() / b.len() as f64;
    let light = a.iter().sum::<f64>() / b.iter().sum::<f64>();
    // The largest difference of a block from the reference, relative to the reference's block or a tenth of its mean, whichever is larger.
    let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs() / y.max(0.1 * mean)).fold(0.0f64, f64::max);
    println!("light over the reference {light:.4}, largest {CELL} by {CELL} block difference {worst:.4}");
    assert!((light - 1.0).abs() < 0.03, "light {light} within 0.03 of the reference");
    assert!(worst < 0.25, "block difference {worst} under 0.25");
}
