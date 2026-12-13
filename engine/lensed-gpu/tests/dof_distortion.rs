// depthOfField.compensateDistortion on the GPU (docs/schema/depthoffield.md, Distortion compensation): a plate of dots at the focus distance, drawn where the frame should show them, through a barrel distorting lens.
// The 20 mm f/1.4 of JP2019-117419 at f/8 focused at 2 m, 36 by 20.25 mm frame, 480 by 270 pixels, plate overscan 0, 3 wavelengths, quality low.
// The plate and the section are made as lensed_pack::pack makes them: extended past its edges (dof_edge_extension), through extend_plate with the switch off and through the direction map (dof_distortion, distort_plate) with it on, the section's center moved by the extension.
// Each dot's displacement is the distance from its green centroid to its plate position; with the switch off the lens moves the dots, with it on they keep their positions, with and without compensateVignetting.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, distort_plate, dof_distortion, dof_edge_extension, dof_frame, dof_shot, extend_plate, plate_depth_range, DofGeometry};
use lensed_pack::DepthPlateImage;

const W: u32 = 480;
const H: u32 = 270;
// Dots across and down, their side in pixels, and the half side of the window each dot's centroid is taken over.
const DOTS: [usize; 2] = [9, 5];
const DOT: usize = 2;
const WINDOW: usize = 10;

fn rig(distortion: bool, vignetting: bool) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/patents/photo/JP2019-117419_Example01P.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(20.25);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(2000.0);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["iris"]["fNumber"] = serde_json::json!(8.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "plateOverscan": 0, "extendEdges": true, "compensateDistortion": distortion, "compensateVignetting": vignetting });
    Rig::from_value(&raw).expect("rig")
}

// The top left pixel of each dot, row major: evenly from 8 percent to 92 percent of the frame.
fn dots() -> Vec<[usize; 2]> {
    let at = |k: usize, n: usize, side: u32| ((0.08 + 0.84 * k as f64 / (n - 1) as f64) * side as f64).round() as usize;
    (0..DOTS[1]).flat_map(|j| (0..DOTS[0]).map(move |i| [at(i, DOTS[0], W), at(j, DOTS[1], H)])).collect()
}

fn render(r: &mut DofRenderer, gpu: &Gpu, rig: &Rig, id: u64) -> Vec<f32> {
    let n = (W * H) as usize;
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let mut s = dof_frame(rig, &dof_shot(rig).unwrap(), &g).unwrap();
    // The plate lies on the plane in focus, dark with bright dots, opaque everywhere.
    let depth = (1000.0 / s.focus_q) as f32;
    let mut rgba = [0.0f32, 0.0, 0.0, 1.0].repeat(n);
    for d in dots() {
        for y in d[1]..d[1] + DOT {
            for x in d[0]..d[0] + DOT {
                rgba[4 * (y * W as usize + x)..4 * (y * W as usize + x) + 3].copy_from_slice(&[1.0, 1.0, 1.0]);
            }
        }
    }
    let img = DepthPlateImage { width: W, height: H, layers: 1, rgba, depth_mm: vec![depth; n] };
    let e = dof_edge_extension(rig, &s, [W, H], plate_depth_range(&img), [W, H]);
    let packed = if rig.depth_of_field.compensate_distortion {
        depth_plate(&distort_plate(&img, &dof_distortion(rig, &s, &g, e).unwrap())).unwrap()
    } else {
        depth_plate(&extend_plate(&img, e)).unwrap()
    };
    s.cx += e as f64;
    s.cy += e as f64;
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let plate = DofPlate { id, width: packed.width, height: packed.height, layers: 1, rgba: f32s(&packed.rgba.0), inv_z: f32s(&packed.inv_z.0) };
    r.render(gpu, &s, &plate, [W, H]).expect("render")
}

// The largest and the mean displacement of the dots in output pixels: the green centroid over the window around each dot's plate position against that position.
fn displacement(f: &[f32]) -> (f64, f64) {
    let (mut worst, mut sum) = (0.0f64, 0.0f64);
    let all = dots();
    for d in &all {
        let c = [d[0] as f64 + DOT as f64 / 2.0, d[1] as f64 + DOT as f64 / 2.0];
        let mut m = [0.0f64; 3];
        for y in d[1] + DOT / 2 - WINDOW..d[1] + DOT / 2 + WINDOW {
            for x in d[0] + DOT / 2 - WINDOW..d[0] + DOT / 2 + WINDOW {
                let g = f[(y * W as usize + x) * 3 + 1].max(0.0) as f64;
                m = [m[0] + g, m[1] + g * (x as f64 + 0.5), m[2] + g * (y as f64 + 0.5)];
            }
        }
        let off = (m[1] / m[0] - c[0]).hypot(m[2] / m[0] - c[1]);
        worst = worst.max(off);
        sum += off;
    }
    (worst, sum / all.len() as f64)
}

#[test]
fn in_focus_dots_keep_their_plate_positions() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let (off_max, off_mean) = displacement(&render(&mut r, &gpu, &rig(false, false), 21));
    let (on_max, on_mean) = displacement(&render(&mut r, &gpu, &rig(true, false), 22));
    let (both_max, both_mean) = displacement(&render(&mut r, &gpu, &rig(true, true), 23));
    println!("dot displacement in pixels, largest / mean: off {off_max:.3} / {off_mean:.3}, on {on_max:.3} / {on_mean:.3}, on with vignetting compensation {both_max:.3} / {both_mean:.3}");
    assert!(off_max > 3.0, "the lens moves the dots by {off_max} px");
    assert!(on_max < 0.06, "{on_max}");
    assert!(both_max < 0.06, "{both_max}");
}
