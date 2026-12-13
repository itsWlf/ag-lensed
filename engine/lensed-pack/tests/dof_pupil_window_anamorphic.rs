// The pupil window of the depth of field stage (dof_reference::pupil_window) for the anamorphics focused by the element of US 9,341,827 B2, from the closest focus to infinity.
// The lenses are the patent's 42 mm (Table 1) and the Cooke Anamorphic/i Special Flare 50mm lookalike at the f-numbers of their files, at 550 nm.
// For each focus distance and each field point, a source at the focus distance, one nearer, and one farther are checked against a brute force grid four times as wide as the axis centered pupil grid: the window has width, and every ray that passes the iris and every rim lies inside it.
// The shape of the light of a defocused source on the row of the bokeh of a recorded demo frame (the Cooke lookalike focused at 2.82 m) is printed as the spot's width at heights across it, against an ellipse.
// Creates no GPU device.

use lensed_core::iris::polygon_edge_radius;
use lensed_core::trace::{encounter_sequence, medium_indices, trace_apertures, trace_sequence};
use lensed_core::Rig;
use lensed_pack::scene::DepthOfField;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::pupil_window;

mod common;

// A lens file, its sensor in mm and pixels, its closest focus in mm (docs/schema/motion.md, Measured), and an f-number in place of the file's, 0 to keep it.
type Lens = (&'static str, [f64; 2], [u32; 2], f64, f64);

// The 42 mm 2x anamorphic of US 9,341,827 B2 on the 24 by 18 mm frame of dof_distortion.rs.
const PATENT: Lens = ("lenses/patents/anamorphic/US9341827_Example01.json", [24.0, 18.0], [1440, 1080], 441.0, 0.0);
// The Cooke Anamorphic/i Special Flare 50mm lookalike on the sensor of its file.
const COOKE: Lens = ("lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json", [21.3, 17.82], [1920, 1606], 488.0, 0.0);

// Focus distances in mm after each lens's closest focus.
const FOCI: [f64; 9] = [500.0, 1000.0, 2000.0, 2820.0, 5000.0, 10000.0, 20000.0, 50000.0, 1e9];

// Field points as shares of the frame: the center, the row of the demo frame's bokeh at three columns, the right edge, the bottom edge, and two corners.
const FIELDS: [[f64; 2]; 8] = [[0.5, 0.5], [0.3, 0.53], [0.5, 0.53], [0.7, 0.53], [0.98, 0.5], [0.5, 0.98], [0.98, 0.98], [0.02, 0.02]];

// Rays per axis of the brute force grid, and its half width in DepthOfField::reach.
const BRUTE: usize = 192;
const BRUTE_SPAN: f64 = 4.0;

// The narrowest half width a window may have, in entrance pupil radii, where rays pass.
const MIN_HALF: f64 = 0.1;

fn rig(lens: Lens, focus_mm: f64) -> (Rig, DepthOfField) {
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(common::repo_dir().join(lens.0)).unwrap()).unwrap();
    raw["sensor"]["width"] = serde_json::json!(lens.1[0]);
    raw["sensor"]["height"] = serde_json::json!(lens.1[1]);
    raw["sensor"]["cols"] = serde_json::json!(lens.2[0]);
    raw["sensor"]["rows"] = serde_json::json!(lens.2[1]);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["sensor"]["z"] = serde_json::json!("auto");
    if lens.4 > 0.0 {
        raw["iris"]["fNumber"] = serde_json::json!(lens.4);
    }
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low" });
    let r = Rig::from_value(&raw).unwrap();
    let s = dof_frame(&r, &dof_shot(&r).unwrap(), &DofGeometry { out: lens.2, plate: lens.2, overscan: 0.0 }).unwrap();
    (r, s)
}

// The lens space point of the plate point at frame share f and inverse depth q (1 / m).
fn source(s: &DepthOfField, out: [u32; 2], f: [f64; 2], q: f64) -> [f64; 3] {
    let (u, v) = (f[0] * out[0] as f64, f[1] * out[1] as f64);
    let z = 1000.0 / q.max(1e-4);
    [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z, s.entrance_pupil_z - (z + s.anchor_dz)]
}

