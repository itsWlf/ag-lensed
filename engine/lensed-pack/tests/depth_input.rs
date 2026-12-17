// Depth plate input (docs/SCENE.md inputs.depth): EXR layers with RGBA and a depth channel, written here and read back with lensed_pack::plate::read_depth_plate and a scene document.

use std::path::{Path, PathBuf};

use exr::prelude::*;
use lensed_core::WorkingSpace;
use lensed_pack::document::scene_input;
use lensed_pack::plate::{fill_edge_depth, flatten_depth_plate, read_depth_plate, DepthLayerFile, DepthPlateOptions};
use lensed_pack::DepthPlateImage;
use serde_json::json;

const W: usize = 8;
const H: usize = 6;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-pack-depth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

// Writes an EXR of W by H pixels with R, G, B, an optional A, and a depth channel named `depth_name`, from per pixel functions of the pixel index.
fn write_layer(path: &Path, rgba: impl Fn(usize) -> [f32; 4], alpha: bool, depth_name: &str, depth: impl Fn(usize) -> f32) {
    let n = W * H;
    let channel = |name: &str, f: &dyn Fn(usize) -> f32| AnyChannel::new(name, FlatSamples::F32((0..n).map(f).collect()));
    let mut list = vec![channel("R", &|i| rgba(i)[0]), channel("G", &|i| rgba(i)[1]), channel("B", &|i| rgba(i)[2]), channel(depth_name, &depth)];
    if alpha {
        list.push(channel("A", &|i| rgba(i)[3]));
    }
    let layer = Layer::new((W, H), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(list.into()));
    Image::from_layer(layer).write().to_file(path).unwrap();
}

#[test]
fn layers_read_with_units_inverse_alpha_and_edge_fill() {
    // The near layer: a square of light and coverage at 2 m in its middle, its left column of coverage without depth, and nothing elsewhere.
    let near = temp("near.exr");
    let inside = |i: usize| (2..6).contains(&(i % W)) && (1..5).contains(&(i / W));
    let edge = |i: usize| i % W == 1 && (1..5).contains(&(i / W));
    write_layer(
        &near,
        |i| if inside(i) { [0.5, 0.25, 0.125, 1.0] } else if edge(i) { [0.1, 0.1, 0.1, 0.5] } else { [0.0; 4] },
        true,
        "Z",
        |i| if inside(i) { 2.0 } else { 0.0 },
    );
    // The far layer: no alpha (so alpha 1), gray, its depth in depth.Z as 1 / depth in 1 / m, 0 (infinity) on its top row.
    let far = temp("far.exr");
    write_layer(&far, |_| [0.2, 0.2, 0.2, 1.0], false, "depth.Z", |i| if i / W == 0 { 0.0 } else { 0.1 });

    let files = [DepthLayerFile { path: near.clone(), layer: None, depth_channel: None, depth: None }, DepthLayerFile { path: far.clone(), layer: None, depth_channel: Some("depth.Z".into()), depth: None }];
    // The near layer's Z is in meters; the far layer's inverse depth is read with the inverse switch in a second read below.
    let p = read_depth_plate(&files[..1], &DepthPlateOptions::default(), WorkingSpace::Rec709).unwrap();
    assert_eq!((p.width, p.height, p.layers), (W as u32, H as u32, 1));
    let i = 2 * W + 3;
    assert_eq!(&p.rgba[4 * i..4 * i + 4], &[0.5, 0.25, 0.125, 1.0]);
    assert_eq!(p.depth_mm[i], 2000.0);
    // A single layer is the last one, whose pixels without depth lie at infinity.
    assert!(p.depth_mm[2 * W + 1].is_infinite());

    let inverse = DepthPlateOptions { colorspace: None, unit_mm: 1000.0, inverse: true, ..Default::default() };
    let both = read_depth_plate(&[files[0].clone(), DepthLayerFile { path: far.clone(), layer: None, depth_channel: None, depth: None }], &inverse, WorkingSpace::Rec709).unwrap();
    assert_eq!(both.layers, 2);
    let plane = W * H;
    // The near layer's 2 read as an inverse depth is 0.5 m.
    assert_eq!(both.depth_mm[i], 500.0);
    // Its edge column of coverage without depth takes the depth of its neighbor in the square.
    assert_eq!(both.depth_mm[2 * W + 1], 500.0);
    // Pixels with neither light nor coverage keep no depth.
    assert!(both.depth_mm[0].is_infinite());
    // The far layer, found through depth.Z, has alpha 1 and 10 m, and infinity where its inverse depth is 0.
    assert_eq!(both.rgba[4 * (plane + i) + 3], 1.0);
    assert!((both.depth_mm[plane + i] - 10000.0).abs() < 0.01);
    assert!(both.depth_mm[plane + 1].is_infinite());

    // Composited front over back: the square is the near layer's light, the half covered edge half of the far gray behind it.
    let flat = flatten_depth_plate(&both);
    assert_eq!(flat.data[3 * i], 0.5);
    assert!((flat.data[3 * (2 * W + 1)] - (0.1 + 0.5 * 0.2)).abs() < 1e-6);
    assert!((flat.data[0] - 0.2).abs() < 1e-6);

    // Layers of different sizes are refused, and so is a layer with no depth channel.
    let bad = temp("nodepth.exr");
    write_layer(&bad, |_| [0.0; 4], true, "Y", |_| 0.0);
    let err = read_depth_plate(&[DepthLayerFile { path: bad, layer: None, depth_channel: None, depth: None }], &DepthPlateOptions::default(), WorkingSpace::Rec709).unwrap_err();
    assert!(err.to_string().contains("no depth channel"), "{err}");
}

