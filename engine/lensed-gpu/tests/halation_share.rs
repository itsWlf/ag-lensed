// Halation is light that reached the film coming back: a source's halation carries the light it puts on the sensor near its image.
// The emitter gate scene of the Double Gauss at 480 by 320 pixels is drawn with halation, with and without front element dust of level 2000.
// The halation layer with the dust over the layer without must equal the share the contamination screen lets through (Shares::transmitted) within 1e-4.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::stages::contamination;
use lensed_pack::{gate, pack_scene, SceneInput, TextureImages};

fn scene(dust: bool) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    let mut input = gate::scene("emitter", &raw, &["halation"], 1, 3).expect("gate scene");
    let c = &mut input.rig.contamination;
    c.enabled = dust;
    c.front.dust.enabled = dust;
    c.front.dust.level = 2000.0;
    c.front.dust.min_size_um = 50.0;
    input.rig = input.rig.normalize().expect("normalized rig");
    input
}

fn halation(engine: &mut Engine, input: &SceneInput) -> f64 {
    engine.set_scene(pack_scene(input).expect("pack")).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&["halation".to_string()], false)).expect("read_layers");
    set.layers[0].floats().iter().map(|&v| v as f64).sum()
}

#[test]
fn halation_carries_the_light_on_the_sensor() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    let clean = halation(&mut engine, &scene(false));
    let dusty_scene = scene(true);
    let model = contamination::model(&dusty_scene.rig, &TextureImages::default()).unwrap().expect("model");
    let transmitted = contamination::scatter_fractions(&dusty_scene.rig, &model, &[]).shares.transmitted(&model);
    let dusty = halation(&mut engine, &dusty_scene);
    println!("halation {clean:.6e} clean, {dusty:.6e} with dust, ratio {:.6} against the transmitted share {transmitted:.6}", dusty / clean);
    assert!(clean > 0.0);
    assert!(transmitted < 0.9, "the dust blocks enough light to tell");
    assert!((dusty / clean - transmitted).abs() <= 1e-4, "halation ratio {} against {transmitted}", dusty / clean);
}