// The point of an n by n grid over the box of center c and half width half.
fn cell(c: [f64; 2], half: [f64; 2], i: usize, j: usize, n: usize) -> [f64; 2] {
    [c[0] + ((2 * i + 1) as f64 / n as f64 - 1.0) * half[0], c[1] + ((2 * j + 1) as f64 / n as f64 - 1.0) * half[1]]
}

// A ray of a source through an entrance pupil plane point: its stop point in stop units, whether it passes the iris and every rim, whether it crosses the stop inside the iris traced without clipping, and its landing on the sensor in mm traced without clipping.
struct Ray {
    uv: [f64; 2],
    passes: bool,
    in_iris: bool,
    land: [f64; 2],
}

fn ray(r: &Rig, s: &DepthOfField, media: &[f64], src: [f64; 3], e: [f64; 2]) -> Option<Ray> {
    let seq = encounter_sequence(&r.lens, None).unwrap();
    let sd = r.lens.surfaces[r.lens.stop_index().unwrap()].semi_diameter;
    let d = [e[0] - src[0], e[1] - src[1], s.entrance_pupil_z - src[2]];
    let a = trace_apertures(&r.lens, &src, &d, media)?;
    if a.dir[2] <= 0.0 {
        return None;
    }
    let uv = [a.stop[0] / sd, a.stop[1] / sd];
    let in_iris = uv[0].hypot(uv[1]) <= polygon_edge_radius(s.iris_blades, s.iris_rotation, s.iris_roundness, s.iris_scale, uv[1].atan2(uv[0]));
    let t = trace_sequence(&r.lens, &src, &d, 550.0, media, &seq, false);
    let passes = in_iris && t.alive && t.dir[2] > 0.0;
    let k = (s.sensor_z - a.pos[2]) / a.dir[2];
    Some(Ray { uv, passes, in_iris, land: [a.pos[0] + k * a.dir[0], a.pos[1] + k * a.dir[1]] })
}

// The entrance pupil plane points of the brute force grid whose rays pass the iris and every rim, and whether the ray to the stop center traces: Newton steps with central differences from the grid ray nearest it reach it within 1e-6.
fn passing(r: &Rig, s: &DepthOfField, media: &[f64], src: [f64; 3]) -> (Vec<[f64; 2]>, bool) {
    let half = BRUTE_SPAN * s.reach;
    let (mut out, mut nearest) = (vec![], (f64::INFINITY, [0.0; 2]));
    for j in 0..BRUTE {
        for i in 0..BRUTE {
            let e = cell([0.0, 0.0], [half, half], i, j, BRUTE);
            if let Some(x) = ray(r, s, media, src, e) {
                let d = x.uv[0].hypot(x.uv[1]);
                if d < nearest.0 {
                    nearest = (d, e);
                }
                if x.passes {
                    out.push(e);
                }
            }
        }
    }
    let uv = |e: [f64; 2]| ray(r, s, media, src, e).map(|x| x.uv);
    let h = 1e-3 * s.entrance_pupil_radius;
    let mut e = nearest.1;
    let mut traced = false;
    for _ in 0..20 {
        let (Some(f), Some(a), Some(b), Some(c), Some(d)) = (uv(e), uv([e[0] + h, e[1]]), uv([e[0] - h, e[1]]), uv([e[0], e[1] + h]), uv([e[0], e[1] - h])) else { break };
        if f[0].hypot(f[1]) < 1e-6 {
            traced = true;
            break;
        }
        let j = [(a[0] - b[0]) / (2.0 * h), (c[0] - d[0]) / (2.0 * h), (a[1] - b[1]) / (2.0 * h), (c[1] - d[1]) / (2.0 * h)];
        let det = j[0] * j[3] - j[1] * j[2];
        e = [e[0] - (j[3] * f[0] - j[1] * f[1]) / det, e[1] - (-j[2] * f[0] + j[0] * f[1]) / det];
    }
    (out, traced)
}

