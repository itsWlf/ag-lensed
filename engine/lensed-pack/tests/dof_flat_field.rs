// The flat field of depthOfField.compensateVignetting (DofFlatField, dof_reference::flat_field) against the illumination traced at every point (dof_reference::flat_illumination) and against uniform plates through the CPU reference.
// Creates no GPU device.

use std::path::PathBuf;

use lensed_pack::stages::depth_of_field::{catmull_rom, depth_plate, dof_frame, dof_shot, DofFlatField, DofGeometry, DOF_FLAT_PUPIL};
use lensed_pack::stages::dof_reference::{flat_field, flat_illumination, reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const THREADS: usize = 4;

fn rig(lens: &str, w: u32, h: u32, f_number: f64, focus_mm: f64, compensate: bool) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(lens)).unwrap()).unwrap();
    let sw = raw["sensor"]["width"].as_f64().unwrap_or(36.0);
    raw["sensor"]["cols"] = serde_json::json!(w);
    raw["sensor"]["rows"] = serde_json::json!(h);
    raw["sensor"]["height"] = serde_json::json!(sw * h as f64 / w as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "compensateVignetting": compensate });
    lensed_core::Rig::from_value(&raw).unwrap()
}

fn section(r: &lensed_core::Rig, overscan: f64) -> lensed_pack::scene::DepthOfField {
    let (w, h) = (r.sensor.cols, r.sensor.rows);
    let plate = [(w as f64 * (1.0 + 2.0 * overscan)).round() as u32, (h as f64 * (1.0 + 2.0 * overscan)).round() as u32];
    dof_frame(r, &dof_shot(r).unwrap(), &DofGeometry { out: [w, h], plate, overscan }).unwrap()
}

// The reference frame of a uniform plate of 0.18 at one depth covering the frame and the section's overscan, with a pupil grid of `grid`.
fn uniform_frame(r: &lensed_core::Rig, s: &lensed_pack::scene::DepthOfField, depth_mm: f32, grid: usize) -> Vec<f32> {
    let (pw, ph) = ((2.0 * s.cx).round() as usize, (2.0 * s.cy).round() as usize);
    let n = pw * ph;
    let img = DepthPlateImage { width: pw as u32, height: ph as u32, layers: 1, rgba: [0.18f32, 0.18, 0.18, 1.0].repeat(n), depth_mm: vec![depth_mm; n] };
    let p = depth_plate(&img).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let (rgba, inv) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
    reference_frame(r, s, &RefPlate { width: pw, height: ph, layers: 1, rgba: &rgba, inv_z: &inv }, grid, THREADS).unwrap()
}

// The largest |log2| of the green channel over its frame center (4 by 4 pixels).
fn worst_stops(f: &[f32], w: usize, h: usize) -> f64 {
    let g = |x: usize, y: usize| f[(y * w + x) * 3 + 1] as f64;
    let mut c = 0.0;
    for y in h / 2 - 2..h / 2 + 2 {
        for x in w / 2 - 2..w / 2 + 2 {
            c += g(x, y) / 16.0;
        }
    }
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).fold(0.0f64, |m, (x, y)| m.max((g(x, y) / c).log2().abs()))
}

#[test]
fn the_interpolation_keeps_a_line_up_to_the_edges() {
    for n in [2u32, 3, 9, 33] {
        for k in 0..=200 {
            let f = k as f64 / 200.0;
            let (w, i) = catmull_rom(f, n);
            assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12);
            let line: f64 = w.iter().zip(i).map(|(a, j)| a * (3.0 + 2.0 * j as f64)).sum();
            assert!((line - (3.0 + 2.0 * f * (n - 1) as f64)).abs() < 1e-9, "{n} nodes at {f}: {line}");
        }
    }
}

