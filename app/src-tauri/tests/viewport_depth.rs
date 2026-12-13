// The native viewport draws the depth layers of a scene's inputs.depth (lensed_view_depth, docs/APP.md): a sharp edge in one EXR layer, focused on and then defocused, read again at another frame, and cleared.
// A layer path with a frame token reads the viewport's frame, so moving to a frame whose file differs changes the frame drawn.
use std::path::{Path, PathBuf};

use app_lib::native::render::Renderer;
use app_lib::native::viewport::{ScenePatch, ViewRequest};
use exr::prelude::*;
use serde_json::{Value, json};

const W: usize = 192;
const H: usize = 108;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn view() -> ViewRequest {
    serde_json::from_value(json!({ "exposure": 0, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": W, "height": H })).unwrap()
}

fn patch(v: Value) -> ScenePatch {
    serde_json::from_value(v).unwrap()
}

// One layer: white left of column `edge` and black right of it, all at `depth_m` meters.
fn write_layer(path: &Path, edge: usize, depth_m: f32) {
    let n = W * H;
    let v = |i: usize| if i % W < edge { 1.0f32 } else { 0.0 };
    let channel = |name: &str, f: &dyn Fn(usize) -> f32| AnyChannel::new(name, FlatSamples::F32((0..n).map(f).collect()));
    let channels = vec![channel("R", &v), channel("G", &v), channel("B", &v), channel("A", &|_| 1.0), channel("Z", &|_| depth_m)];
    Image::from_layer(Layer::new((W, H), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(channels.into()))).write().to_file(path).unwrap();
}

// The sharpness of a frame's edge: the largest step between neighboring pixels of the middle row's red channel.
fn edge_step(rgba: &[u8]) -> i32 {
    let row = H / 2;
    (1..W).map(|x| (rgba[(row * W + x) * 4] as i32 - rgba[(row * W + x - 1) * 4] as i32).abs()).max().unwrap()
}

// The sum of a frame's red, green, and blue bytes.
fn sum(rgba: &[u8]) -> f64 {
    rgba.as_chunks::<4>().0.iter().map(|p| (p[0] as u32 + p[1] as u32 + p[2] as u32) as f64).sum()
}

#[test]
fn depth_layers_draw_in_the_native_viewport() {
    let dir = std::env::temp_dir().join(format!("lensed-app-depth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_layer(&dir.join("edge.0001.exr"), W / 2, 2.0);
    write_layer(&dir.join("edge.0002.exr"), W / 3, 2.0);
    let mut rig: Value = serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    rig["sensor"]["cols"] = json!(W);
    rig["sensor"]["rows"] = json!(H);
    rig["sensor"]["height"] = json!(36.0 * H as f64 / W as f64);
    rig["sensor"]["focusDistanceMm"] = json!(2000.0);
    rig["render"]["wavelengths"] = json!(3);
    rig["depthOfField"] = json!({ "enabled": true, "nodePx": 32, "pupilSamples": 32});
    let mut r = Renderer::new(repo());
    r.viewport.set_scene(&patch(json!({ "rig": rig, "emitters": [], "frame": 1 }))).expect("scene");
    let pattern = dir.join("edge.%04d.exr").to_string_lossy().into_owned();
    r.viewport.set_depth(Some(json!({ "layers": [{ "path": pattern }], "depthUnit": "m" }))).expect("depth layers");
    let focused = match r.view_frame(&view()) {
        Ok(f) => f.rgba,
        Err(err) if err.message.contains("adapter") => {
            println!("skipped: the native engine did not start");
            return;
        }
        Err(err) => panic!("frame: {}", err.message),
    };
    let sharp = edge_step(&focused);
    // The same layer 30 cm in front of the focus is blurred: its edge steps less from pixel to pixel.
    let mut near = rig.clone();
    near["sensor"]["focusDistanceMm"] = json!(600.0);
    r.viewport.set_scene(&patch(json!({ "rig": near }))).expect("refocus");
    let soft = edge_step(&r.view_frame(&view()).unwrap().rgba);
    println!("edge step in focus {sharp}, defocused {soft}");
    assert!(sharp > 2 * soft, "focus {sharp} against defocus {soft}");
    // Frame 2 reads the file whose edge sits at a third of the width, so less of the frame is lit.
    r.viewport.set_scene(&patch(json!({ "rig": rig, "frame": 2 }))).expect("frame 2");
    let second = sum(&r.view_frame(&view()).unwrap().rgba);
    assert!(second < 0.8 * sum(&focused), "frame 2 {second} against frame 1 {}", sum(&focused));
    // Cleared, the viewport draws no plate at all.
    r.viewport.set_depth(None).expect("clear");
    let cleared = sum(&r.view_frame(&view()).unwrap().rgba);
    assert!(cleared < 0.05 * second, "cleared frame {cleared}");
    // A missing layer file is an error the page shows.
    let missing = r.viewport.set_depth(Some(json!({ "layers": [{ "path": dir.join("none.exr").to_string_lossy() }] })));
    assert!(missing.is_err());
}
