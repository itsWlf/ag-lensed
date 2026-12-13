// The distort maps of a relensed plate: computed when a scene's map inputs differ from those of the maps held, and kept otherwise, with the same frame either way.
// The scene is the relensed gate scene of the Double Gauss at 480 by 320 pixels with no artifact stage.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_incremental, PackCache, SceneInput};

fn scene() -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    gate::scene("relensed", &raw, &[], 512, 3).expect("gate scene")
}

// The plate layer of the scene the engine holds.
fn plate_layer(engine: &mut Engine) -> Vec<f32> {
    let set = engine.read_layers(&LayerRequest::only(&["plate".to_string()], false)).expect("read_layers");
    set.layers.iter().find(|l| l.key == "plate").expect("the plate layer").floats()
}

#[test]
fn the_maps_are_kept_while_their_inputs_hold() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    let mut cache = PackCache::default();
    let mut input = scene();
    engine.set_scene(pack_incremental(&mut cache, &input).expect("pack")).expect("set_scene");
    assert_eq!(engine.plate_maps_computed(), 1);
    let first = plate_layer(&mut engine);
    // An exposure change and an emitter change keep the maps, and the plate layer is the same.
    input.rig.render.exposure = 1.0;
    engine.set_scene(pack_incremental(&mut cache, &input).expect("pack")).expect("set_scene");
    input.emitters.truncate(input.emitters.len().saturating_sub(1));
    engine.set_scene(pack_incremental(&mut cache, &input).expect("pack")).expect("set_scene");
    assert_eq!(engine.plate_maps_computed(), 1, "the maps are kept");
    assert!(plate_layer(&mut engine) == first, "the kept maps draw the same plate layer");
    // Another sensor distance computes them again, and a return to the first rig once more.
    let mut moved = input.clone();
    moved.rig.sensor.z = lensed_core::rig::SensorZ::Mm(moved.rig.sensor.z.mm() + 0.5);
    moved.rig = moved.rig.normalize().expect("normalized rig");
    engine.set_scene(pack_incremental(&mut cache, &moved).expect("pack")).expect("set_scene");
    assert_eq!(engine.plate_maps_computed(), 2, "new map inputs compute the maps");
    engine.set_scene(pack_incremental(&mut cache, &input).expect("pack")).expect("set_scene");
    assert_eq!(engine.plate_maps_computed(), 3);
    assert!(plate_layer(&mut engine) == first);
    // A scene without the relensed plate drops the maps, and the relensed scene computes them again.
    let mut flat = input.clone();
    flat.rig.render.primary_source = "none".into();
    engine.set_scene(pack_incremental(&mut cache, &flat).expect("pack")).expect("set_scene");
    engine.set_scene(pack_incremental(&mut cache, &input).expect("pack")).expect("set_scene");
    assert_eq!(engine.plate_maps_computed(), 4);
}
