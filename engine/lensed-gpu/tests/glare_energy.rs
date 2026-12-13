// The glare halo is scatter of the light the disk carries: with the veil off, turning the glare on moves light from the disk into the halo and adds none.
// The emitter gate scene at 480 by 320 pixels, with the starburst, the bloom, and the sensor response off, is drawn on the Double Gauss and on the default Singlet with glare.veil 0 at glare gains 1 and 20, and with the glare off.
// The beauty frame's sum must not exceed the sum with the glare off by more than 1e-4 (float32 sums), and must keep at least 1 - gain fraction of it: the halo reaches past the frame.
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
    let mut input = gate::scene("emitter", &raw, &["glare"], 1, 3).expect("gate scene");
    input.rig.glare.enabled = gain.is_some();
    input.rig.glare.gain = gain.unwrap_or(1.0);
    input.rig.glare.veil = 0.0;
    input.rig = input.rig.normalize().expect("normalized rig");
    input
}

fn beauty(engine: &mut Engine, input: &SceneInput) -> f64 {
    engine.set_scene(pack_scene(input).expect("pack")).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&["beauty".to_string()], false)).expect("read_layers");
    set.layers[0].floats().iter().map(|&v| v as f64).sum()
}

#[test]
fn the_glare_halo_moves_light_from_the_disk_and_adds_none() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    for lens in ["lenses/dgauss.50mm.json", "default"] {
        let off = beauty(&mut engine, &scene(lens, None));
        for gain in [1.0, 20.0] {
            let input = scene(lens, Some(gain));
            let fraction = input.rig.glare.fraction;
            let ratio = beauty(&mut engine, &input) / off;
            println!("{lens} glare gain {gain}: the frame keeps {ratio:.6} of its light without the glare");
            assert!(ratio <= 1.0 + 1e-4, "{lens} gain {gain}: the glare adds light ({ratio:.6})");
            assert!(ratio >= 1.0 - gain * fraction, "{lens} gain {gain}: the glare loses more than its share ({ratio:.6})");
        }
    }
}
