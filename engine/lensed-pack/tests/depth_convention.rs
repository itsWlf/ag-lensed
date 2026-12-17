// Depth from (docs/SCENE.md, Depth from): lensed_pack::plate::depth_reading, the conversion, the statistics, the old scene rule, and the channel of a convention, against tests/fixtures/depth_conventions.json, which the sidecar and the page run as well.
// Depth plates written here read through read_depth_plate and a scene document with the reading Auto resolves.

use std::path::{Path, PathBuf};

use exr::prelude::*;
use lensed_core::WorkingSpace;
use lensed_pack::document::{depth_files, depth_from};
use lensed_pack::plate::{
    depth_layer_evidence, depth_reading, depth_stats, depth_unit_mm, find_layer_channel, read_depth_plate, DepthEncoding, DepthLayerFile, DepthPlateOptions, DepthReading, DepthStats, DEPTH_CONVENTIONS,
};
use serde_json::{json, Value};

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/depth_conventions.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn number(v: &Value) -> f64 {
    match v.as_str() {
        Some("inf") => f64::INFINITY,
        Some("-inf") => f64::NEG_INFINITY,
        Some("nan") => f64::NAN,
        _ => v.as_f64().unwrap(),
    }
}

fn encoding(name: &str) -> DepthEncoding {
    match name {
        "distance" => DepthEncoding::Distance,
        "inverse" => DepthEncoding::Inverse,
        "normalized" => DepthEncoding::Normalized,
        other => panic!("unknown encoding {other}"),
    }
}

// The options of a fixture's settings, absent fields at their defaults.
fn options(s: &Value) -> DepthPlateOptions {
    DepthPlateOptions {
        colorspace: None,
        unit_mm: depth_unit_mm(s["unit"].as_str().unwrap_or("m")).unwrap(),
        inverse: s["inverse"].as_bool().unwrap_or(false),
        from: s["from"].as_str().unwrap_or("auto").to_string(),
        normalized: s["normalized"].as_bool().unwrap_or(false),
        near: s["near"].as_f64(),
        far: s["far"].as_f64(),
        white_near: s["whiteNear"].as_bool().unwrap_or(false),
    }
}

#[test]
fn every_reading_case_resolves_as_the_fixture_says() {
    let doc = fixture();
    let cases = doc["readings"].as_array().unwrap();
    assert!(cases.len() >= 20);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let attributes: Vec<(String, String)> = case["attributes"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())).collect();
        let stats = case["stats"].as_object().map(|s| DepthStats { finite: s["finite"].as_u64().unwrap(), min: number(&s["min"]), max: number(&s["max"]) });
        let r = depth_reading(&options(&case["settings"]), &attributes, case["channel"].as_str(), stats.as_ref());
        let want = &case["expect"];
        assert_eq!(r.convention, want["convention"].as_str(), "{name}: convention");
        assert_eq!(r.encoding, encoding(want["encoding"].as_str().unwrap()), "{name}: encoding");
        assert_eq!(r.white_near, want["whiteNear"].as_bool().unwrap(), "{name}: whiteNear");
        assert_eq!(r.unit_mm, depth_unit_mm(want["unit"].as_str().unwrap()).unwrap(), "{name}: unit");
        assert_eq!(r.confident, want["confident"].as_bool().unwrap(), "{name}: confident");
        assert_eq!(r.ready(), want["ready"].as_bool().unwrap(), "{name}: ready");
        assert_eq!(r.readout, want["readout"].as_str().unwrap(), "{name}: readout");
    }
}

#[test]
fn every_conversion_case_gives_the_fixture_depths() {
    for case in fixture()["conversions"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let g = &case["reading"];
        let r = DepthReading {
            convention: None,
            encoding: encoding(g["encoding"].as_str().unwrap()),
            white_near: g["whiteNear"].as_bool().unwrap_or(false),
            unit_mm: depth_unit_mm(g["unit"].as_str().unwrap()).unwrap(),
            near: g["near"].as_f64(),
            far: g["far"].as_f64(),
            confident: true,
            readout: String::new(),
        };
        for (v, want) in case["values"].as_array().unwrap().iter().zip(case["expect"].as_array().unwrap()) {
            let got = r.depth_mm(number(v));
            match want.as_f64() {
                Some(w) => assert!((got - w).abs() <= 1e-9 * w.abs(), "{name}: {v} gave {got}, want {w}"),
                None => assert!(got == f64::INFINITY, "{name}: {v} gave {got}, want infinity"),
            }
        }
    }
}

#[test]
fn every_stats_case_summarizes_the_finite_values() {
    for case in fixture()["stats"].as_array().unwrap() {
        let values: Vec<f32> = case["values"].as_array().unwrap().iter().map(|v| number(v) as f32).collect();
        let want = case["expect"].as_object().map(|s| DepthStats { finite: s["finite"].as_u64().unwrap(), min: number(&s["min"]), max: number(&s["max"]) });
        assert_eq!(depth_stats(values), want, "{}", case["name"]);
    }
}

#[test]
fn the_old_scene_rule_picks_custom_for_any_explicit_reading() {
    for case in fixture()["from"].as_array().unwrap() {
        assert_eq!(depth_from(&case["depth"]), case["expect"].as_str().unwrap(), "{}", case["name"]);
    }
}

