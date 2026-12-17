// The PNG preview of a native render with the sensor response on shows the response of the light at render.exposure (docs/APP.md, Native render; docs/schema/sensor.md, Sensor response).
// The scene is the Double Gauss with one bright emitter and the highlight clip alone, at a clip value of 0.1, which the emitter passes at unit gains.
// At +3 stops the preview stays at the clip value, as the composite does, while the EXR's beauty frame stays the response at unit gains; at 0 stops the preview is the EXR's beauty frame.
// Every test here opens a GPU device.

use std::path::{Path, PathBuf};

use app_lib::native::render::{FrameOptions, Renderer};
use serde_json::{Value, json};

// The clip value fullWellElectrons / electronsPerUnit of the scene.
const CLIP: f32 = 0.1;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// The scene document the page sends for the Double Gauss at 240 by 135 with the highlight clip on and one emitter at (6, 4) degrees, at `exposure` stops.
fn scene(exposure: f64) -> Value {
    let text = std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).expect("lenses/dgauss.50mm.json");
    let mut rig: Value = serde_json::from_str(&text).unwrap();
    rig["sensor"]["cols"] = json!(240);
    rig["sensor"]["rows"] = json!(135);
    rig["sensor"]["highlights"]["enabled"] = json!(true);
    rig["sensor"]["photosite"]["fullWellElectrons"] = json!(200);
    rig["sensor"]["photosite"]["electronsPerUnit"] = json!(2000);
    rig["render"]["primary"] = json!(true);
    rig["render"]["ghosts"] = json!(true);
    rig["render"]["primarySource"] = json!("emitters");
    // ghosts.minEnergy culls at render.exposure, so 0 keeps the same ghosts at every exposure.
    rig["ghosts"]["minEnergy"] = json!(0);
    rig["render"]["exposure"] = json!(exposure);
    let deg = std::f64::consts::PI / 180.0;
    let (tx, ty) = ((6.0 * deg).tan(), (4.0 * deg).tan());
    let l = (tx * tx + ty * ty + 1.0).sqrt();
    json!({
        "lensed": 1,
        "kind": "scene",
        "name": "",
        "rig": rig,
        "inputs": null,
        "emitters": {
            "mode": "manual",
            "manual": [],
            "track": null,
            "list": [{ "dir": [tx / l, ty / l, -1.0 / l], "distanceMm": 1e9, "radiance": [24.0, 24.0, 24.0], "angularRadius": 0.3 * deg }],
        },
        "frame": 1,
        "view": { "exposure": exposure, "layers": null },
    })
}

fn options(dir: &Path) -> FrameOptions {
    FrameOptions {
        output_dir: dir.display().to_string(),
        pattern: "preview.%04d.exr".into(),
        file_type: Some("exr-float".into()),
        png: true,
        layers: serde_json::Map::new(),
        frame_count: 1,
        ..Default::default()
    }
}

// The bare R, G, and B channels of an EXR file, interleaved.
fn exr_beauty(path: &Path) -> Vec<f32> {
    use exr::prelude::*;
    let image = read().no_deep_data().largest_resolution_level().all_channels().first_valid_layer().all_attributes().from_file(path).expect("readable EXR");
    let get = |name: &str| -> Vec<f32> {
        image.layer_data.channel_data.list.iter().find(|c| c.name.to_string() == name).expect("channel").sample_data.values_as_f32().collect()
    };
    let (r, g, b) = (get("R"), get("G"), get("B"));
    (0..r.len()).flat_map(|i| [r[i], g[i], b[i]]).collect()
}

// The 8 bit samples of a PNG file.
fn png_samples(path: &Path) -> Vec<u8> {
    image::open(path).expect("readable PNG").to_rgb8().into_raw()
}

// The 8 bit sRGB code of a linear value, as exr_out::write_preview encodes it.
fn srgb_code(v: f32) -> u8 {
    let l = v.clamp(0.0, 1.0);
    let s = if l <= 0.0031308 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

// Renders the scene at `exposure` stops; None when the native engine does not start.
fn render(exposure: f64, dir: &Path) -> Option<(Vec<f32>, Vec<u8>)> {
    let _ = std::fs::remove_dir_all(dir);
    let mut r = Renderer::new(repo());
    match r.render_frame(&scene(exposure), &options(dir), &|| false, &mut |_| {}) {
        Ok(result) => Some((exr_beauty(Path::new(&result.path)), png_samples(Path::new(result.png.as_deref().expect("png"))))),
        Err(e) if e.message.contains("adapter") => None,
        Err(e) => panic!("native render: {}", e.message),
    }
}

#[test]
fn the_preview_is_the_response_at_its_exposure() {
    let root = std::env::temp_dir().join(format!("lensed-preview-exposure-{}", std::process::id()));
    let Some((beauty0, png0)) = render(0.0, &root.join("e0")) else {
        eprintln!("no GPU adapter; skipped");
        return;
    };
    let peak0 = beauty0.iter().copied().fold(0.0f32, f32::max);
    assert!(peak0 > 0.9 * CLIP && peak0 <= CLIP * 1.0001, "the emitter reaches the clip value at unit gains: peak {peak0}");
    for (i, (v, code)) in beauty0.iter().zip(&png0).enumerate() {
        assert!(srgb_code(*v).abs_diff(*code) <= 1, "exposure 0, sample {i}: beauty {v} code {code}");
    }
    let (beauty3, png3) = render(3.0, &root.join("e3")).expect("the engine started once");
    assert_eq!(beauty3.len(), beauty0.len());
    // The draws of one scene differ by the blend order of the ghosts, so the +3 frame is held to the spread of three exposure 0 draws.
    let again: Vec<Vec<f32>> = (1..3).map(|k| render(0.0, &root.join(format!("e0-{k}"))).expect("the engine started once").0).collect();
    let apart = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
    let spread = apart(&beauty0, &again[0]).max(apart(&beauty0, &again[1])).max(apart(&again[0], &again[1]));
    let worst = [&beauty0, &again[0], &again[1]].iter().map(|b| apart(&beauty3, b)).fold(f32::MAX, f32::min);
    eprintln!("beauty frame: spread of three draws {spread}, +3 stops from the nearest {worst}");
    assert!(worst <= 1.25 * spread.max(1e-6 * CLIP), "the EXR's beauty frame is the response at unit gains at every exposure: worst difference {worst}, spread {spread}");
    let clip_code = srgb_code(CLIP);
    let peak3 = png3.iter().copied().max().unwrap_or(0);
    assert!(peak3 <= clip_code + 1, "the preview at +3 stops holds the clip value: peak code {peak3}, clip code {clip_code}");
    assert!(peak3 + 1 >= clip_code, "the preview at +3 stops reaches the clip value: peak code {peak3}, clip code {clip_code}");
    let _ = std::fs::remove_dir_all(&root);
}
