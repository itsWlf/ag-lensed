// depthOfField.useDepth off (docs/schema/depthoffield.md, Flat plate): the plate packed by pack_scene and drawn by the CPU reference of the depth of field stage (lensed_pack::stages::dof_reference).
// A plate whose depth channel varies from 0.4 m to 40 m, with useDepth off, gives the same frame as the same plate with every depth at depthOfField.flatDepthMm and useDepth on.
// Creates no GPU device.

use std::path::PathBuf;
use std::sync::Arc;

use lensed_pack::stages::dof_reference::{reference_frame, RefPlate};
use lensed_pack::{pack_scene, DepthPlateImage, SceneInput};

const W: u32 = 48;
const H: u32 = 27;
const GRID: usize = 16;

// The Double Gauss at f/2 focused at 1 m, three wavelengths, the frame and the plate W by H pixels.
fn rig(use_depth: bool, flat_mm: f64) -> lensed_core::Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(W as f64 / 20.0);
    raw["sensor"]["height"] = serde_json::json!(H as f64 / 20.0);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1000.0);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": "full", "pupilSamples": GRID, "exactThreshold": 1e-6, "exactBlurPx": 0, "useDepth": use_depth, "flatDepthMm": flat_mm });
    lensed_core::Rig::from_value(&raw).expect("rig")
}

// One layer of stripes and a few bright pixels; the depth is `depth(x, y)` in mm.
fn plate(depth: impl Fn(usize, usize) -> f32) -> DepthPlateImage {
    let (w, h) = (W as usize, H as usize);
    let mut rgba = vec![0.0f32; 4 * w * h];
    let mut depth_mm = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let bright = (x % 13 == 6) && (y % 9 == 4);
            let c = if bright { [8.0, 6.0, 4.0] } else if (x / 4) % 2 == 0 { [0.3, 0.2, 0.1] } else { [0.05, 0.1, 0.2] };
            rgba[4 * i..4 * i + 4].copy_from_slice(&[c[0], c[1], c[2], 1.0]);
            depth_mm[i] = depth(x, y);
        }
    }
    DepthPlateImage { width: W, height: H, layers: 1, rgba, depth_mm }
}

// A depth from 0.4 m to 40 m across the plate, with alternate columns a factor of 10 apart.
fn varying(x: usize, y: usize) -> f32 {
    let t = (x + y) as f32 / (W + H) as f32;
    let z = 400.0 * 100.0f32.powf(t);
    if x.is_multiple_of(2) { z } else { (z * 10.0).min(40000.0) }
}

// The frame of the CPU reference of the plate packed with the rig.
fn frame(rig: &lensed_core::Rig, p: DepthPlateImage) -> Vec<f32> {
    let input = SceneInput { rig: rig.clone(), emitters: vec![], plate: None, depth_plate: Some(Arc::new(p)), frame: 0, source: serde_json::Value::Null, options: Default::default(), images: Default::default() };
    let packed = pack_scene(&input).expect("pack");
    let section = packed.stages.depth_of_field.as_ref().expect("the depth of field section");
    let dp = packed.depth_plate.as_ref().expect("the depth plate");
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let (rgba, inv_z) = (f32s(&dp.rgba.0), f32s(&dp.inv_z.0));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let rp = RefPlate { width: dp.width as usize, height: dp.height as usize, layers: dp.layers as usize, rgba: &rgba, inv_z: &inv_z };
    reference_frame(rig, section, &rp, GRID, threads).expect("reference")
}

fn largest_difference(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

#[test]
fn use_depth_off_images_the_plate_at_the_flat_depth() {
    let flat_off = frame(&rig(false, 3000.0), plate(varying));
    let constant_on = frame(&rig(true, 3000.0), plate(|_, _| 3000.0));
    assert!(flat_off.iter().all(|v| v.is_finite()) && flat_off.iter().any(|&v| v > 0.0), "a frame with light");
    assert_eq!(flat_off, constant_on, "useDepth off equals the plate at a constant depth of flatDepthMm");
    let varying_on = frame(&rig(true, 3000.0), plate(varying));
    let d = largest_difference(&varying_on, &flat_off);
    println!("useDepth on against off: largest difference {d}");
    assert!(d > 0.01, "useDepth on reads the depth channel: largest difference {d}");
    let moved = frame(&rig(false, 1200.0), plate(varying));
    let d = largest_difference(&moved, &flat_off);
    println!("flatDepthMm 1200 against 3000: largest difference {d}");
    assert!(d > 0.01, "a flatDepthMm edit changes the frame: largest difference {d}");
}
