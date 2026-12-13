// The EXR files of lensed render and of the Render dialog, written from one small layer set and read back: the channels, the sample types, and the header attributes of each.
// No test makes a GPU device; the layer set is built by hand.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use exr::meta::attribute::{AttributeValue, SampleType};
use exr::prelude::*;
use lensed_gpu::LayerSet;
use lensed_session::exr_out::{write_layers, LayerFile, Upsample};
use lensed_session::output::{frame_attributes, layer_stats, out_layers, write_export_pair, BlackLayers, FrameAttributes};
use serde_json::json;

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-session-exr-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn wave(w: u32, h: u32, k: f32, low: f32) -> Option<Vec<f32>> {
    Some((0..w * h * 3).map(|i| ((i as f32 * k).sin() * 3.0).max(low)).collect())
}

fn layer(key: &str, id: Option<&str>, w: u32, h: u32, data: Option<Vec<f32>>, half: bool) -> lensed_gpu::Layer {
    let empty = data.as_ref().is_none_or(|d| d.iter().all(|v| v.to_bits() == 0));
    lensed_gpu::Layer { key: key.into(), id: id.map(String::from), width: w, height: h, data, empty, half }
}

// A 16 by 12 set with ghost resolution layers at 8 by 6: a black starburst, a black plate, a ghost that drew, a black ghost, and a ghost without data.
fn layer_set(half: bool) -> LayerSet {
    let zeros = |w: u32, h: u32| Some(vec![0f32; (w * h * 3) as usize]);
    LayerSet {
        width: 16,
        height: 12,
        ghost_width: 8,
        ghost_height: 6,
        half,
        layers: vec![
            layer("beauty", None, 16, 12, wave(16, 12, 0.37, 0.0), half),
            layer("primary", None, 16, 12, wave(16, 12, 0.11, 0.0), half),
            layer("ghosts", None, 8, 6, wave(8, 6, 0.53, 0.0), half),
            layer("starburst", None, 16, 12, zeros(16, 12), half),
            layer("plate", None, 16, 12, zeros(16, 12), half),
            layer("noise", None, 16, 12, wave(16, 12, 0.71, -1.0), half),
            layer("ghost", Some("s-9"), 8, 6, wave(8, 6, 0.29, 0.0), half),
            layer("ghost", Some("6-10"), 8, 6, zeros(8, 6), half),
            layer("ghost", Some("2-4"), 8, 6, None, half),
        ],
        passes: 1,
        encode_ms: 0.0,
        gpu_ms: 0.0,
    }
}

