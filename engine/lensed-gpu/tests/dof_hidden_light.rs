// The depth of field stage behind an opaque near card: a light the card hides from the whole pupil sends next to no light to the frame.
// The scene is a black opaque card on layer 0, tilted from 0.40 m at its left edge to 0.46 m at its right, over a gray wall 6 m away on layer 1 with a light of 500 at 0.8 m behind the card's middle.
// The Double Gauss at f/2 focused at the wall blurs the card by about 16 output pixels.
// Every pixel more than 40 pixels inside the card's edge sees only the card; it holds at most 1 percent of the peak of the light's image without the card (0.29 percent measured).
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
// The card's half width and half height in pixels about the frame center.
const CARD: [f64; 2] = [130.0, 80.0];

fn rig() -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(6000.0);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "extendEdges": true });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

// The scene, with or without the card.
fn plate(card: bool) -> DepthPlateImage {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; 2 * n * 4];
    let mut depth = vec![0.0f32; 2 * n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let (dx, dy) = (x as f64 + 0.5 - 0.5 * W as f64, y as f64 + 0.5 - 0.5 * H as f64);
            if card && dx.abs() < CARD[0] && dy.abs() < CARD[1] {
                rgba[4 * i..4 * i + 4].copy_from_slice(&[0.0, 0.0, 0.0, 1.0]);
                depth[i] = (400.0 + 60.0 * (dx + CARD[0]) / (2.0 * CARD[0])) as f32;
            }
            let light = dx.abs() < 2.0 && dy.abs() < 2.0;
            let v = if light { 500.0 } else { WALL };
            rgba[4 * (n + i)..4 * (n + i) + 4].copy_from_slice(&[v, v, v, 1.0]);
            depth[n + i] = if light { 800.0 } else { 6000.0 };
        }
    }
    DepthPlateImage { width: W, height: H, layers: 2, rgba, depth_mm: depth }
}

#[test]
fn a_light_the_card_hides_sends_next_to_no_light() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let rig = rig();
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let mut frames = vec![];
    for (id, card) in [(1u64, true), (2, false)] {
        let p = depth_plate(&plate(card)).unwrap();
        let dp = DofPlate { id, width: p.width, height: p.height, layers: 2, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) };
        frames.push(r.render(&gpu, &s, &dp, [W, H]).expect("render"));
    }
    // The light's image without the card: its largest value over the wall's.
    let peak = frames[1].iter().fold(0.0f32, |m, &v| m.max(v / WALL));
    let mut worst = 0.0f32;
    for y in 0..H as usize {
        for x in 0..W as usize {
            let (dx, dy) = (x as f64 + 0.5 - 0.5 * W as f64, y as f64 + 0.5 - 0.5 * H as f64);
            if dx.abs() < CARD[0] - 40.0 && dy.abs() < CARD[1] - 40.0 {
                for c in 0..3 {
                    worst = worst.max(frames[0][3 * (y * W as usize + x) + c] / WALL);
                }
            }
        }
    }
    println!("largest inside the card over the wall's value {worst:.4}, the light's peak without the card {peak:.1}");
    assert!(worst < 0.01 * peak, "{worst} of {peak}");
}
