// CPU diagnosis of the depth of field stage's color over an iris rack: per wavelength pupil grid sums of field points, per channel kernel sums over the on axis normalization, and the reference frame of a gray plate.
// Creates no GPU device.
// Usage: cargo run --release -p lensed-pack --example dof_color -- <lens.json> [wavelengths] [reference pupil grid]

use lensed_core::iris::polygon_edge_radius;
use lensed_core::trace::{encounter_sequence, medium_indices, trace_sequence};
use lensed_pack::stages::depth_of_field::{depth_plate, dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

fn rig(path: &str, f: f64, waves: u32, cols: u32, rows: u32) -> lensed_core::Rig {
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(cols);
    raw["sensor"]["rows"] = serde_json::json!(rows);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * rows as f64 / cols as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1e9);
    raw["iris"]["fNumber"] = serde_json::json!(f);
    raw["render"]["wavelengths"] = serde_json::json!(waves);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": "draft" });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let waves: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(9);
    let frame_grid: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(48);
    let (cols, rows) = (1920u32, 1080u32);
    let grid = 128usize;
    for &fno in &[2.358, 2.8, 5.6, 11.0, 16.0, 22.0, 36.0] {
        let r = rig(path, fno, waves, cols, rows);
        let shot = dof_shot(&r).unwrap();
        let g = DofGeometry { out: [cols, rows], plate: [cols, rows], overscan: 0.0 };
        let s = dof_frame(&r, &shot, &g).unwrap();
        let lens = &r.lens;
        let seq = encounter_sequence(lens, None).unwrap();
        let traced = s.lambdas.len() - 1;
        let media: Vec<Vec<f64>> = s.lambdas[..traced].iter().map(|&l| medium_indices(lens, l).unwrap()).collect();
        // Per wavelength sum of cell flux of the rays that pass, from plate point (u, v) at inverse depth q, over a grid of half width reach in mm.
        let sums = |u: f64, v: f64, q: f64, reach: f64| -> Vec<f64> {
            let z = 1000.0 / q.max(1e-4);
            let sxy = [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z];
            let dist = z + s.anchor_dz;
            let src = [sxy[0], sxy[1], s.entrance_pupil_z - dist];
            let cell = (2.0 * reach / grid as f64).powi(2);
            let mut out = vec![0.0; traced];
            for j in 0..grid {
                for i in 0..grid {
                    let e = [(-1.0 + (2.0 * i as f64 + 1.0) / grid as f64) * reach, (-1.0 + (2.0 * j as f64 + 1.0) / grid as f64) * reach];
                    let tt = [(e[0] - sxy[0]) / dist, (e[1] - sxy[1]) / dist];
                    let c3 = (1.0 + tt[0] * tt[0] + tt[1] * tt[1]).powf(-1.5);
                    for w in 0..traced {
                        let d = [e[0] - src[0], e[1] - src[1], s.entrance_pupil_z - src[2]];
                        let t = trace_sequence(lens, &src, &d, s.lambdas[w], &media[w], &seq, false);
                        if !t.alive || t.dir[2] <= 0.0 {
                            continue;
                        }
                        let Some(st) = t.stop_uv else { continue };
                        if st[0].hypot(st[1]) > polygon_edge_radius(s.iris_blades, s.iris_rotation, s.iris_roundness, s.iris_scale, st[1].atan2(st[0])) {
                            continue;
                        }
                        out[w] += cell * c3;
                    }
                }
            }
            out
        };
        let chan = |sw: &[f64]| -> [f64; 3] {
            let mut c = [0.0; 3];
            for (w, v) in sw.iter().enumerate() {
                for (k, acc) in c.iter_mut().enumerate() {
                    *acc += s.weights[w][k] * v;
                }
            }
            c
        };
        let center = chan(&sums(s.cx, s.cy, s.focus_q, s.reach));
        println!("f/{fno}: iris_scale {:.4} ep radius {:.4} mm reach {:.4} mm, center kernel per channel {:.5e} {:.5e} {:.5e}", s.iris_scale, s.entrance_pupil_radius, s.reach, center[0], center[1], center[2]);
        for &(fxr, q) in &[(0.0, 0.5), (0.5, s.focus_q), (0.9, s.focus_q), (0.9, 0.5)] {
            let u = s.cx + fxr * 0.5 * cols as f64;
            let a = sums(u, s.cy, q, s.reach);
            let b = sums(u, s.cy, q, 4.0 * s.reach / 1.6);
            let (ca, cb) = (chan(&a), chan(&b));
            let lost: Vec<String> = a.iter().zip(&b).map(|(x, y)| format!("{:.3}", if *y > 0.0 { x / y } else { 0.0 })).collect();
            println!("  field {fxr:.1} q {q:.4}: kernel/center RGB {:.4} {:.4} {:.4}; grid 4x RGB {:.4} {:.4} {:.4}; grid share per wavelength [{}]", ca[0] / center[0], ca[1] / center[1], ca[2] / center[2], cb[0] / center[0], cb[1] / center[1], cb[2] / center[2], lost.join(" "));
        }
        // The reference frame of a uniform gray plate at 2 m, small, with a coarser pupil grid.
        let (w, h) = (64u32, 36u32);
        let rs = rig(path, fno, waves, w, h);
        let gs = DofGeometry { out: [w, h], plate: [w, h], overscan: 0.0 };
        let ss = dof_frame(&rs, &dof_shot(&rs).unwrap(), &gs).unwrap();
        for depth in [1e12f32, 2000.0] {
            let n = (w * h) as usize;
            let img = DepthPlateImage { width: w, height: h, layers: 1, rgba: [0.18f32, 0.18, 0.18, 1.0].repeat(n), depth_mm: vec![depth; n] };
            let p = depth_plate(&img).unwrap();
            let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
            let (rgba, inv) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
            let fr = reference_frame(&rs, &ss, &RefPlate { width: w as usize, height: h as usize, layers: 1, rgba: &rgba, inv_z: &inv }, frame_grid, 16).unwrap();
            let mean = |x0: usize, x1: usize, y0: usize, y1: usize| -> [f64; 3] {
                let mut m = [0.0; 3];
                for y in y0..y1 {
                    for x in x0..x1 {
                        for c in 0..3 {
                            m[c] += fr[(y * w as usize + x) * 3 + c] as f64;
                        }
                    }
                }
                let k = ((x1 - x0) * (y1 - y0)) as f64;
                [m[0] / k, m[1] / k, m[2] / k]
            };
            let c = mean(28, 36, 14, 22);
            let a = mean(4, 60, 4, 32);
            println!("  reference gray 0.18 at {} m: center RGB {:.4} {:.4} {:.4}, frame (4 px in) RGB {:.4} {:.4} {:.4}", depth / 1000.0, c[0], c[1], c[2], a[0], a[1], a[2]);
        }
    }
}
