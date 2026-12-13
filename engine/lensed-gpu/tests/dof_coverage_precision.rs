// The band composite's coverage carries its own precision (blockScale in kernels/dof_conv.wgsl): a frame moves by the size of an input change, and two renders of the same frame agree.
// The plate has two layers of 320 by 180 pixels: a dark wall at 0.8 m of full coverage with blue lamps every 40 pixels, and a bright background at 20 m behind it.
// The wall's coverage shares a transform with its blue light, whose lamps are 2e5 times the wall.
// The Double Gauss 50mm at f/1.4 focused at 1 m, quality low, 3 wavelengths.
// The test reads the green channel at the wall pixels 12 pixels or more from every lamp and 16 pixels or more from the frame's edges, over the wall's own green there (the wall rendered alone).
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};

const W: u32 = 320;
const H: u32 = 180;
const FOCUS_MM: f64 = 1000.0;
const NUDGE: f64 = 1e-7;
const WALL_M: f32 = 0.8;
const BACK_M: f32 = 20.0;
const WALL: f32 = 0.01;
const LAMP_BLUE: f32 = 2000.0;
const BACK: f32 = 50.0;
// Bounds at 1.5 times the largest values of 9 runs with the coverage scale, 1.4e-2 and 2.0e-2, on an NVIDIA adapter with Vulkan, 2026-12-10 (docs/schema/depthoffield.md).
// With the coverage scale held at 1 the same runs give 4.0e-2 to 7.5e-2.
const TWICE: f64 = 2.1e-2;
const NUDGED: f64 = 3.0e-2;

fn rig(focus_mm: f64) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["iris"]["fNumber"] = serde_json::json!(1.4);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "extendEdges": true });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

// Whether plate pixel (x, y) is a lamp of the wall.
fn lamp(x: usize, y: usize) -> bool {
    x % 40 == 20 && y % 40 == 20
}

// Whether output pixel (x, y) lies 12 pixels or more from every lamp and 16 pixels or more from the frame's edges.
fn dark(x: usize, y: usize) -> bool {
    let near_lamp = (x % 40).abs_diff(20) < 12 && (y % 40).abs_diff(20) < 12;
    x >= 16 && y >= 16 && x < W as usize - 16 && y < H as usize - 16 && !near_lamp
}

// The wall in layer 0, and the background in layer 1 when `back` is set.
fn plate(back: bool) -> DofPlate {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; 8 * n];
    let mut inv_z = vec![-1.0f32; 2 * n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let b = if lamp(x, y) { LAMP_BLUE } else { WALL };
            rgba[4 * i..4 * i + 4].copy_from_slice(&[WALL, WALL, b, 1.0]);
            inv_z[i] = 1.0 / WALL_M;
            if back {
                rgba[4 * (n + i)..4 * (n + i) + 4].copy_from_slice(&[BACK, BACK, BACK, 1.0]);
                inv_z[n + i] = 1.0 / BACK_M;
            }
        }
    }
    DofPlate { id: if back { 12 } else { 13 }, width: W, height: H, layers: 2, rgba, inv_z }
}

fn render(r: &mut DofRenderer, gpu: &Gpu, focus_mm: f64, p: &DofPlate) -> Vec<f32> {
    let rg = rig(focus_mm);
    let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
    r.render(gpu, &s, p, [W, H]).expect("render")
}

// The largest difference of the green channel at the dark wall pixels, over the wall's green there.
fn dark_difference(a: &[f32], b: &[f32], wall: &[f32]) -> f64 {
    let mut d = 0.0f64;
    for y in 0..H as usize {
        for x in 0..W as usize {
            if dark(x, y) {
                let i = 3 * (y * W as usize + x) + 1;
                d = d.max((a[i] as f64 - b[i] as f64).abs() / wall[i] as f64);
            }
        }
    }
    d
}

#[test]
fn a_wall_over_a_bright_background_moves_with_its_input_and_repeats() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let (with_back, wall_only) = (plate(true), plate(false));
    let wall = render(&mut r, &gpu, FOCUS_MM, &wall_only);
    let base = render(&mut r, &gpu, FOCUS_MM, &with_back);
    let again = render(&mut r, &gpu, FOCUS_MM, &with_back);
    let nudged = render(&mut r, &gpu, FOCUS_MM * (1.0 + NUDGE), &with_back);
    assert!(base.iter().all(|v| v.is_finite()));
    let middle = wall[3 * ((H as usize / 2) * W as usize + W as usize / 4) + 1];
    let twice = dark_difference(&again, &base, &wall);
    let moved = dark_difference(&nudged, &base, &wall);
    println!("wall green {middle:.5}; two renders {twice:.2e}; focus times 1 + {NUDGE:e}: {moved:.2e} (of the wall's green)");
    assert!(twice <= TWICE, "two renders differ by {twice:.2e} of the wall's green, over {TWICE:e}");
    assert!(moved <= NUDGED, "a focus change of {NUDGE:e} moves the wall by {moved:.2e} of its green, over {NUDGED:e}");
}
