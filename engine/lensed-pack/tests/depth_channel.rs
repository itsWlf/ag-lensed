// The depth channel rule (docs/SCENE.md, Depth channel): lensed_pack::plate::find_depth_channel against the cases of tests/fixtures/depth_channels.json, which the sidecar and the page run as well.
// A depth plate read through read_depth_plate finds the depth of a Blender multilayer file by the same rule.

use std::path::PathBuf;

use exr::prelude::*;
use lensed_core::WorkingSpace;
use lensed_pack::plate::{find_depth_channel, read_depth_plate, DepthLayerFile, DepthPlateOptions};
use serde_json::Value;

fn cases() -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/depth_channels.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    doc["cases"].as_array().unwrap().clone()
}

#[test]
fn the_rule_finds_the_depth_channel_of_every_case() {
    let all = cases();
    assert!(all.len() >= 20);
    for case in all {
        let name = case["name"].as_str().unwrap();
        let parts: Vec<Vec<String>> = case["parts"].as_array().unwrap().iter().map(|p| p.as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect()).collect();
        let got = find_depth_channel(&parts, case["prefix"].as_str().unwrap(), case["named"].as_str());
        let want = case["expect"].as_array().map(|e| (e[0].as_u64().unwrap() as usize, e[1].as_str().unwrap().to_string()));
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn a_blender_multilayer_file_reads_its_view_layer_depth() {
    let (w, h) = (4usize, 3usize);
    let path = std::env::temp_dir().join(format!("lensed-pack-depth-channel-{}.exr", std::process::id()));
    let n = w * h;
    let channel = |name: &str, v: f32| AnyChannel::new(name, FlatSamples::F32(vec![v; n]));
    let channels = vec![
        channel("ViewLayer.Combined.R", 0.5),
        channel("ViewLayer.Combined.G", 0.5),
        channel("ViewLayer.Combined.B", 0.5),
        channel("ViewLayer.Combined.A", 1.0),
        channel("ViewLayer.Depth.Z", 3.0),
        channel("ViewLayer.Mist.Z", 0.25),
        channel("ViewLayer.Position.Z", 9.0),
    ];
    Image::from_layer(Layer::new((w, h), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(channels.into()))).write().to_file(&path).unwrap();
    let file = DepthLayerFile { path: path.clone(), layer: None, depth_channel: None, depth: None };
    let plate = read_depth_plate(&[file], &DepthPlateOptions::default(), WorkingSpace::default()).unwrap();
    assert!(plate.depth_mm.iter().all(|&d| (d - 3000.0).abs() < 1e-3), "{:?}", &plate.depth_mm[..3]);
    // Without a depth layer the error names the rule.
    let flat = std::env::temp_dir().join(format!("lensed-pack-depth-channel-none-{}.exr", std::process::id()));
    let channels = vec![channel("ViewLayer.Combined.R", 0.5), channel("ViewLayer.Combined.G", 0.5), channel("ViewLayer.Combined.B", 0.5), channel("ViewLayer.Position.Z", 9.0)];
    Image::from_layer(Layer::new((w, h), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(channels.into()))).write().to_file(&flat).unwrap();
    let file = DepthLayerFile { path: flat.clone(), layer: None, depth_channel: None, depth: None };
    let err = read_depth_plate(&[file], &DepthPlateOptions::default(), WorkingSpace::default()).unwrap_err().to_string();
    assert!(err.contains("no depth channel (looked for ViewLayer.Combined.Z, Z, depth.Z, depth, or a depth layer such as Depth.Z)"), "{err}");
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(flat);
}
