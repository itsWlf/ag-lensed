// The focus picker's depth sample (lensed_pack::plate::sample_depth, docs/schema/depthoffield.md, Focus picker): known pixels of small EXR layers written here, units and inverse depth, the layer order and coverage rule, the 3 by 3 median, and background depths.

use std::path::{Path, PathBuf};

use exr::prelude::*;
use lensed_core::WorkingSpace;
use lensed_pack::document::read_depth_input;
use lensed_pack::plate::sample_depth;
use serde_json::json;

const W: usize = 10;
const H: usize = 8;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-pack-depth-sample-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

// Writes an EXR of W by H pixels with gray R, G, B, an alpha from `alpha` when given, and a depth channel `depth_name` from `depth`, both functions of (x, y).
fn write_layer(path: &Path, alpha: Option<&dyn Fn(usize, usize) -> f32>, depth_name: &str, depth: &dyn Fn(usize, usize) -> f32) {
    let n = W * H;
    let channel = |name: &str, f: &dyn Fn(usize, usize) -> f32| AnyChannel::new(name, FlatSamples::F32((0..n).map(|i| f(i % W, i / W)).collect()));
    let gray = |_: usize, _: usize| 0.25f32;
    let mut list = vec![channel("R", &gray), channel("G", &gray), channel("B", &gray), channel(depth_name, depth)];
    if let Some(a) = alpha {
        list.push(channel("A", a));
    }
    let layer = Layer::new((W, H), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(list.into()));
    Image::from_layer(layer).write().to_file(path).unwrap();
}

// The fraction of the plate at the center of pixel (x, y).
fn at(x: usize, y: usize) -> (f64, f64) {
    ((x as f64 + 0.5) / W as f64, (y as f64 + 0.5) / H as f64)
}

fn read(spec: serde_json::Value) -> lensed_pack::DepthPlateImage {
    read_depth_input(&spec, Path::new("/"), None, WorkingSpace::Rec709).unwrap()
}

#[test]
fn a_pixel_reads_the_depth_of_its_layer_in_mm() {
    // Depth in meters rising by 0.1 m per column, so each pixel's depth names its column.
    let ramp = temp("ramp.exr");
    write_layer(&ramp, None, "Z", &|x, _| 1.0 + 0.1 * x as f32);
    let p = read(json!({ "layers": [{ "path": ramp.to_string_lossy() }], "depthUnit": "m" }));
    let (u, v) = at(4, 3);
    let s = sample_depth(&p, u, v, true).unwrap();
    assert_eq!((s.x, s.y, s.layer, s.samples), (4, 3, Some(0), 9));
    // The median of columns 3, 4, and 5 is column 4: 1.4 m, as float32.
    assert_eq!(s.depth_mm, (1.4f32 * 1000.0) as f64);
    // A corner pixel has 4 neighbors in the plate, and the lower middle of an even count is taken.
    let s = sample_depth(&p, 0.0, 0.0, true).unwrap();
    assert_eq!((s.x, s.y, s.samples), (0, 0, 4));
    assert_eq!(s.depth_mm, (1.0f32 * 1000.0) as f64);
    // The right and bottom edges belong to the last pixel.
    let s = sample_depth(&p, 1.0, 1.0, true).unwrap();
    assert_eq!((s.x, s.y), (W as u32 - 1, H as u32 - 1));
    assert!(sample_depth(&p, 1.01, 0.5, true).is_err());
    assert!(sample_depth(&p, f64::NAN, 0.5, true).is_err());
}

#[test]
fn units_and_inverse_depth_convert_to_mm() {
    let flat = temp("flat.exr");
    write_layer(&flat, None, "depth.Z", &|_, _| 4.0);
    let (u, v) = at(5, 4);
    for (unit, unit_mm) in [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", 25.4), ("ft", 304.8)] {
        let p = read(json!({ "layers": [{ "path": flat.to_string_lossy() }], "depthUnit": unit }));
        assert_eq!(sample_depth(&p, u, v, true).unwrap().depth_mm, (4.0f64 * unit_mm) as f32 as f64, "{unit}");
    }
    // 4 per meter inverse is 0.25 m.
    let p = read(json!({ "layers": [{ "path": flat.to_string_lossy() }], "depthUnit": "m", "depthInverse": true }));
    assert_eq!(sample_depth(&p, u, v, true).unwrap().depth_mm, 250.0);
    // A layer's own depth takes the place of the channel, and the inverse does not apply to it.
    let p = read(json!({ "layers": [{ "path": flat.to_string_lossy(), "depth": 2.5 }], "depthUnit": "m", "depthInverse": true }));
    assert_eq!(sample_depth(&p, u, v, true).unwrap().depth_mm, 2500.0);
}