// The window of a source against its brute force pupil: the window, the passing rays, those outside it by more than half a brute force cell, and whether the ray to the stop center traces.
fn check(r: &Rig, s: &DepthOfField, media: &[f64], src: [f64; 3]) -> ([f64; 4], usize, usize, bool) {
    let w = pupil_window(r, s, media, src);
    let (pass, centered) = passing(r, s, media, src);
    let margin = BRUTE_SPAN * s.reach / BRUTE as f64;
    let out = pass.iter().filter(|e| (e[0] - w[0]).abs() > w[2] + margin || (e[1] - w[1]).abs() > w[3] + margin).count();
    (w, pass.len(), out, centered)
}

// The window bounds the iris's image where the stop center traces; where it does not, the edge of the traceable region cuts that image, and the window may miss a corner of it.
fn hold(what: &str, w: [f64; 4], n: usize, out: usize, centered: bool) {
    if centered {
        assert_eq!(out, 0, "{what}: {out} of {n} passing rays outside the window {w:?}");
    } else {
        assert!(out as f64 <= 0.02 * n as f64, "{what}: {out} of {n} passing rays outside the window {w:?}");
    }
}

// Checks every focus, field, and depth of one lens and prints a row for each.
fn sweep(name: &str, lens: Lens) {
    println!("{name}: focus mm, field, source depth: window half widths over the entrance pupil radius; rays of the brute force grid that pass, and those outside the window");
    for focus in std::iter::once(lens.3).chain(FOCI.into_iter().filter(|&f| f > lens.3)) {
        let (r, s) = rig(lens, focus);
        let media = medium_indices(&r.lens, 550.0).unwrap();
        let rep = s.entrance_pupil_radius;
        for f in FIELDS {
            for (label, q) in [("focus", s.focus_q), ("near", (2.0 * s.focus_q).max(1.0 / 0.6)), ("far", 0.25 * s.focus_q)] {
                let (w, n, out, centered) = check(&r, &s, &media, source(&s, lens.2, f, q));
                let note = if centered { "" } else { ", stop center untraced" };
                println!("  {focus:>10} {:.2},{:.2} {label:5} {:>7.0} mm: {:.3} x {:.3}; {n} pass, {out} outside{note}", f[0], f[1], 1000.0 / q.max(1e-6), w[2] / rep, w[3] / rep);
                hold(&format!("{name}, focus {focus} mm, field {f:?}, {label}"), w, n, out, centered);
                if n > 0 {
                    assert!(w[2] / rep > MIN_HALF && w[3] / rep > MIN_HALF, "{name}, focus {focus} mm, field {f:?}, {label}: window {w:?} without width");
                }
            }
        }
    }
}

#[test]
fn the_patent_anamorphic_has_a_pupil_window_with_width_at_every_focus() {
    sweep("US 9,341,827", PATENT);
}

#[test]
fn the_cooke_lookalike_has_a_pupil_window_with_width_at_every_focus() {
    sweep("Cooke Special Flare 50mm", COOKE);
}

// The two sources whose windows had no width: the patent's point at 21 and 8.5 percent of the frame of dof_distortion.rs at 10 m and f/5.6, where the seed lies where the stop map bends at the edge of the traceable region, and its corner point 274 mm away at the closest focus, whose ray to the stop center does not trace.
#[test]
fn the_sources_whose_windows_had_no_width_have_their_pupils() {
    let cases: [(Lens, f64, [f64; 3]); 2] = [
        ((PATENT.0, PATENT.1, PATENT.2, PATENT.3, 5.6), 10000.0, [-3276.6400714872125, 1779.698399971738, -10000.0]),
        (PATENT, PATENT.3, [147.29998457847012, -55.857529712175136, -166.82767602265102]),
    ];
    for (lens, focus, src) in cases {
        let (r, s) = rig(lens, focus);
        let media = medium_indices(&r.lens, 550.0).unwrap();
        let (w, n, out, centered) = check(&r, &s, &media, src);
        println!("focus {focus} mm, source {src:?}: window {w:?}, {n} pass, {out} outside, stop center traced {centered}");
        assert!(n > 0 && w[2] > MIN_HALF * s.entrance_pupil_radius && w[3] > MIN_HALF * s.entrance_pupil_radius);
        hold(&format!("focus {focus} mm, source {src:?}"), w, n, out, centered);
    }
}

