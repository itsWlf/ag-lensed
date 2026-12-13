// depthOfField.extendEdges on the GPU: a uniform plate at infinity, plate overscan 0, with the Nikkor-S 50 mm at f/1.4 focused at 0.6 m and vignetting compensation, 192 by 108 pixels, about 8 output pixels of blur.
// The plate and the section are made as lensed_pack::pack makes them: the section of the plate's own size with its center moved by the extension (dof_edge_extension, extend_plate).
// With the extension every pixel keeps the frame center's value within 0.06 stops; without it the border is darker than that.
// A barrel distorting lens sees past a plate without overscan: the Canon EF 15mm f/2.8 Fisheye patent example (JP 1988-017421, Example 3, efl 15.28 mm) at f/4 focused at 10.7 m with a plate camera of 15.28 mm keeps every pixel within 0.15 stops of the center with the extension, and a plate extended by half the edge's reach leaves a dark border.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{depth_plate, dof_edge_extension, dof_edge_reach, dof_frame, dof_shot, extend_plate, plate_depth_range, DofGeometry};
use lensed_pack::DepthPlateImage;

const W: u32 = 192;
const H: u32 = 108;

fn render(r: &mut DofRenderer, gpu: &Gpu, extend: bool) -> (Vec<f32>, u32) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/nikkor-s-1964.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(20.25);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(600.0);
    raw["iris"]["fNumber"] = serde_json::json!(1.4);
    raw["render"]["wavelengths"] = serde_json::json!(9);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "plateOverscan": 0, "extendEdges": extend, "compensateVignetting": true });
    let rig = lensed_core::Rig::from_value(&raw).unwrap();
    let n = (W * H) as usize;
    let img = DepthPlateImage { width: W, height: H, layers: 1, rgba: [0.18f32, 0.18, 0.18, 1.0].repeat(n), depth_mm: vec![f32::INFINITY; n] };
    let mut s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
    let e = if rig.depth_of_field.extend_edges { dof_edge_extension(&rig, &s, [W, H], plate_depth_range(&img), [W, H]) } else { 0 };
    s.cx += e as f64;
    s.cy += e as f64;
    let packed = depth_plate(&extend_plate(&img, e)).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let plate = DofPlate { id: 11 + e as u64, width: packed.width, height: packed.height, layers: 1, rgba: f32s(&packed.rgba.0), inv_z: f32s(&packed.inv_z.0) };
    (r.render(gpu, &s, &plate, [W, H]).expect("render"), e)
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
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let (off, _) = render(&mut r, &gpu, false);
    let (on, e) = render(&mut r, &gpu, true);
    let (a, b) = (worst_stops(&off), worst_stops(&on));
    println!("without the extension {a:.4} stops, with {e} pixels on each side {b:.4} stops");
    assert!(a > 0.3, "{a}");
    assert!(b < 0.06, "{b}");
}

// The Canon EF 15mm f/2.8 Fisheye patent example at f/4 focused at 10.7 m, plateFocalMm 15.28, a uniform plate at 10.7 m: the frame and the pixels the frame's edge reaches past the plate.
fn render_barrel(r: &mut DofRenderer, gpu: &Gpu, short: bool) -> (Vec<f32>, f64) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/patents/photo/JP1988-017421_Example03P.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(20.955);
    raw["sensor"]["height"] = serde_json::json!(20.955 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(10700.0);
    raw["iris"]["fNumber"] = serde_json::json!(4.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "plateOverscan": 0, "plateFocalMm": 15.28, "extendEdges": true, "compensateVignetting": true });
    let rig = lensed_core::Rig::from_value(&raw).unwrap();
    let n = (W * H) as usize;
    let img = DepthPlateImage { width: W, height: H, layers: 1, rgba: [0.18f32, 0.18, 0.18, 1.0].repeat(n), depth_mm: vec![10700.0; n] };
    let mut s = dof_frame(&rig, &dof_shot(&rig).unwrap(), &DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 }).unwrap();
    let range = plate_depth_range(&img);
    let reach = dof_edge_reach(&rig, &s, [W, H], range, [W, H]);
    let e = if short { (0.5 * reach) as u32 } else { dof_edge_extension(&rig, &s, [W, H], range, [W, H]) };
    s.cx += e as f64;
    s.cy += e as f64;
    let packed = depth_plate(&extend_plate(&img, e)).unwrap();
    let f32s = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    let plate = DofPlate { id: 101 + e as u64, width: packed.width, height: packed.height, layers: 1, rgba: f32s(&packed.rgba.0), inv_z: f32s(&packed.inv_z.0) };
    (r.render(gpu, &s, &plate, [W, H]).expect("render"), reach)
}

#[test]
fn a_barrel_distorting_lens_sees_the_extended_plate_to_the_border() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let (f, reach) = render_barrel(&mut r, &gpu, false);
    let (g, _) = render_barrel(&mut r, &gpu, true);
    let (worst, short) = (worst_stops(&f), worst_stops(&g));
    println!("the frame edge reaches {reach:.2} plate pixels past the plate; worst {worst:.4} stops with the extension, {short:.4} stops with half the reach");
    assert!(reach > 1.0, "{reach}");
    assert!(worst < 0.15, "{worst}");
    assert!(short > 1.0, "{short}");
}