#[test]
fn the_gain_is_one_over_the_illumination_and_zero_without_light() {
    let out = [64, 36];
    let nodes = lensed_pack::stages::depth_of_field::dof_flat_nodes(64, 36, 0);
    let n = (nodes[0] * nodes[1]) as usize;
    let lit = DofFlatField { nodes, out, illumination: vec![[0.25, 0.5, 2.0]; n] };
    assert_eq!(lit.gain_at(10.0, 20.0), [4.0, 2.0, 0.5]);
    let dark = DofFlatField { nodes, out, illumination: vec![[0.0; 3]; n] };
    let mut frame = vec![1.0f32; 64 * 36 * 3];
    dark.apply(&mut frame);
    assert!(frame.iter().all(|&v| v == 0.0));
}

// The 20 mm f/1.46 of JP2019-117419 wide open, whose corners lie 3.4 stops under the center: the flat field holds the illumination traced at every point of a lattice three times as fine as its own within 0.03 stops.
#[test]
fn the_flat_field_holds_a_wide_lens_wide_open() {
    let r = rig("lenses/patents/photo/JP2019-117419_Example01P.json", 96, 54, 1.46, 2000.0, true);
    let s = section(&r, 0.0);
    let out = [96, 54];
    let field = flat_field(&r, &s, out, THREADS).unwrap();
    let (nx, ny) = (97usize, 55usize);
    let targets: Vec<[f64; 2]> = (0..ny).flat_map(|j| (0..nx).map(move |i| [i as f64 * 96.0 / (nx - 1) as f64, j as f64 * 54.0 / (ny - 1) as f64])).collect();
    let exact = flat_illumination(&r, &s, out, &targets, DOF_FLAT_PUPIL, THREADS).unwrap();
    let mut worst = 0.0f64;
    for (t, e) in targets.iter().zip(&exact) {
        if e[1] > 0.0 {
            worst = worst.max((field.gain_at(t[0], t[1])[1] * e[1]).log2().abs());
        }
    }
    println!("flat field {} by {} nodes: worst {worst:.4} stops", field.nodes[0], field.nodes[1]);
    assert!(worst < 0.03, "the flat field misses the illumination by {worst} stops");
}

// The same lens through the CPU reference: a uniform plate in focus renders within 0.06 stops of its center at every pixel with the compensation, and 3 stops under it in the corners without.
#[test]
fn a_plate_in_focus_renders_flat_through_a_wide_lens_wide_open() {
    let (w, h) = (64usize, 36usize);
    let off = rig("lenses/patents/photo/JP2019-117419_Example01P.json", w as u32, h as u32, 1.46, 2000.0, false);
    let on = rig("lenses/patents/photo/JP2019-117419_Example01P.json", w as u32, h as u32, 1.46, 2000.0, true);
    let s_off = section(&off, 0.1);
    let s_on = section(&on, 0.1);
    let depth = 1000.0 / s_on.focus_q as f32;
    let (a, b) = (worst_stops(&uniform_frame(&off, &s_off, depth, 32), w, h), worst_stops(&uniform_frame(&on, &s_on, depth, 32), w, h));
    println!("without {a:.4} stops, with {b:.4} stops");
    assert!(a > 3.0, "{a}");
    assert!(b < 0.06, "{b}");
}

// A uniform plate 0.3 m away with the Summicron at f/2 focused at 2 m: the flat field of the focus distance renders it flat, as it does a plate in focus.
#[test]
fn a_near_plate_renders_flat_with_the_field_of_the_focus_distance() {
    let (w, h) = (48usize, 27usize);
    let off = rig("lenses/summicron-1976.50mm.json", w as u32, h as u32, 2.0, 2000.0, false);
    let on = rig("lenses/summicron-1976.50mm.json", w as u32, h as u32, 2.0, 2000.0, true);
    let (s_off, s_on) = (section(&off, 0.2), section(&on, 0.2));
    let (a, b) = (worst_stops(&uniform_frame(&off, &s_off, 300.0, 48), w, h), worst_stops(&uniform_frame(&on, &s_on, 300.0, 48), w, h));
    println!("blur {:.1} px: without {a:.4} stops, with {b:.4} stops", (1000.0 / 300.0 - s_on.focus_q) * s_on.blur_slope);
    assert!(a > 0.5, "{a}");
    assert!(b < 0.04, "{b}");
}
