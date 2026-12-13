// The depth of field stage keeps a receding surface's light at every output resolution.
// The plate is one layer, a gray floor of 0.18 whose inverse depth runs linearly from 1 / 30 m at the top row to 1 / 0.4 m at the bottom row, the plate of a plane seen from above it.
// The Double Gauss at f/1.4 is focused at 3 m, quality low, three wavelengths, at 240 by 135, 480 by 270, 960 by 540, and 1920 by 1080 pixels with the plate at the output's size.
// A plane does not hide itself from a pupil that lies on its visible side, so no part of the floor hides another (docs/schema/depthoffield.md, Compositing).
// The green mean inside a margin of 15 percent of each side stays within 1 percent of the mean at 240 by 135, and within 2 percent of the CPU reference's (lensed_pack::stages::dof_reference) at 240 by 135.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

fn rig(w: u32, h: u32) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(w);
    raw["sensor"]["rows"] = serde_json::json!(h);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * h as f64 / w as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(3000.0);
    raw["iris"]["fNumber"] = serde_json::json!(1.4);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "extendEdges": false });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

fn floor(w: u32, h: u32) -> DepthPlateImage {
    let n = (w * h) as usize;
    let mut depth = vec![0.0f32; n];
    for y in 0..h as usize {
        let v = (y as f64 + 0.5) / h as f64;
        let q = 1.0 / 30000.0 + v * (1.0 / 400.0 - 1.0 / 30000.0);
        depth[y * w as usize..(y + 1) * w as usize].fill((1.0 / q) as f32);
    }
    DepthPlateImage { width: w, height: h, layers: 1, rgba: [0.18f32, 0.18, 0.18, 1.0].repeat(n), depth_mm: depth }
}

// The green mean inside a margin of 15 percent of each side.
fn inner(img: &[f32], w: u32, h: u32) -> f64 {
    let (x0, x1, y0, y1) = ((w as f64 * 0.15) as usize, (w as f64 * 0.85) as usize, (h as f64 * 0.15) as usize, (h as f64 * 0.85) as usize);
    let mut s = 0.0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            s += img[3 * (y * w as usize + x) + 1] as f64;
        }
    }
    s / ((x1 - x0) * (y1 - y0)) as f64
}

#[test]
fn a_receding_floor_keeps_its_light_at_every_resolution() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let mut first = None;
    for (id, w) in [240u32, 480, 960, 1920].into_iter().enumerate() {
        let h = w * 9 / 16;
        let rg = rig(w, h);
        let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &DofGeometry { out: [w, h], plate: [w, h], overscan: 0.0 }).unwrap();
        let p = depth_plate(&floor(w, h)).unwrap();
        let plate = DofPlate { id: id as u64 + 1, width: w, height: h, layers: 1, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) };
        let mean = inner(&r.render(&gpu, &s, &plate, [w, h]).expect("render"), w, h);
        let Some(base) = first else {
            let reference = reference_frame(&rg, &s, &RefPlate { width: w as usize, height: h as usize, layers: 1, rgba: &plate.rgba, inv_z: &plate.inv_z }, 48, threads).expect("reference");
            let to_ref = mean / inner(&reference, w, h);
            println!("{w} by {h}: mean {mean:.5}, over the CPU reference {to_ref:.4}");
            assert!((to_ref - 1.0).abs() < 0.02, "{w} by {h}: {to_ref} of the reference");
            first = Some(mean);
            continue;
        };
        let ratio = mean / base;
        println!("{w} by {h}: mean {mean:.5}, over the mean at 240 by 135 {ratio:.4}");
        assert!((ratio - 1.0).abs() < 0.01, "{w} by {h}: {ratio} of the light at 240 by 135");
    }
}
