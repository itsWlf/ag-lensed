// A stage that keeps the tables of the scene before and uploads only those that changed draws what an engine given the scene alone draws.
// One engine is set a sequence of edits of the plate gate scene of the Double Gauss at 480 by 320 pixels with the lens contamination, the lens blur, and the starburst on; after each, its layers are compared with those of a new engine set that scene.
// The contamination and plate layers must be equal bit for bit; the beauty and ghosts layers within 1e-5 of their peak in each value and 1e-6 in their sums.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_scene, SceneInput};

fn scene() -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    gate::scene("plate", &raw, &["contamination", "lensBlur", "starburst"], 512, 3).expect("gate scene")
}

fn engine() -> Engine {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine")
}

// The beauty, ghosts, contamination, and plate layers, by key.
fn layers(engine: &mut Engine) -> Vec<(String, Vec<f32>)> {
    let names: Vec<String> = ["beauty", "ghosts", "contamination", "plate"].iter().map(|s| s.to_string()).collect();
    let set = engine.read_layers(&LayerRequest::only(&names, false)).expect("read_layers");
    set.layers.iter().map(|l| (l.key.clone(), l.floats())).collect()
}

#[test]
fn kept_tables_draw_the_frame_of_the_scene_alone() {
    type Edit = (&'static str, fn(&mut SceneInput));
    let edits: &[Edit] = &[
        ("first", |_| {}),
        ("a source moved", |s| s.emitters[0].dir = gate::emitter_at(3.0, 2.0, 0.3, 4.0).dir),
        ("lens blur mix", |s| s.rig.lens_blur.mix = 0.5),
        ("contamination gain", |s| s.rig.contamination.gain = 2.0),
        ("dust level", |s| s.rig.contamination.front.dust.level *= 1.5),
        ("iris", |s| s.rig.iris.f_number *= 1.4),
        ("contamination off", |s| s.rig.contamination.enabled = false),
        ("contamination on", |s| s.rig.contamination.enabled = true),
    ];
    let mut input = scene();
    assert!(!input.emitters.is_empty(), "the plate gives sources");
    let mut kept = engine();
    for (label, edit) in edits {
        edit(&mut input);
        input.rig = input.rig.normalize().expect("normalized rig");
        let packed = pack_scene(&input).expect("pack");
        kept.set_scene(packed.clone()).expect("set_scene");
        let mut fresh = engine();
        fresh.set_scene(packed).expect("set_scene");
        let (a, b) = (layers(&mut kept), layers(&mut fresh));
        for ((key, x), (_, y)) in a.iter().zip(&b) {
            let differ = x.iter().zip(y).filter(|(p, q)| p.to_bits() != q.to_bits()).count();
            let peak = y.iter().fold(0f32, |m, &v| m.max(v.abs())) as f64;
            let worst = x.iter().zip(y).fold(0f64, |m, (&p, &q)| m.max((p as f64 - q as f64).abs()));
            let (sx, sy): (f64, f64) = (x.iter().map(|&v| v as f64).sum(), y.iter().map(|&v| v as f64).sum());
            println!("{label} {key}: {differ} differ, worst {:.3e} of peak {peak:.3e}, sums {sx:.6e} {sy:.6e}", worst / peak.max(1e-30));
            if key == "contamination" || key == "plate" {
                assert_eq!(differ, 0, "{label}: {differ} values of the {key} layer differ from a new engine's");
            } else {
                // Two new engines given the same scene differ in the order the ghost meshes blend: values by up to about 8e-7 of the ghosts layer's peak, sums in the seventh digit.
                assert!(worst <= 1e-5 * peak, "{label}: the {key} layer differs from a new engine's by {worst:.3e}, peak {peak:.3e}");
                assert!((sx - sy).abs() <= 1e-6 * sy.abs(), "{label}: the {key} layer sums {sx} against a new engine's {sy}");
            }
        }
    }
}