// The width of a spot at heights across it, as shares of its widest, from its landing points: the points within 2 percent of the half height of each height.
fn profile(p: &[[f64; 2]]) -> ([f64; 4], Vec<f64>) {
    let b = p.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, e| [b[0].min(e[0]), b[1].min(e[1]), b[2].max(e[0]), b[3].max(e[1])]);
    let (cy, hy) = (0.5 * (b[1] + b[3]), 0.5 * (b[3] - b[1]));
    let width = |h: f64| {
        let band: Vec<f64> = p.iter().filter(|e| (e[1] - cy).abs() >= (h - 0.02) * hy && (e[1] - cy).abs() <= (h + 0.02) * hy).map(|e| e[0]).collect();
        band.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - band.iter().cloned().fold(f64::INFINITY, f64::min)
    };
    let w0 = width(0.0).max(width(0.1));
    (b, [0.0, 0.5, 0.8, 0.9, 0.95].iter().map(|&h| width(h) / w0).collect())
}

// The spot of a source on the row of the demo frame's bokeh, each lens focused at 2.82 m: the Cooke lookalike at f/2.1 as in the demo, the patent's lens, and the Double Gauss at f/2 as a spherical control.
// The rays through a 320 by 320 grid over the source's pupil window are traced without clipping; those that pass the iris and every rim give the spot's profile on the sensor and the iris's own profile in stop units, each beside an ellipse's.
// The share of the iris's rays that pass every rim is the vignetting of the spot.
#[test]
fn the_demo_bokeh_is_the_iris_through_the_anamorphic() {
    let dgauss: Lens = ("lenses/dgauss.50mm.json", [36.0, 24.0], [1920, 1280], 0.0, 2.0);
    let ellipse: Vec<f64> = [0.0f64, 0.5, 0.8, 0.9, 0.95].iter().map(|h| (1.0 - h * h).sqrt()).collect();
    println!("widths at 0, 0.5, 0.8, 0.9, 0.95 of the half height over the widest; an ellipse {:.2?}", ellipse);
    for (name, lens) in [("Cooke Special Flare 50mm", (COOKE.0, COOKE.1, COOKE.2, COOKE.3, 2.1)), ("US 9,341,827", PATENT), ("Double Gauss 50mm", dgauss)] {
        let (r, s) = rig(lens, 2820.0);
        let media = medium_indices(&r.lens, 550.0).unwrap();
        let n = 320;
        println!("{name}, focus 2820 mm, f/{}", r.iris.f_number);
        for f in [[0.5, 0.5], [0.3, 0.53], [0.5, 0.53], [0.7, 0.53], [0.9, 0.53]] {
            for (label, z) in [("1 m", 1000.0), ("1.5 m", 1500.0), ("10 m", 10000.0), ("infinity", 1e9)] {
                let src = source(&s, lens.2, f, 1000.0 / z);
                let w = pupil_window(&r, &s, &media, src);
                let (mut iris, mut land, mut stop) = (0usize, vec![], vec![]);
                for j in 0..n {
                    for i in 0..n {
                        let Some(x) = ray(&r, &s, &media, src, cell([w[0], w[1]], [w[2], w[3]], i, j, n)) else { continue };
                        iris += x.in_iris as usize;
                        if x.passes {
                            land.push(x.land);
                            stop.push(x.uv);
                        }
                    }
                }
                assert!(!land.is_empty(), "{name}, field {f:?}, {label}: no ray passes");
                let (b, spot) = profile(&land);
                let (_, own) = profile(&stop);
                println!(
                    "  field {:.2},{:.2}, source {label:8}: spot {:.3} by {:.3} mm, widths {:.2?}; iris in stop units, widths {:.2?}; {:.1} percent of the iris's rays pass the rims",
                    f[0], f[1], b[2] - b[0], b[3] - b[1], spot, own, 100.0 * land.len() as f64 / iris.max(1) as f64
                );
            }
        }
    }
}
