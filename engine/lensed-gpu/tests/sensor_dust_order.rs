// Dust on the filter stack shadows the light before it scatters in the stack and diffuses in the silicon: the bloom spreads the excess of the shadowed light.
// The emitter gate scene of the Double Gauss at 480 by 320 pixels is drawn with the bloom and dense sensor dust close to the sensor, so shadows cross the source's image.
// The bloom layer's sum must equal sensor.bloom.gain times the summed excess of the primary layer times the dust gain map within 5 percent (bloom past the frame edge and past the kernel cut is lost, and the ghost layer, drawn at a lower resolution, is left out).
// The shadows must change that excess by more than 5 percent, so the comparison tells the two orders apart.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_scene};

fn excess(values: &[f64], threshold: f64) -> f64 {
    values.iter().map(|&v| (v - threshold).max(0.0)).sum()
}

#[test]
fn the_bloom_reads_the_light_the_sensor_dust_shadows() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    let mut input = gate::scene("emitter", &raw, &["bloom", "sensorDust"], 1, 3).expect("gate scene");
    let dust = &mut input.rig.sensor.dust;
    dust.level = 2000.0;
    dust.min_size_um = 60.0;
    dust.distance_mm = 0.3;
    input.rig = input.rig.normalize().expect("normalized rig");
    let bloom = input.rig.sensor.bloom.clone();
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    engine.set_scene(pack_scene(&input).expect("pack")).expect("set_scene");
    let names: Vec<String> = ["primary", "dust", "bloom"].iter().map(|s| s.to_string()).collect();
    let set = engine.read_layers(&LayerRequest::only(&names, false)).expect("read_layers");
    let get = |key: &str| set.layers.iter().find(|l| l.key == key).unwrap_or_else(|| panic!("no {key} layer")).floats();
    let (primary, gain, layer) = (get("primary"), get("dust"), get("bloom"));
    assert_eq!(primary.len(), gain.len(), "the gain map has the primary layer's size");
    let shadowed: Vec<f64> = primary.iter().zip(&gain).map(|(&p, &g)| p as f64 * g as f64).collect();
    let open: Vec<f64> = primary.iter().map(|&p| p as f64).collect();
    let want = bloom.gain * excess(&shadowed, bloom.threshold);
    let unshadowed = bloom.gain * excess(&open, bloom.threshold);
    let got: f64 = layer.iter().map(|&v| v as f64).sum();
    println!("bloom {got:.6e}, from the shadowed light {want:.6e}, from the light before the shadows {unshadowed:.6e}");
    assert!(want > 0.0, "the scene has light over the bloom threshold");
    assert!(unshadowed > 1.05 * want, "the shadows change the excess by {:.3}, too little to tell the orders apart", unshadowed / want);
    assert!((got - want).abs() <= 0.05 * want, "the bloom layer sums {got:.6e}, the excess of the shadowed light gives {want:.6e}");
}
