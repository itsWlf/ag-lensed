// The pupil window of the depth of field stage (dof_reference::pupil_window): the light of a field point through its window against a brute force grid about the axis four times as wide at four times the rays per axis.
// The 20 mm f/1.4 of JP2019-117419 stopped down to f/8, whose off axis pupil lies outside the axis centered grid of 1.6 entrance pupil radii, and the Nikkor-S 50 mm at f/1.4, whose pupil lies inside it.
// Creates no GPU device.

use std::path::PathBuf;

use lensed_core::iris::polygon_edge_radius;
use lensed_core::trace::{encounter_sequence, medium_indices, trace_sequence};
use lensed_pack::stages::depth_of_field::{dof_flat_points_at, dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::{chief_open, flat_illumination};

const THREADS: usize = 4;
const N: usize = 96;
const BRUTE: usize = 4;

fn rig(lens: &str, f_number: f64) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(lens)).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(96);
    raw["sensor"]["rows"] = serde_json::json!(54);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(20.25);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(2000.0);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low" });
    lensed_core::Rig::from_value(&raw).unwrap()
}

// The relative illumination (green) at the right edge's middle and at the corner by the stage's pupil windows and by the brute force grid, in stops.
fn illumination(lens: &str, f_number: f64) -> Vec<(f64, f64)> {
    let r = rig(lens, f_number);
    let out = [96u32, 54u32];
    let s = dof_frame(&r, &dof_shot(&r).unwrap(), &DofGeometry { out, plate: out, overscan: 0.0 }).unwrap();
    let targets = [[96.0, 27.0], [96.0, 54.0]];
    let windowed = flat_illumination(&r, &s, out, &targets, N, THREADS).unwrap();
    let lens = &r.lens;
    let seq = encounter_sequence(lens, None).unwrap();
    let traced = s.lambdas.len() - 1;
    let media: Vec<Vec<f64>> = s.lambdas[..traced].iter().map(|&l| medium_indices(lens, l).unwrap()).collect();
    let cm = medium_indices(lens, s.lambdas[s.wave_center as usize]).unwrap();
    let pts = dof_flat_points_at(&s, &targets, |u, v| chief_open(&r, &s, &cm, out, u, v));
    let n = N * BRUTE;
    let reach = s.reach * BRUTE as f64;
    let brute = |u: f64, v: f64| -> f64 {
        let z = 1000.0 / s.focus_q;
        let sp = [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z, z + s.anchor_dz];
        let src = [sp[0], sp[1], s.entrance_pupil_z - sp[2]];
        let mut sum = 0.0;
        for j in 0..n {
            for i in 0..n {
                let e = [((2 * i + 1) as f64 / n as f64 - 1.0) * reach, ((2 * j + 1) as f64 / n as f64 - 1.0) * reach];
                let tt = [(e[0] - sp[0]) / sp[2], (e[1] - sp[1]) / sp[2]];
                for (w, m) in media.iter().enumerate() {
                    let t = trace_sequence(lens, &src, &[e[0] - src[0], e[1] - src[1], s.entrance_pupil_z - src[2]], s.lambdas[w], m, &seq, false);
                    let Some(st) = t.stop_uv.filter(|_| t.alive && t.dir[2] > 0.0) else { continue };
                    if st[0].hypot(st[1]) <= polygon_edge_radius(s.iris_blades, s.iris_rotation, s.iris_roundness, s.iris_scale, st[1].atan2(st[0])) {
                        sum += (1.0 + tt[0] * tt[0] + tt[1] * tt[1]).powf(-1.5) * s.weights[w][1];
                    }
                }
            }
        }
        let (a, b) = ((u - s.cx) / s.fx, (v - s.cy) / s.fy);
        sum / (1.0 + a * a + b * b).sqrt()
    };
    let c = brute(s.cx, s.cy);
    (0..2).map(|k| (windowed[k][1].log2(), (brute(pts[k].u, pts[k].v) / c / pts[k].area).log2())).collect()
}

#[test]
fn a_wide_lens_stopped_down_sees_its_whole_pupil_off_axis() {
    for (name, (w, b)) in ["edge", "corner"].iter().zip(illumination("lenses/patents/photo/JP2019-117419_Example01P.json", 8.0)) {
        println!("f/8 {name}: windows {w:+.4} stops, brute force {b:+.4} stops");
        assert!((w - b).abs() < 0.02, "{name}: {w} against {b}");
    }
}

#[test]
fn a_lens_whose_pupil_fits_the_axis_grid_keeps_its_light() {
    for (name, (w, b)) in ["edge", "corner"].iter().zip(illumination("lenses/nikkor-s-1964.50mm.json", 1.4)) {
        println!("f/1.4 {name}: windows {w:+.4} stops, brute force {b:+.4} stops");
        assert!((w - b).abs() < 0.02, "{name}: {w} against {b}");
    }
}
