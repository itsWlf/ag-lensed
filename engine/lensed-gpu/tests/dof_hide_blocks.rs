// The hideable green of a block takes the block's green where no source under it has a hideable share below 1, and the frame matches the frame that transforms the hideable green of every block.
// The scene is one layer: a textured card 0.5 m away, a textured ring of wall 6 m away within 8 pixels of the card, which nearer content can hide whole (share 1), and a textured wall patch 6 m away far from the card (share 0).
// The Double Gauss at f/2 focused at the wall blurs the card by about 25 output pixels.
// The frame of the skip and the frame of the full transform differ by float rounding only, at most 5e-5 of the frame's peak.
// Measured 2.1e-5, at a pixel 3 pixels inside the card's top edge, where the full transform's hideable share of the wall's band is its two convolutions' ratio; the same difference appears with no patch, where every block of the wall's bands takes its green.
// Two renders of the same path differ by up to 8e-6 of the peak (float atomic adds in varying order).
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{dof_hideable, parallax_rate, DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_frame, dof_shot, DofGeometry};
use lensed_pack::DepthPlateImage;

const W: u32 = 768;
const H: u32 = 432;
// The card's left, top, right, and bottom edges in pixels, the ring's width, and the patch's left, top, right, and bottom edges.
const CARD: [usize; 4] = [120, 140, 280, 290];
const RING: usize = 8;
const PATCH: [usize; 4] = [560, 120, 700, 320];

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
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "extendEdges": false });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

// A texture of values from 0.1 to 1.1 over 7 pixel stripes in each direction.
fn texture(x: usize, y: usize) -> f32 {
    0.1 + 0.5 * (((x / 7 + y / 7) % 3) as f32) / 2.0 + 0.5 * ((x % 5) as f32) / 4.0
}

fn plate() -> DepthPlateImage {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; n * 4];
    let mut depth = vec![0.0f32; n];
    let inside = |r: [usize; 4], x: usize, y: usize, grow: usize| x + grow >= r[0] && x < r[2] + grow && y + grow >= r[1] && y < r[3] + grow;
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let t = texture(x, y);
            let (v, d) = if inside(CARD, x, y, 0) {
                ([0.2 * t, t, 0.6 * t, 1.0], 500.0)
            } else if inside(CARD, x, y, RING) || inside(PATCH, x, y, 0) {
                ([t, 0.8 * t, 0.3 * t, 1.0], 6000.0)
            } else {
                ([0.0, 0.0, 0.0, 1.0], 6000.0)
            };
            rgba[4 * i..4 * i + 4].copy_from_slice(&v);
            depth[i] = d;
        }
    }
    DepthPlateImage { width: W, height: H, layers: 1, rgba, depth_mm: depth }
}

#[test]
fn skipped_hideable_transforms_keep_the_frame() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let rig = rig();
    let s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let p = depth_plate(&plate()).unwrap();
    let dp = DofPlate { id: 1, width: p.width, height: p.height, layers: 1, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) };
    // The ring's sources can be hidden whole and the patch's cannot.
    let shares = dof_hideable(W, H, 1, &dp.rgba, &dp.inv_z, parallax_rate(&s));
    let at = |x: usize, y: usize| shares[y * W as usize + x];
    assert_eq!(at(CARD[0] - RING, (CARD[1] + CARD[3]) / 2), 1.0);
    assert_eq!(at(CARD[2] + RING - 1, CARD[1] - RING), 1.0);
    assert_eq!(at((PATCH[0] + PATCH[2]) / 2, (PATCH[1] + PATCH[3]) / 2), 0.0);
    let mut frames = vec![];
    let mut blocks = vec![];
    for always in [false, true] {
        r.always_hide_transform = always;
        frames.push(r.render(&gpu, &s, &dp, [W, H]).expect("render"));
        blocks.push(r.hide_blocks);
    }
    eprintln!("blocks with their own hideable transform and with the green: skip {:?}, always {:?}", blocks[0], blocks[1]);
    assert!(blocks[0][0] > 0 && blocks[0][1] > 0, "the frame has both kinds of blocks: {:?}", blocks[0]);
    assert_eq!(blocks[1][1], 0);
    assert_eq!(blocks[1][0], blocks[0][0] + blocks[0][1]);
    let peak = frames[1].iter().fold(0.0f32, |m, &v| m.max(v.abs()));
    let (mut worst, mut at_px) = (0.0f32, 0usize);
    for (i, (a, b)) in frames[0].iter().zip(&frames[1]).enumerate() {
        if (a - b).abs() > worst {
            worst = (a - b).abs();
            at_px = i / 3;
        }
    }
    eprintln!("largest difference {worst:e} at pixel ({}, {}), {:e} of the peak {peak}", at_px % W as usize, at_px / W as usize, worst / peak);
    assert!(peak > 0.1);
    assert!(worst <= 5e-5 * peak, "largest difference {worst} over the peak {peak}");
}