#[test]
fn a_convention_looks_for_its_channels_first() {
    for case in fixture()["channels"].as_array().unwrap() {
        let parts: Vec<Vec<String>> = case["parts"].as_array().unwrap().iter().map(|p| p.as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect()).collect();
        let got = find_layer_channel(&parts, case["prefix"].as_str().unwrap(), case["named"].as_str(), case["from"].as_str().unwrap());
        let want = case["expect"].as_array().map(|e| (e[0].as_u64().unwrap() as usize, e[1].as_str().unwrap().to_string()));
        assert_eq!(got, want, "{}", case["name"]);
    }
}

#[test]
fn the_convention_ids_are_those_the_scene_schema_accepts() {
    let ids: Vec<&str> = DEPTH_CONVENTIONS.iter().map(|c| c.id).collect();
    let mut want = vec!["auto"];
    want.extend(&ids);
    want.push("custom");
    assert_eq!(lensed_core::scene::DEPTH_FROM, &want[..]);
}

const W: usize = 4;
const H: usize = 3;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-pack-depth-convention-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

// Writes an EXR of gray R, G, B and one depth channel at `depth`, with the header attributes given as text.
fn write(path: &Path, depth_name: &str, depth: f32, software: Option<&str>, other: &[(&str, &str)]) {
    let n = W * H;
    let channel = |name: &str, v: f32| AnyChannel::new(name, FlatSamples::F32(vec![v; n]));
    let list = vec![channel("R", 0.5), channel("G", 0.5), channel("B", 0.5), channel(depth_name, depth)];
    let mut attributes = LayerAttributes { software_name: software.map(Text::from), ..Default::default() };
    for (k, v) in other {
        attributes.other.insert(Text::from(*k), exr::meta::attribute::AttributeValue::Text(Text::from(*v)));
    }
    Image::from_layer(Layer::new((W, H), attributes, Encoding::FAST_LOSSLESS, AnyChannels::sort(list.into()))).write().to_file(path).unwrap();
}

fn depth_of(path: &Path, depth: &Value) -> std::result::Result<f32, String> {
    let spec = json!({ "layers": [{ "path": path.to_string_lossy() }] });
    let mut spec = spec;
    for (k, v) in depth.as_object().unwrap() {
        spec[k] = v.clone();
    }
    let (files, options) = depth_files(&spec, Path::new("/"), None).map_err(|e| e.to_string())?;
    let p = read_depth_plate(&files, &options, WorkingSpace::Rec709).map_err(|e| e.to_string())?;
    Ok(p.depth_mm[0])
}

#[test]
fn files_read_with_the_reading_auto_resolves() {
    let blender = temp("blender.exr");
    write(&blender, "Depth.Z", 4.0, Some("Blender 5.2.3 LTS"), &[]);
    let unreal = temp("unreal.exr");
    write(&unreal, "FinalImageMovieRenderQueue_WorldDepth.R", 250.0, None, &[("unreal/camera/FinalImage/focalDistance", "")]);
    let vray = temp("vray.exr");
    write(&vray, "VRayZDepth.R", 0.5, None, &[]);
    // Blender in meters, Unreal in centimeters, whatever the depth unit; an old scene in cm reads as before.
    assert_eq!(depth_of(&blender, &json!({ "depthFrom": "auto", "depthUnit": "ft" })), Ok(4000.0));
    assert_eq!(depth_of(&unreal, &json!({})), Ok(2500.0));
    assert_eq!(depth_of(&unreal, &json!({ "depthUnit": "m", "depthInverse": false })), Ok(2500.0));
    assert_eq!(depth_of(&unreal, &json!({ "depthUnit": "mm" })), Ok(250.0));
    // V-Ray's normalized depth reads nothing until near and far are set.
    let err = depth_of(&vray, &json!({})).unwrap_err();
    assert!(err.ends_with("vray.exr: Auto: V-Ray, normalized: enter near and far"), "{err}");
    assert_eq!(depth_of(&vray, &json!({ "depthNear": 1, "depthFar": 9 })), Ok(5000.0));
    // Custom reads the switches as given.
    assert_eq!(depth_of(&vray, &json!({ "depthFrom": "custom", "depthNormalized": true, "depthWhiteNear": true, "depthNear": 1, "depthFar": 9, "depthUnit": "cm" })), Ok(50.0));
    assert_eq!(depth_of(&blender, &json!({ "depthFrom": "custom", "depthInverse": true })), Ok(250.0));
    assert_eq!(depth_of(&blender, &json!({ "depthFrom": "nuke", "depthUnit": "cm" })), Ok(2.5));
    // The evidence the readout resolves from.
    let (files, options) = depth_files(&json!({ "layers": [{ "path": unreal.to_string_lossy() }] }), Path::new("/"), None).unwrap();
    let e = depth_layer_evidence(&files[0], &options).unwrap();
    assert_eq!(e.channel.as_deref(), Some("FinalImageMovieRenderQueue_WorldDepth.R"));
    assert_eq!(e.stats, Some(DepthStats { finite: (W * H) as u64, min: 250.0, max: 250.0 }));
    assert!(e.attributes.iter().any(|(n, _)| n == "unreal/camera/FinalImage/focalDistance"));
    let e = depth_layer_evidence(&DepthLayerFile { path: blender.clone(), layer: None, depth_channel: None, depth: None }, &DepthPlateOptions::default()).unwrap();
    assert!(e.attributes.contains(&("software".to_string(), "Blender 5.2.3 LTS".to_string())), "{:?}", e.attributes);
    let e = depth_layer_evidence(&DepthLayerFile { path: blender.clone(), layer: None, depth_channel: None, depth: Some(3.0) }, &DepthPlateOptions::default()).unwrap();
    assert_eq!((e.channel, e.stats), (None, None));
    for p in [blender, unreal, vray] {
        let _ = std::fs::remove_file(p);
    }
}
