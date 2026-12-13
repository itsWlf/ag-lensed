// The depth of field stage on a layered plate: one scene as two plates gives one frame.
// The scene is a gray wall 3 m away and an opaque gray disc 0.5 m away, seen through the Double Gauss at f/2 focused at the disc, which blurs the wall by about 12 output pixels.
// Plate A holds the wall with the disc in front on layer 0 and the wall behind the disc on layer 1, as depthOfField.fill lays out a one layer plate; plate B holds the disc on layer 0 and the whole wall on layer 1.
// The frames differ by at most 3 percent of the wall's value at every pixel, green channel.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_frame, dof_shot, DofGeometry};
use lensed_pack::DepthPlateImage;

const W: u32 = 384;
const H: u32 = 216;
const WALL: f32 = 0.18;

fn rig() -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(500.0);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "extendEdges": false });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

// Plate A (`fill` true) or plate B of the scene.
fn plate(fill: bool) -> DepthPlateImage {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; 2 * n * 4];
    let mut depth = vec![0.0f32; 2 * n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let (dx, dy) = (x as f64 + 0.5 - 0.5 * W as f64, y as f64 + 0.5 - 0.5 * H as f64);
            let disc = dx.hypot(dy) < 24.0;
            let gray = [WALL, WALL, WALL, 1.0];
            if disc {
                rgba[4 * i..4 * i + 4].copy_from_slice(&gray);
                depth[i] = 500.0;
            }
            if fill && !disc {
                rgba[4 * i..4 * i + 4].copy_from_slice(&gray);
                depth[i] = 3000.0;
            }
            if !fill || disc {
                rgba[4 * (n + i)..4 * (n + i) + 4].copy_from_slice(&gray);
                depth[n + i] = 3000.0;
            }
        }
    }
    DepthPlateImage { width: W, height: H, layers: 2, rgba, depth_mm: depth }
}

#[test]
fn one_scene_as_two_plates_gives_one_frame() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let rig = rig();
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let mut frames = vec![];
    for (id, fill) in [(1u64, true), (2, false)] {
        let p = depth_plate(&plate(fill)).unwrap();
        let dp = DofPlate { id, width: p.width, height: p.height, layers: 2, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) };
        frames.push(r.render(&gpu, &s, &dp, [W, H]).expect("render"));
    }
    let d: Vec<f32> = frames[0].iter().zip(&frames[1]).skip(1).step_by(3).map(|(a, b)| (a - b).abs() / WALL).collect();
    let worst = d.iter().fold(0.0f32, |m, &v| m.max(v));
    let mean = d.iter().sum::<f32>() / d.len() as f32;
    println!("difference over the wall's value: mean {mean:.4}, largest {worst:.4}");
    let mut ring = [0.0f32; 12];
    for (k, v) in d.iter().enumerate() {
        let (x, y) = ((k % W as usize) as f64 + 0.5 - 0.5 * W as f64, (k / W as usize) as f64 + 0.5 - 0.5 * H as f64);
        let b = ((x.hypot(y) / 8.0) as usize).min(11);
        ring[b] = ring[b].max(*v);
    }
    println!("largest per 8 px ring from the center: {ring:?}");
    assert!(worst < 0.03, "{worst}");
}
