// The starburst of an emitter drawn as a wave image adds the far field the image's smoothed edge leaves out, so the frame holds the emitter's light as the meshes with the starburst do.
// The emitter gate scene at 480 by 320 pixels on the Double Gauss at f/8, focused at infinity, with the starburst on and the glare, the ghosts, the bloom, and the sensor response off, is drawn with the meshes and with the wave image, each with the starburst on and off.
// The beauty frame's sum with the wave image and the starburst must be within 2 percent of the sum with the meshes and the starburst, and the starburst must add light to the wave image (the far field), not take it.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_scene, SceneInput};

fn scene(wave: bool, starburst: bool) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1e9);
    raw["iris"]["fNumber"] = serde_json::json!(8.0);
    let mut input = gate::scene("emitter", &raw, &["starburst"], 1, 3).expect("gate scene");
    input.rig.render.ghosts = false;
    input.rig.starburst.enabled = starburst;
    input.rig = input.rig.normalize().expect("normalized rig");
    input.options.wave = wave;
    input
}

fn beauty(engine: &mut Engine, input: &SceneInput) -> f64 {
    engine.set_scene(pack_scene(input).expect("pack")).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&["beauty".to_string()], false)).expect("read_layers");
    set.layers[0].floats().iter().map(|&v| v as f64).sum()
}

#[test]
fn the_folded_starburst_adds_the_far_field_and_keeps_the_light() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    let meshes = beauty(&mut engine, &scene(false, true));
    let wave_alone = beauty(&mut engine, &scene(true, false));
    let wave = beauty(&mut engine, &scene(true, true));
    println!("meshes with the starburst {meshes:.6e}, wave image alone {wave_alone:.6e}, wave image with its far field {wave:.6e}");
    println!("the far field adds {:.4} of the wave image's light; the frame holds {:.4} of the meshes' light", wave / wave_alone - 1.0, wave / meshes);
    assert!(wave > wave_alone, "the starburst takes light from the wave image");
    assert!((wave / meshes - 1.0).abs() < 0.02, "the wave image with its far field holds {} of the meshes' light", wave / meshes);
}