#[test]
fn a_layer_with_a_depth_of_its_own_needs_no_depth_channel() {
    // An EXR with RGB and no depth channel, as a 2D plate is.
    let flat = temp("flat2d.exr");
    write_layer(&flat, |i| [i as f32, 0.5, 0.25, 1.0], false, "Y", |_| 0.0);
    // The depth is in the plate's unit and is never read as an inverse.
    let inverse_cm = DepthPlateOptions { colorspace: None, unit_mm: 10.0, inverse: true, ..Default::default() };
    let p = read_depth_plate(&[DepthLayerFile { path: flat.clone(), layer: None, depth_channel: None, depth: Some(250.0) }], &inverse_cm, WorkingSpace::Rec709).unwrap();
    assert!(p.depth_mm.iter().all(|&d| d == 2500.0));
    assert_eq!(&p.rgba[4 * 5..4 * 6], &[5.0, 0.5, 0.25, 1.0]);
    // A depth that is not a number > 0 is refused.
    let err = read_depth_plate(&[DepthLayerFile { path: flat.clone(), layer: None, depth_channel: None, depth: Some(0.0) }], &inverse_cm, WorkingSpace::Rec709).unwrap_err();
    assert!(err.to_string().contains("must be a number > 0"), "{err}");
    // Through a scene document: inputs.depth.layers[].depth in depthUnit.
    let doc = json!({
        "lensed": 1,
        "kind": "scene",
        "rig": { "path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lenses/dgauss.50mm.json").to_string_lossy() },
        "inputs": { "depth": { "layers": [{ "path": "flat2d.exr", "depth": 30 }], "depthUnit": "m" } },
        "emitters": { "mode": "manual", "manual": [] },
    });
    let input = scene_input(&doc, flat.parent().unwrap(), None).unwrap();
    assert!(input.depth_plate.as_ref().expect("a depth plate").depth_mm.iter().all(|&d| d == 30000.0));
}

#[test]
fn edge_fill_takes_the_nearest_neighbor_depth() {
    let mut p = DepthPlateImage { width: 3, height: 1, layers: 2, rgba: vec![0.0; 24], depth_mm: vec![f32::INFINITY; 6] };
    // Layer 0: pixel 0 at 1 m and 4 m to its right, the middle pixel covered without depth; layer 1 is left alone.
    p.depth_mm[0] = 1000.0;
    p.depth_mm[2] = 4000.0;
    p.rgba[7] = 0.5;
    p.rgba[19] = 1.0;
    fill_edge_depth(&mut p);
    assert_eq!(p.depth_mm[1], 1000.0);
    assert!(p.depth_mm[4].is_infinite());
}

