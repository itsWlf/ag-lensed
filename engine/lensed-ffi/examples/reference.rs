// Writes the inputs of the plugin checks in plugins/ofx/test.ps1, so `lensed render` can draw the same scenes the C test and the OFX test host draw through the ABI.
// reference gate-rig <emitter|plate|relensed|many> <out.json> writes the rig of a gate scene of tools/gatescenes.mjs (the Double Gauss with every artifact section on).
// reference discs <rig.json> <width> <height> <threshold> <frame> <dir> writes a synthetic plate with two bright discs as <dir>/discs.exr and <dir>/discs.raw, and the scene document <dir>/discs.lensedscene.json that renders it as the plugin does.

use lensed_pack::gate::{self, STAGE_FLAGS};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    std::env::var_os("LENSED_REPO").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

// The synthetic plate: a dim gradient below any useful threshold and two bright discs, RGBA rows top first.
fn discs(width: usize, height: usize) -> Vec<f32> {
    let mut out = vec![0f32; width * height * 4];
    let disc_list =
        [(0.3 * width as f64, 0.4 * height as f64, 6.0, [50.0f32, 50.0, 50.0]), (0.68 * width as f64, 0.62 * height as f64, 4.0, [80.0, 60.0, 40.0])];
    for y in 0..height {
        for x in 0..width {
            let o = (y * width + x) * 4;
            let g = 0.02 + 0.03 * x as f32 / width as f32;
            out[o..o + 4].copy_from_slice(&[g, g, g, 1.0]);
            for (cx, cy, r, c) in disc_list {
                let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
                if dx * dx + dy * dy <= r * r {
                    out[o..o + 3].copy_from_slice(&c);
                }
            }
        }
    }
    out
}

fn write_exr(path: &Path, width: usize, height: usize, rgba: &[f32]) {
    use exr::prelude::*;
    let channel = |c: usize, name: &str| AnyChannel::new(name, FlatSamples::F32(rgba.iter().skip(c).step_by(4).copied().collect()));
    let channels = AnyChannels::sort(vec![channel(0, "R"), channel(1, "G"), channel(2, "B")].into_iter().collect());
    let encoding = Encoding { compression: Compression::ZIP1, blocks: Blocks::ScanLines, line_order: LineOrder::Increasing };
    let layer = Layer::new((width, height), LayerAttributes::default(), encoding, channels);
    Image::from_layer(layer).write().to_file(path).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("gate-rig") => {
            let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
            let input = gate::scene(&args[1], &raw, &STAGE_FLAGS, 512, 3).unwrap();
            std::fs::write(&args[2], input.rig.to_json_pretty()).unwrap();
            println!("{}", args[2]);
        }
        Some("discs") => {
            let rig_path = PathBuf::from(&args[1]);
            let (width, height): (usize, usize) = (args[2].parse().unwrap(), args[3].parse().unwrap());
            let threshold: f64 = args[4].parse().unwrap();
            let frame: u32 = args[5].parse().unwrap();
            let dir = PathBuf::from(&args[6]);
            std::fs::create_dir_all(&dir).unwrap();
            let rgba = discs(width, height);
            write_exr(&dir.join("discs.exr"), width, height, &rgba);
            let mut raw = Vec::with_capacity(8 + rgba.len() * 4);
            raw.extend_from_slice(&(width as u32).to_le_bytes());
            raw.extend_from_slice(&(height as u32).to_le_bytes());
            for v in &rgba {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            std::fs::write(dir.join("discs.raw"), raw).unwrap();
            // The rig as the plugin sets it: the sensor at the frame's size and the threshold parameter in sources.threshold.
            let mut rig: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&rig_path).unwrap()).unwrap();
            rig["sensor"]["cols"] = width.into();
            rig["sensor"]["rows"] = height.into();
            rig["sources"]["threshold"] = threshold.into();
            // The plugin sets the sensor height from the frame (frame_sensor_height), the plate desqueezed as a source clip of pixel aspect 1 gives on Auto.
            let parsed = lensed_core::Rig::from_value(&rig).unwrap();
            rig["sensor"]["height"] = lensed_core::sensor::frame_sensor_height(&parsed, width as f64, height as f64, true).into();
            let scene = serde_json::json!({
                "lensed": 1,
                "kind": "scene",
                "name": "discs",
                "rig": rig,
                "inputs": { "plate": { "path": "discs.exr", "colorspace": "linear_rec709" } },
                "emitters": { "mode": "extracted", "manual": [], "track": null },
                "frame": frame,
                "view": { "exposure": 0, "layers": null },
            });
            let out = dir.join("discs.lensedscene.json");
            std::fs::write(&out, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
            println!("{}", out.display());
        }
        _ => {
            eprintln!("usage: reference gate-rig <scene> <out.json> | reference discs <rig.json> <width> <height> <threshold> <frame> <dir>");
            std::process::exit(2);
        }
    }
}
