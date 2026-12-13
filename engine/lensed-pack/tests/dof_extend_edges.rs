// depthOfField.extendEdges (stages::depth_of_field::extend_plate, dof_edge_extension) through the CPU reference: a uniform plate at infinity with the Nikkor-S 50 mm at f/1.4 focused at 0.6 m, about 5 output pixels of blur, with vignetting compensation.
// The plate and the section are made as lensed_pack::pack makes them: the section of the plate's own size with its center moved by the extension.
// A plate without depth layers imaged with depthOfField.useDepth off is extended the same way.
// Creates no GPU device.

use std::path::PathBuf;

use lensed_pack::stages::depth_of_field::{depth_plate, dof_edge_extension, dof_frame, dof_shot, extend_plate, plate_depth_range, DofGeometry};
use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::DepthPlateImage;

const W: u32 = 120;
const H: u32 = 68;

fn rig(overscan: f64, extend: bool) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/nikkor-s-1964.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(600.0);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["iris"]["fNumber"] = serde_json::json!(1.4);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "plateOverscan": overscan, "extendEdges": extend, "compensateVignetting": true });
    lensed_core::Rig::from_value(&raw).unwrap()
}

// The reference frame of a uniform plate of 0.18 at infinity covering the frame and `overscan` on each side, and the pixels the plate was extended by.
fn frame(overscan: f64, extend: bool) -> (Vec<f32>, u32) {
    let r = rig(overscan, extend);
    let (pw, ph) = ((W as f64 * (1.0 + 2.0 * overscan)).round() as u32, (H as f64 * (1.0 + 2.0 * overscan)).round() as u32);
    let n = (pw * ph) as usize;
    let img = DepthPlateImage { width: pw, height: ph, layers: 1, rgba: [0.18f32, 0.18, 0.18, 1.0].repeat(n), depth_mm: vec![f32::INFINITY; n] };
    let mut s = dof_frame(&r, &dof_shot(&r).unwrap(), &DofGeometry { out: [W, H], plate: [pw, ph], overscan }).unwrap();
    let e = if r.depth_of_field.extend_edges { dof_edge_extension(&r, &s, [W, H], plate_depth_range(&img), [pw, ph]) } else { 0 };
    s.cx += e as f64;
    s.cy += e as f64;
    let packed = depth_plate(&extend_plate(&img, e)).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let (rgba, inv) = (f32s(&packed.rgba.0), f32s(&packed.inv_z.0));
    let p = RefPlate { width: packed.width as usize, height: packed.height as usize, layers: 1, rgba: &rgba, inv_z: &inv };
    (reference_frame(&r, &s, &p, 24, 4).unwrap(), e)
}

// The largest |log2| of the green channel over the frame center's 4 by 4 pixels at every pixel.
fn worst_stops(f: &[f32]) -> f64 {
    let (w, h) = (W as usize, H as usize);
    let g = |x: usize, y: usize| f[(y * w + x) * 3 + 1] as f64;
    let c: f64 = (h / 2 - 2..h / 2 + 2).flat_map(|y| (w / 2 - 2..w / 2 + 2).map(move |x| (x, y))).map(|(x, y)| g(x, y)).sum::<f64>() / 16.0;
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).fold(0.0f64, |m, (x, y)| m.max((g(x, y) / c).log2().abs()))
}

#[test]
fn a_blurred_plate_without_overscan_stays_uniform_to_the_border() {
    let (off, e0) = frame(0.0, false);
    let (on, e) = frame(0.0, true);
    let (a, b) = (worst_stops(&off), worst_stops(&on));
    println!("overscan 0: without the extension {a:.4} stops, with {e} pixels on each side {b:.4} stops");
    assert_eq!(e0, 0);
    assert!(a > 0.3, "{a}");
    assert!(b < 0.06, "{b}");
}

#[test]
fn ample_overscan_leaves_the_frame_as_it_is() {
    let (off, _) = frame(0.25, false);
    let (on, e) = frame(0.25, true);
    let worst = off.iter().zip(&on).map(|(a, b)| (*b as f64 / *a as f64 - 1.0).abs()).fold(0.0, f64::max);
    println!("overscan 0.25: {e} pixels on each side, largest relative difference {worst:.2e}; without {:.4} stops", worst_stops(&off));
    assert!(worst < 1e-4, "{worst}");
}

// The reference frame of a uniform plate of 0.18 without depth layers, packed by pack_scene with depthOfField.useDepth off at a flat depth of 1 km, and the pixels the packed plate was extended by.
fn flat_frame(extend: bool) -> (Vec<f32>, u32) {
    let mut r = rig(0.0, extend);
    r.depth_of_field.use_depth = false;
    r.depth_of_field.flat_depth_mm = 1e6;
    let plate = lensed_pack::PlateImage { width: W, height: H, data: vec![0.18f32; (3 * W * H) as usize] };
    let input = lensed_pack::SceneInput { rig: r.clone(), emitters: vec![], plate: Some(plate), depth_plate: None, frame: 0, source: serde_json::Value::Null, options: Default::default(), images: Default::default() };
    let packed = lensed_pack::pack_scene(&input).unwrap();
    let s = packed.stages.depth_of_field.as_ref().expect("the depth of field section");
    let dp = packed.depth_plate.as_ref().expect("the depth plate");
    assert_eq!(dp.layers, 1);
    assert_eq!(dp.width - W, dp.height - H, "the same pixels on every side");
    let e = (dp.width - W) / 2;
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let (rgba, inv) = (f32s(&dp.rgba.0), f32s(&dp.inv_z.0));
    let p = RefPlate { width: dp.width as usize, height: dp.height as usize, layers: 1, rgba: &rgba, inv_z: &inv };
    (reference_frame(&r, s, &p, 24, 4).unwrap(), e)
}

#[test]
fn a_flat_plate_without_overscan_stays_uniform_to_the_border() {
    let (off, e0) = flat_frame(false);
    let (on, e) = flat_frame(true);
    let (a, b) = (worst_stops(&off), worst_stops(&on));
    println!("useDepth off, overscan 0: without the extension {a:.4} stops, with {e} pixels on each side {b:.4} stops");
    assert_eq!(e0, 0);
    assert!(e > 0, "the flat plate is extended");
    assert!(a > 0.3, "{a}");
    assert!(b < 0.06, "{b}");
}
