// The wave image of an emitter takes the place of its direct path's meshes: it holds the same light at the same place.
// The emitter gate scene at 480 by 320 pixels on the Double Gauss at f/2.8, with the starburst, the glare, the ghosts, the bloom, and the sensor response off, is drawn with PackOptions::wave off and on, focused at 1e9 mm and at 400 mm.
// The primary layer's sum with the wave images must be within 4 percent of the sum with the meshes, and its centroid within one pixel of theirs.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_scene, SceneInput};

const COLS: usize = 480;
const ROWS: usize = 320;

fn scene(focus_mm: f64, wave: bool) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(COLS);
    raw["sensor"]["rows"] = serde_json::json!(ROWS);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["iris"]["fNumber"] = serde_json::json!(2.8);
    let mut input = gate::scene("emitter", &raw, &[], 1, 3).expect("gate scene");
    input.rig.render.ghosts = false;
    input.rig = input.rig.normalize().expect("normalized rig");
    input.options.wave = wave;
    input
}

// The sum of the primary layer and its centroid in pixels.
fn primary(engine: &mut Engine, input: &SceneInput) -> (f64, [f64; 2]) {
    engine.set_scene(pack_scene(input).expect("pack")).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&["primary".to_string()], false)).expect("read_layers");
    let floats = set.layers[0].floats();
    let channels = floats.len() / (COLS * ROWS);
    let (mut sum, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for (i, p) in floats.chunks(channels).enumerate() {
        let v: f64 = p[..3].iter().map(|&v| v as f64).sum();
        sum += v;
        cx += v * (i % COLS) as f64;
        cy += v * (i / COLS) as f64;
    }
    (sum, [cx / sum, cy / sum])
}

#[test]
fn the_wave_image_holds_the_light_of_the_meshes_at_their_place() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    for focus in [1e9, 400.0] {
        let (mesh, at_mesh) = primary(&mut engine, &scene(focus, false));
        let (wave, at_wave) = primary(&mut engine, &scene(focus, true));
        let ratio = wave / mesh;
        let moved = (at_wave[0] - at_mesh[0]).hypot(at_wave[1] - at_mesh[1]);
        println!("focus {focus} mm: the wave image holds {ratio:.4} of the meshes' light, {moved:.3} pixels from their centroid ({at_mesh:?})");
        assert!(mesh > 0.0, "focus {focus}: the meshes draw nothing");
        assert!((ratio - 1.0).abs() < 0.04, "focus {focus}: the wave image holds {ratio:.4} of the meshes' light");
        assert!(moved < 1.0, "focus {focus}: the wave image lies {moved:.3} pixels from the meshes' centroid");
    }
}