// What a header holds: the size, the compression, each channel's sample type, and each lensed attribute as text with its type.
#[derive(Debug, PartialEq)]
struct Header {
    size: (usize, usize),
    compression: String,
    channels: Vec<(String, &'static str)>,
    attributes: BTreeMap<String, String>,
}

fn header(path: &Path) -> Header {
    let meta = MetaData::read_from_file(path, false).unwrap();
    assert_eq!(meta.headers.len(), 1, "one part");
    let h = &meta.headers[0];
    let channels = h
        .channels
        .list
        .iter()
        .map(|c| {
            let kind = match c.sample_type {
                SampleType::F16 => "half",
                SampleType::F32 => "float",
                SampleType::U32 => "uint",
            };
            (c.name.to_string(), kind)
        })
        .collect();
    let attributes = h
        .own_attributes
        .other
        .iter()
        .filter(|(k, _)| k.to_string().starts_with("lensed:"))
        .map(|(k, v)| {
            let value = match v {
                AttributeValue::Text(t) => format!("text {}", String::from_utf8_lossy(t.as_slice())),
                AttributeValue::I32(i) => format!("int {i}"),
                AttributeValue::F32(f) => format!("float {f}"),
                other => format!("other {other:?}"),
            };
            (k.to_string(), value)
        })
        .collect();
    Header { size: (h.layer_size.0, h.layer_size.1), compression: format!("{:?}", h.compression), channels, attributes }
}

fn rgb(names: &[&str], kind: &'static str) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> =
        names.iter().flat_map(|n| ["B", "G", "R"].map(|c| (if n.is_empty() { c.to_string() } else { format!("{n}.{c}") }, kind))).collect();
    out.sort();
    out
}

fn attributes(list: &[(&str, &str)]) -> BTreeMap<String, String> {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

// The first channel of a file as float32.
fn first_channel(path: &Path) -> Vec<f32> {
    let image = read().no_deep_data().largest_resolution_level().all_channels().first_valid_layer().all_attributes().from_file(path).unwrap();
    match &image.layer_data.channel_data.list[0].sample_data {
        FlatSamples::F32(v) => v.clone(),
        FlatSamples::F16(v) => v.iter().map(|h| h.to_f32()).collect(),
        FlatSamples::U32(_) => panic!("uint samples"),
    }
}

#[test]
fn lensed_render_writes_two_files_without_the_black_optional_layers() {
    for half in [false, true] {
        let dir = work_dir(if half { "cli-half" } else { "cli" });
        let set = layer_set(half);
        let (layered, beauty) = (dir.join("rig_ghosts.exr"), dir.join("rig_beauty.exr"));
        let written = write_export_pair(&layered, &beauty, &set, 3).unwrap();
        assert_eq!(written, 5, "primary, ghosts, plate, noise, and the ghost that drew");
        let kind = if half { "half" } else { "float" };
        let got = header(&layered);
        assert_eq!(
            got,
            Header {
                size: (16, 12),
                compression: "ZIP1".into(),
                channels: rgb(&["primary", "ghosts", "plate", "noise", "ghost_s_9"], kind),
                attributes: attributes(&[
                    ("lensed:colorSpace", "text linear Rec. 709, before exposure"),
                    ("lensed:ghostLayers", r#"text {"ghost_s_9":"s-9"}"#),
                    ("lensed:emptyGhosts", "text 6-10"),
                    ("lensed:emitters", "text 3"),
                    ("lensed:engine", "text lensed-gpu"),
                ]),
            }
        );
        let got = header(&beauty);
        assert_eq!(
            got,
            Header {
                size: (16, 12),
                compression: "ZIP1".into(),
                channels: rgb(&[""], kind),
                attributes: attributes(&[("lensed:colorSpace", "text linear Rec. 709, before exposure"), ("lensed:engine", "text lensed-gpu")]),
            }
        );
    }
}

#[test]
fn lensed_render_reports_no_layer_and_no_beauty() {
    let dir = work_dir("cli-errors");
    let mut set = layer_set(false);
    set.layers.retain(|l| l.key == "beauty" || l.key == "starburst");
    assert_eq!(write_export_pair(&dir.join("a.exr"), &dir.join("b.exr"), &set, 0).unwrap_err(), "no layer to write");
    let mut set = layer_set(false);
    set.layers.retain(|l| l.key != "beauty");
    assert_eq!(write_export_pair(&dir.join("a.exr"), &dir.join("b.exr"), &set, 0).unwrap_err(), "no beauty layer");
    assert!(dir.join("a.exr").is_file(), "the layered file is written before the beauty frame is missed");
}

#[test]
fn the_render_dialog_writes_one_file_with_every_requested_layer() {
    for half in [true, false] {
        let dir = work_dir(if half { "app-half" } else { "app" });
        let set = layer_set(half);
        let rig = json!({ "name": "Double Gauss 50mm \u{00e9}\u{4e2d}", "lensed": 1 });
        let a = FrameAttributes { rig: &rig, frame: 7, sequence_name: "shot", emitters: 3, ghost_scale: 0.25, engine: "Adapter (Vulkan, Rgba32Float)" };
        let metadata = frame_attributes(&a, &set);
        let path = dir.join("nested").join("frame.0007.exr");
        let bytes = write_layers(&path, 16, 12, &out_layers(&set, BlackLayers::Zeros), &LayerFile { half, upsample: Upsample::Lit }, &metadata).unwrap();
        assert_eq!(bytes, std::fs::metadata(&path).unwrap().len());
        let kind = if half { "half" } else { "float" };
        assert_eq!(
            header(&path),
            Header {
                size: (16, 12),
                compression: "ZIP1".into(),
                channels: rgb(&["", "primary", "ghosts", "starburst", "plate", "noise", "ghost_s_9", "ghost_6_10", "ghost_2_4"], kind),
                attributes: attributes(&[
                    ("lensed:rigName", "text Double Gauss 50mm \u{00e9}\u{4e2d}"),
                    ("lensed:rig", &format!("text {rig}")),
                    ("lensed:colorSpace", "text linear Rec. 709, before exposure"),
                    ("lensed:frame", "int 7"),
                    ("lensed:sequenceName", "text shot"),
                    ("lensed:emitters", "int 3"),
                    ("lensed:layers", "text rgb,primary,ghosts,starburst,plate,noise,ghost_s_9,ghost_6_10,ghost_2_4"),
                    ("lensed:ghostLayers", r#"text {"ghost_s_9":"s-9","ghost_6_10":"6-10","ghost_2_4":"2-4"}"#),
                    ("lensed:emptyGhosts", "text 6-10,2-4"),
                    ("lensed:ghostScale", "float 0.25"),
                    ("lensed:engine", "text lensed-gpu, Adapter (Vulkan, Rgba32Float)"),
                ]),
            }
        );
    }
}

#[test]
fn duplicate_layer_names_and_empty_lists_are_refused() {
    let dir = work_dir("refused");
    let set = layer_set(false);
    let mut layers = out_layers(&set, BlackLayers::Zeros);
    let file = LayerFile { half: false, upsample: Upsample::Lit };
    assert_eq!(write_layers(&dir.join("a.exr"), 16, 12, &[], &file, &[]).unwrap_err(), "no layers to write");
    layers[1].name = "ghosts".into();
    assert_eq!(write_layers(&dir.join("a.exr"), 16, 12, &layers, &file, &[]).unwrap_err(), "layer names must be distinct");
}

// A ghost resolution layer holds the same values in the two files, whichever upsampling writes it.
#[test]
fn both_upsamplings_write_the_same_values() {
    let dir = work_dir("upsample");
    let set = layer_set(false);
    let ghosts: Vec<_> = out_layers(&set, BlackLayers::Zeros).into_iter().filter(|l| l.name == "ghosts").collect();
    let (lit, all) = (dir.join("lit.exr"), dir.join("all.exr"));
    write_layers(&lit, 16, 12, &ghosts, &LayerFile { half: false, upsample: Upsample::Lit }, &[]).unwrap();
    write_layers(&all, 16, 12, &ghosts, &LayerFile { half: false, upsample: Upsample::All }, &[]).unwrap();
    let (a, b) = (first_channel(&lit), first_channel(&all));
    assert_eq!(a.len(), 16 * 12);
    assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()));
    assert!(a.iter().any(|v| *v != 0.0));
}

#[test]
fn layer_statistics_keep_their_key_order() {
    let set = layer_set(false);
    let with = serde_json::to_string(&layer_stats(&set, Some(3))).unwrap();
    assert!(with.starts_with(r#"{"width":16,"height":12,"ghostWidth":8,"ghostHeight":6,"emitters":3,"layers":{"beauty":{"sum":"#), "{with}");
    assert!(with.contains(r#""ghost:6-10":{"sum":0.0,"peak":0.0,"width":8,"height":6}"#) && with.ends_with(r#""ghost:2-4":null}}"#), "{with}");
    let without = serde_json::to_string(&layer_stats(&set, None)).unwrap();
    assert!(without.starts_with(r#"{"width":16,"height":12,"ghostWidth":8,"ghostHeight":6,"layers":{"#), "{without}");
}