#[test]
fn a_scene_with_depth_layers_only_takes_them_as_its_plate() {
    let near = temp("scene_near.0007.exr");
    write_layer(&near, |i| if i % 2 == 0 { [1.0, 1.0, 1.0, 1.0] } else { [0.0; 4] }, true, "Z", |_| 3.0);
    let dir = near.parent().unwrap().to_path_buf();
    let doc = json!({
        "lensed": 1,
        "kind": "scene",
        "rig": { "path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lenses/dgauss.50mm.json").to_string_lossy() },
        "inputs": { "depth": { "layers": [{ "path": "scene_near.%04d.exr" }], "depthUnit": "cm" } },
        "emitters": { "mode": "manual", "manual": [] },
        "frame": 7,
    });
    let input = scene_input(&doc, &dir, None).unwrap();
    let d = input.depth_plate.as_ref().expect("a depth plate");
    assert_eq!((d.width, d.layers), (W as u32, 1));
    assert_eq!(d.depth_mm[0], 30.0);
    let plate = input.plate.as_ref().expect("the layers as the plate");
    assert_eq!(&plate.data[..6], &[1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    // A frame outside first to last is an error.
    let mut late = doc.clone();
    late["inputs"]["depth"]["last"] = json!(5);
    assert!(scene_input(&late, &dir, None).unwrap_err().to_string().contains("outside"));
}

#[test]
fn layers_with_other_channels_and_parts_read_only_theirs() {
    let n = W * H;
    let plane = |k: usize| -> Vec<f32> { (0..n).map(|i| (i * 7 + k * 13) as f32 * 0.01).collect() };
    let f32s = |name: &str, v: Vec<f32>| AnyChannel::new(name, FlatSamples::F32(v));
    let z: Vec<f32> = (0..n).map(|i| 1.0 + i as f32 * 0.1).collect();
    // RGBA and Z with twenty other RGB layers in one part, one of them in half floats and one in uint.
    let mut list = vec![f32s("R", plane(0)), f32s("G", plane(1)), f32s("B", plane(2)), f32s("A", vec![1.0; n]), f32s("Z", z.clone())];
    for k in 0..20 {
        for (j, c) in ["R", "G", "B"].into_iter().enumerate() {
            let name = format!("aov{k}.{c}");
            let v = plane(3 + 3 * k + j);
            list.push(match k {
                0 => AnyChannel::new(name.as_str(), FlatSamples::F16(v.iter().map(|x| f16::from_f32(*x)).collect())),
                1 => AnyChannel::new(name.as_str(), FlatSamples::U32(v.iter().map(|x| *x as u32).collect())),
                _ => f32s(&name, v),
            });
        }
    }
    let one = temp("aovs.exr");
    Image::from_layer(Layer::new((W, H), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(list.into()))).write().to_file(&one).unwrap();
    // The same values with RGBA in part "rgba", the depth in part "depth" after an AOV part.
    let part = |name: &str, channels: Vec<AnyChannel<FlatSamples>>| Layer::new((W, H), LayerAttributes::named(name), Encoding::FAST_LOSSLESS, AnyChannels::sort(channels.into()));
    let parts = vec![
        part("rgba", vec![f32s("R", plane(0)), f32s("G", plane(1)), f32s("B", plane(2)), f32s("A", vec![1.0; n])]),
        part("aov", vec![f32s("aov.R", plane(9)), f32s("aov.G", plane(10)), f32s("aov.B", plane(11))]),
        part("depth", vec![f32s("Z", z.clone())]),
    ];
    let multi = temp("aovs_multipart.exr");
    Image::from_layers(ImageAttributes::new(IntegerBounds::from_dimensions((W, H))), parts).write().to_file(&multi).unwrap();
    for path in [one, multi] {
        let p = read_depth_plate(&[DepthLayerFile { path: path.clone(), layer: None, depth_channel: None, depth: None }], &DepthPlateOptions::default(), WorkingSpace::Rec709).unwrap();
        for (i, &zi) in z.iter().enumerate() {
            assert_eq!(&p.rgba[4 * i..4 * i + 4], &[plane(0)[i], plane(1)[i], plane(2)[i], 1.0], "{} pixel {i}", path.display());
            assert_eq!(p.depth_mm[i], (zi as f64 * 1000.0) as f32, "{} pixel {i}", path.display());
        }
        let rgb = lensed_pack::plate::read_plate(&path, &Default::default(), WorkingSpace::Rec709).unwrap();
        assert!((0..n).all(|i| rgb.image.data[3 * i..3 * i + 3] == [plane(0)[i], plane(1)[i], plane(2)[i]]), "{}", path.display());
    }
}
