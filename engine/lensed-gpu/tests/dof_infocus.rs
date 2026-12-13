// Full mode's selection of the pixels it traces one by one (docs/schema/depthoffield.md, Full mode): the GPU's kernel extent table against the CPU's, and a focus sweep of a bright point through the crossover at depthOfField.exactBlurPx.
// The Double Gauss 50mm (lenses/dgauss.50mm.json), 384 by 216 output, 9 wavelengths, and the kernel extent table of the SIGMA Cine FF Classic 50mm lookalike; the point lies 2 m away on a black plate, at the frame center and at 0.3 of the half width.
// Across the sweep the point's kernel radius runs from under a pixel to about 4 pixels, so its light moves from the convolution to the exact splat; its light and centroid must stay within 2 percent and 0.1 pixel of full mode tracing every bright pixel (exactBlurPx 0), and the light may change between neighboring frames by at most 0.5 percent more than it does there.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::extent_table;

const W: u32 = 384;
const H: u32 = 216;
const POINT_M: f32 = 2.0;
const VALUE: f32 = 50.0;

const LENS: &str = "lenses/dgauss.50mm.json";
// A lens whose first surface reaches 2.1 mm in front of its vertex within its semi diameter, so rays at the field edge cross it in front of the vertex plane.
const SIGMA: &str = "lenses/lookalike/sigma-cine-ff-classic/sigma-cine-ff-classic.50mm.json";

fn rig(f_number: f64, focus_mm: f64, blur_px: f64) -> Rig {
    rig_of(LENS, f_number, focus_mm, blur_px)
}

fn rig_of(lens: &str, f_number: f64, focus_mm: f64, blur_px: f64) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(lens)).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    raw["render"]["wavelengths"] = serde_json::json!(9);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "custom", "mode": "full", "pupilSamples": 64, "exactThreshold": 4 });
    let mut r = Rig::from_value(&raw).expect("rig");
    r.depth_of_field.exact_blur_px = blur_px;
    r
}

// Two bright plate pixels on black: the frame center and 0.3 of the half width to the right.
fn plate() -> DofPlate {
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; 4 * n];
    let mut inv_z = vec![-1.0f32; n];
    for x in [W / 2, W / 2 + (0.3 * (W / 2) as f64) as u32] {
        let i = ((H / 2) * W + x) as usize;
        rgba[4 * i..4 * i + 4].copy_from_slice(&[VALUE, VALUE, VALUE, 1.0]);
        inv_z[i] = 1.0 / POINT_M;
    }
    DofPlate { id: 7, width: W, height: H, layers: 1, rgba, inv_z }
}

// The green light and its centroid (x, y) of each of the two points.
type Points = [(f64, f64, f64); 2];

// The green light and its centroid in the left and the right half of the frame.
fn measure(img: &[f32]) -> Points {
    let mut m = [(0.0f64, 0.0f64, 0.0f64); 2];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let v = img[3 * (y * W as usize + x) + 1] as f64;
            let k = usize::from(x >= W as usize / 2 + 20);
            m[k].0 += v;
            m[k].1 += v * (x as f64 + 0.5);
            m[k].2 += v * (y as f64 + 0.5);
        }
    }
    m.map(|(s, x, y)| (s, x / s.max(1e-30), y / s.max(1e-30)))
}

