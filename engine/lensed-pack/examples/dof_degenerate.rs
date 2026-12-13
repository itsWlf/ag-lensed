// CPU emulation of the GPU center kernel's triangle setup (kernels/dof.wgsl meshRaster and splatTriangle in kernel mode) in float32: the share of each wavelength's and each channel's light in triangles whose float32 doubled area `den` is 0, which splatTriangle drops.
// Creates no GPU device.
// Usage: cargo run --release -p lensed-pack --example dof_degenerate -- <lens.json> [wavelengths] [jitter mm]

use lensed_core::iris::polygon_edge_radius;
use lensed_core::trace::{encounter_sequence, medium_indices, trace_sequence};
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let waves: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(9);
    let jitter: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let (cols, rows) = (1920u32, 1080u32);
    for &(fno, q_src) in &[(2.358, -1.0), (2.8, -1.0), (5.6, -1.0), (11.0, -1.0), (16.0, -1.0), (22.0, -1.0), (36.0, -1.0), (36.0, 0.05), (36.0, 0.5)] {
        let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        raw["sensor"]["cols"] = serde_json::json!(cols);
        raw["sensor"]["rows"] = serde_json::json!(rows);
        raw["sensor"]["width"] = serde_json::json!(36.0);
        raw["sensor"]["height"] = serde_json::json!(20.25);
        raw["sensor"]["focusDistanceMm"] = serde_json::json!(1e9);
        raw["iris"]["fNumber"] = serde_json::json!(fno);
        raw["render"]["wavelengths"] = serde_json::json!(waves);
        raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": "draft" });
        let r = lensed_core::Rig::from_value(&raw).unwrap();
        let g = DofGeometry { out: [cols, rows], plate: [cols, rows], overscan: 0.0 };
        let s = dof_frame(&r, &dof_shot(&r).unwrap(), &g).unwrap();
        let lens = &r.lens;
        let seq = encounter_sequence(lens, None).unwrap();
        let traced = s.lambdas.len() - 1;
        let grid = s.pupil_samples as usize;
        // The center kernel's source: on axis at focus_q, at least 1e-4 (10 km), as center_kernel passes it.
        let q = if q_src < 0.0 { s.focus_q.max(1e-4) as f32 as f64 } else { q_src };
        let z = 1000.0 / q;
        let dist = z + s.anchor_dz;
        let side = grid + 1;
        let n = 256.0f32;
        let to_px = [-(cols as f32) / s.sensor_width_mm as f32, rows as f32 / s.sensor_height_mm as f32];
        let off = [0.5 * cols as f32, 0.5 * rows as f32];
        let mut lost = vec![0.0f64; traced];
        let mut all = vec![0.0f64; traced];
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        };
        let mut spot = vec![0.0f64; traced];
        for w in 0..traced {
            let media = medium_indices(lens, s.lambdas[w]).unwrap();
            // Vertex landings in mm (None where the ray fails or leaves the iris) and cos^3 of the slope.
            let mut verts: Vec<Option<([f64; 2], f64)>> = Vec::with_capacity(side * side);
            for j in 0..side {
                for i in 0..side {
                    let e = [(2.0 * i as f64 / grid as f64 - 1.0) * s.reach, (2.0 * j as f64 / grid as f64 - 1.0) * s.reach];
                    let tt = [e[0] / dist, e[1] / dist];
                    let src = [0.0, 0.0, s.entrance_pupil_z - dist];
                    let d = [e[0], e[1], dist];
                    let t = trace_sequence(lens, &src, &d, s.lambdas[w], &media, &seq, false);
                    let ok = t.alive && t.dir[2] > 0.0 && t.stop_uv.is_some_and(|st| st[0].hypot(st[1]) <= polygon_edge_radius(s.iris_blades, s.iris_rotation, s.iris_roundness, s.iris_scale, st[1].atan2(st[0])));
                    if !ok {
                        verts.push(None);
                        continue;
                    }
                    let k = (s.sensor_z - t.pos[2]) / t.dir[2];
                    let x = [t.pos[0] + k * t.dir[0] + jitter * rnd(), t.pos[1] + k * t.dir[1] + jitter * rnd()];
                    verts.push(Some((x, (1.0 + tt[0] * tt[0] + tt[1] * tt[1]).powf(-1.5))));
                }
            }
            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for v in verts.iter().flatten() {
                for c in 0..2 {
                    lo[c] = lo[c].min(v.0[c]);
                    hi[c] = hi[c].max(v.0[c]);
                }
            }
            spot[w] = (hi[0] - lo[0]).max(hi[1] - lo[1]) * cols as f64 / s.sensor_width_mm;
            // The chief point (550 nm, pupil center) is the window's anchor; the on axis chief ray lands at the frame center.
            let chief = off;
            let k_off = [0.5 * n + 0.5 - chief[0], 0.5 * n + 0.5 - chief[1]];
            let px = |x: [f64; 2]| -> [f32; 2] { [(x[0] as f32) * to_px[0] + off[0] + k_off[0], (x[1] as f32) * to_px[1] + off[1] + k_off[1]] };
            let cell = (2.0 * s.reach / grid as f64).powi(2);
            for j in 0..grid {
                for i in 0..grid {
                    let ids = [j * side + i, j * side + i + 1, (j + 1) * side + i + 1, (j + 1) * side + i];
                    for tri in [[ids[0], ids[1], ids[2]], [ids[0], ids[2], ids[3]]] {
                        let (Some(a), Some(b), Some(c)) = (verts[tri[0]], verts[tri[1]], verts[tri[2]]) else { continue };
                        let light = 0.5 * cell * (a.1 + b.1 + c.1) / 3.0;
                        let (pa, pb, pc) = (px(a.0), px(b.0), px(c.0));
                        let den = (pb[1] - pc[1]) * (pa[0] - pc[0]) + (pc[0] - pb[0]) * (pa[1] - pc[1]);
                        all[w] += light;
                        if den == 0.0 {
                            lost[w] += light;
                        }
                    }
                }
            }
        }
        let mut ch = [[0.0f64; 2]; 3];
        for w in 0..traced {
            for (c, acc) in ch.iter_mut().enumerate() {
                acc[0] += s.weights[w][c] * lost[w];
                acc[1] += s.weights[w][c] * all[w];
            }
        }
        let share: Vec<String> = (0..traced).map(|w| format!("{:.0}:{:.3}", s.lambdas[w], lost[w] / all[w].max(1e-30))).collect();
        let spots: Vec<String> = spot.iter().map(|v| format!("{v:.1e}")).collect();
        let kept = [1.0 - ch[0][0] / ch[0][1], 1.0 - ch[1][0] / ch[1][1], 1.0 - ch[2][0] / ch[2][1]];
        println!("f/{fno} source q {q:.1e}: kept per channel {:.4} {:.4} {:.4}; frame gain over the plate (1 / kept) {:.4} {:.4} {:.4}", kept[0], kept[1], kept[2], 1.0 / kept[0], 1.0 / kept[1], 1.0 / kept[2]);
        println!("  dropped share per wavelength [{}]", share.join(" "));
        println!("  spot width px per wavelength [{}]", spots.join(" "));
    }
}
