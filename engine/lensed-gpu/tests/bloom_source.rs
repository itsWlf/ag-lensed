// Bloom spreads the excess of the light that reaches the sensor: the primary layer plus the ghost and pattern layers, not the primary layer alone.
// The emitter gate scene of the Double Gauss at 480 by 320 pixels is drawn with the starburst and the bloom on at two starburst gains.
// The bloom layer's sum must equal sensor.bloom.gain times the summed excess of the primary and starburst layers within 5 percent (bloom past the frame edge and past the kernel cut is lost, and the ghost layer, drawn at a lower resolution, is left out of the expected sum).
// At the higher starburst gain the disk is dimmer, and the bloom must exceed what the primary layer alone would give.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_scene, SceneInput};

fn scene(starburst_gain: f64) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    let mut input = gate::scene("emitter", &raw, &["starburst", "bloom"], 1, 3).expect("gate scene");
    input.rig.starburst.gain = starburst_gain;
    input.rig = input.rig.normalize().expect("normalized rig");
    input
}

// The sum of a layer and the summed excess over the threshold of the sum of several layers, per value.
fn sum(values: &[f32]) -> f64 {
    values.iter().map(|&v| v as f64).sum()
}

fn excess(layers: &[&Vec<f32>], threshold: f64) -> f64 {
    let n = layers[0].len();
    (0..n).map(|i| (layers.iter().map(|l| l[i] as f64).sum::<f64>() - threshold).max(0.0)).sum()
}

#[test]
fn bloom_reads_the_light_that_reaches_the_sensor() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let names: Vec<String> = ["primary", "starburst", "bloom"].iter().map(|s| s.to_string()).collect();
    for gain in [0.1, 0.6] {
        let input = scene(gain);
        let bloom = input.rig.sensor.bloom.clone();
        let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
        engine.set_scene(pack_scene(&input).expect("pack")).expect("set_scene");
        let set = engine.read_layers(&LayerRequest::only(&names, false)).expect("read_layers");
        let get = |key: &str| set.layers.iter().find(|l| l.key == key).unwrap_or_else(|| panic!("no {key} layer")).floats();
        let (primary, starburst, layer) = (get("primary"), get("starburst"), get("bloom"));
        assert_eq!(primary.len(), starburst.len(), "the starburst layer has the primary layer's size");
        let all = bloom.gain * excess(&[&primary, &starburst], bloom.threshold);
        let alone = bloom.gain * excess(&[&primary], bloom.threshold);
        let got = sum(&layer);
        println!("starburst gain {gain}: bloom {got:.6e}, from every layer {all:.6e}, from the primary layer alone {alone:.6e}");
        assert!(all > 0.0, "the scene has light over the bloom threshold");
        assert!((got - all).abs() <= 0.05 * all, "starburst gain {gain}: the bloom layer sums {got:.6e}, the excess of the light on the sensor gives {all:.6e}");
        if gain > 0.5 {
            assert!(got > 1.05 * alone, "starburst gain {gain}: the bloom layer sums {got:.6e}, no more than the primary layer alone gives ({alone:.6e})");
        }
    }
}