#[test]
fn the_nearest_layer_with_coverage_answers() {
    // Near: covers columns 0 to 3 at 0.8 m; mid: covers rows 0 to 3 at 4 m; far: no alpha, 40 m everywhere.
    let near = temp("near.exr");
    let mid = temp("mid.exr");
    let far = temp("far.exr");
    write_layer(&near, Some(&|x, _| if x < 4 { 1.0 } else { 0.0 }), "Z", &|_, _| 0.8);
    write_layer(&mid, Some(&|_, y| if y < 4 { 0.5 } else { 0.0 }), "Z", &|_, _| 4.0);
    write_layer(&far, None, "Z", &|_, _| 40.0);
    let p = read(json!({ "layers": [{ "path": near.to_string_lossy() }, { "path": mid.to_string_lossy() }, { "path": far.to_string_lossy() }], "depthUnit": "m" }));
    let pick = |x, y| {
        let (u, v) = at(x, y);
        sample_depth(&p, u, v, true).unwrap()
    };
    assert_eq!((pick(1, 1).layer, pick(1, 1).depth_mm), (Some(0), 800.0));
    assert_eq!((pick(7, 1).layer, pick(7, 1).depth_mm), (Some(1), 4000.0));
    assert_eq!((pick(7, 6).layer, pick(7, 6).depth_mm), (Some(2), 40000.0));
    // At the near layer's edge only its covered neighbors count: column 3 has columns 2 and 3 covered, so no far depth leaks in.
    let edge = pick(3, 6);
    assert_eq!((edge.layer, edge.depth_mm, edge.samples), (Some(0), 800.0, 6));
    // Without the coverage rule the first layer answers everywhere.
    let (u, v) = at(7, 6);
    assert_eq!(sample_depth(&p, u, v, false).unwrap().layer, Some(0));
}

#[test]
fn a_pixel_no_layer_covers_has_no_depth() {
    let near = temp("hole.exr");
    write_layer(&near, Some(&|x, _| if x < 4 { 1.0 } else { 0.0 }), "Z", &|_, _| 2.0);
    let p = read(json!({ "layers": [{ "path": near.to_string_lossy() }], "depthUnit": "m" }));
    let (u, v) = at(8, 2);
    let s = sample_depth(&p, u, v, true).unwrap();
    assert_eq!((s.layer, s.samples), (None, 0));
    assert!(s.depth_mm.is_infinite());
}

#[test]
fn background_depths_lie_at_infinity_by_majority() {
    // Sky at 1e10 m, as Blender writes it, in columns 5 and up; NaN in column 2; a 2 m wall elsewhere.
    let sky = temp("sky.exr");
    write_layer(&sky, None, "Z", &|x, _| if x >= 5 { 1e10 } else if x == 2 { f32::NAN } else { 2.0 });
    let p = read(json!({ "layers": [{ "path": sky.to_string_lossy() }], "depthUnit": "m" }));
    let pick = |x, y| {
        let (u, v) = at(x, y);
        sample_depth(&p, u, v, true).unwrap().depth_mm
    };
    // The sky is finite and far: the route reports it, and the page reads it as infinity (FOCUS_INFINITY_MM in core/focuspick.js).
    assert_eq!(pick(8, 4), (1e10f32 * 1000.0) as f64);
    // Beside the wall, three of nine samples are sky: the median stays on the wall.
    assert_eq!(pick(4, 4), 2000.0);
    // A NaN depth lies at infinity: on the NaN column and beside it, six of nine samples are wall.
    assert_eq!(pick(2, 4), 2000.0);
    assert_eq!(pick(1, 4), 2000.0);
}