#[test]
fn the_gpu_kernel_extents_match_the_cpu_and_a_focus_sweep_crosses_over_continuously() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let p = plate();
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let mut failures = Vec::new();
    for f_number in [2.8, 8.0] {
        // Focus distances whose thin lens blur radius of the point runs from 0 to about 4 pixels, nearer than the point.
        let probe = rig(f_number, 2000.0, 1.0);
        let s0 = dof_frame(&probe, &dof_shot(&probe).unwrap(), &g).unwrap();
        let frames = 17;
        let mut last: Option<(Points, Points)> = None;
        for k in 0..frames {
            let dq = 4.0 / s0.blur_slope * k as f64 / (frames - 1) as f64;
            let focus_mm = 1000.0 / (1.0 / POINT_M as f64 + dq);
            let mut out = vec![];
            for blur in [1.0, 0.0] {
                let rg = rig(f_number, focus_mm, blur);
                let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).unwrap();
                let img = r.render(&gpu, &s, &p, [W, H]).expect("render");
                out.push(measure(&img));
                // The GPU's kernel extent table against the CPU's, once per f-number.
                if blur == 1.0 && k == frames / 2 {
                    let e = r.extents.clone().expect("a kernel extent table");
                    let cpu = extent_table(&rg, &s, [W, H], [W, H], e.q0, e.dq, e.bands).unwrap();
                    let worst = e.radius.iter().zip(&cpu.radius).map(|(a, b)| ((a - b).abs() / (0.02 + 0.01 * b.abs())) as f64).fold(0.0, f64::max);
                    println!("f/{f_number}: extent table {} bands, {}x{} nodes, worst GPU against CPU difference over (0.02 px + 1 percent): {worst:.3}", e.bands, e.nodes[0], e.nodes[1]);
                    if worst > 1.0 {
                        failures.push(format!("f/{f_number}: the GPU kernel extents differ from the CPU's by {worst} times the tolerance"));
                    }
                }
            }
            let (new, old) = (out[0], out[1]);
            for side in 0..2 {
                let (en, xn, yn) = new[side];
                let (eo, xo, yo) = old[side];
                println!("f/{f_number} frame {k} focus {focus_mm:.1} mm side {side}: light {:.5} against {:.5}, centroid ({xn:.3}, {yn:.3}) against ({xo:.3}, {yo:.3})", en, eo);
                if (en / eo - 1.0).abs() > 0.02 {
                    failures.push(format!("f/{f_number} frame {k} side {side}: light {en} against {eo}"));
                }
                if (xn - xo).hypot(yn - yo) > 0.1 {
                    failures.push(format!("f/{f_number} frame {k} side {side}: centroid ({xn}, {yn}) against ({xo}, {yo})"));
                }
                if let Some((pn, po)) = last {
                    let (dn, d_o) = ((en / pn[side].0 - 1.0).abs(), (eo / po[side].0 - 1.0).abs());
                    if dn > d_o + 0.005 {
                        failures.push(format!("f/{f_number} frame {k} side {side}: the light changes by {dn} from the frame before, against {d_o} tracing every pixel"));
                    }
                }
            }
            last = Some((new, old));
        }
        // The kernel extent table of the SIGMA lens at the middle frame's focus.
        let probe = rig_of(SIGMA, f_number, 2000.0, 1.0);
        let s0 = dof_frame(&probe, &dof_shot(&probe).unwrap(), &g).unwrap();
        let focus_mm = 1000.0 / (1.0 / POINT_M as f64 + 2.0 / s0.blur_slope);
        let rg = rig_of(SIGMA, f_number, focus_mm, 1.0);
        let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).unwrap();
        r.render(&gpu, &s, &p, [W, H]).expect("render");
        let e = r.extents.clone().expect("a kernel extent table");
        let cpu = extent_table(&rg, &s, [W, H], [W, H], e.q0, e.dq, e.bands).unwrap();
        let worst = e.radius.iter().zip(&cpu.radius).map(|(a, b)| ((a - b).abs() / (0.02 + 0.01 * b.abs())) as f64).fold(0.0, f64::max);
        println!("f/{f_number}: SIGMA extent table {} bands, {}x{} nodes, worst GPU against CPU difference over (0.02 px + 1 percent): {worst:.3}", e.bands, e.nodes[0], e.nodes[1]);
        if worst > 1.0 {
            failures.push(format!("f/{f_number}: the SIGMA kernel extents differ from the CPU's by {worst} times the tolerance"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
