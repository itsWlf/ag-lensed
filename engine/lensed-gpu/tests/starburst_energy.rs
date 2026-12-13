// The starburst draws the share of a source's light the disk gives up: turning it on or raising its gain moves light between the disk and the pattern and adds none.
// The emitter gate scene at 480 by 320 pixels, with the glare, the bloom, and the sensor response off, is drawn on the Double Gauss and on the default Singlet at starburst gains 0.1, 0.5, and 1, and with the starburst off.
// The beauty frame's sum must not exceed the sum with the starburst off by more than 1e-4 (float32 sums), and must keep at least 1 - 0.05 gain of it: the falloff window and the frame edge take the pattern's far wings.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_scene, SceneInput};

fn scene(lens: &str, gain: Option<f64>) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = if lens == "default" {
        lensed_core::rig::default_rig_value()
    } else {
        serde_json::from_str(&std::fs::read_to_string(root.join(lens)).unwrap()).unwrap()
    };
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    let mut input = gate::scene("emitter", &raw, &["starburst"], 1, 3).expect("gate scene");
    input.rig.starburst.enabled = gain.is_some();
    input.rig.starburst.gain = gain.unwrap_or(0.1);
    input.rig = input.rig.normalize().expect("normalized rig");
    input
}

fn beauty(engine: &mut Engine, input: &SceneInput) -> f64 {
    engine.set_scene(pack_scene(input).expect("pack")).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&["beauty".to_string()], false)).expect("read_layers");
    set.layers[0].floats().iter().map(|&v| v as f64).sum()
}

#[test]
fn the_starburst_moves_light_from_the_disk_and_adds_none() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    for lens in ["lenses/dgauss.50mm.json", "default"] {
        let off = beauty(&mut engine, &scene(lens, None));
        for gain in [0.1, 0.5, 1.0] {
            let ratio = beauty(&mut engine, &scene(lens, Some(gain))) / off;
            println!("{lens} starburst gain {gain}: the frame keeps {ratio:.6} of its light without the starburst");
            assert!(ratio <= 1.0 + 1e-4, "{lens} gain {gain}: the starburst adds light ({ratio:.6})");
            assert!(ratio >= 1.0 - 0.05 * gain, "{lens} gain {gain}: the starburst loses more than 5 percent of its share ({ratio:.6})");
        }
    }
}
