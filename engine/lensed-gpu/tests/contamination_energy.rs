// Lens contamination takes light out of the frame and never adds to it.
// The emitter gate scene at 480 by 320 pixels, with the starburst, the glare, the bloom, and the sensor response off, is drawn with each of dust, scratches, smudge, and haze alone on the front element, on the rear element, and on both, on the Double Gauss and on the default Singlet.
// The beauty frame's sum must not exceed the sum without contamination times the share the screen lets through, `Shares::transmitted` (1 for the phase structures), with 1e-4 for the float32 sums.
// The specular light the direct path and the ghosts keep and the light the patterns scatter add up to that share (Goodman, Statistical Optics, section 8.2); light scattered past the frame edge is lost, so the sum may fall short.
// It must also reach the sum without contamination times the specular share, since the patterns only add light; for dust and haze, whose halos are a few millimeters wide, it must exceed that by half the scattered share, while scratch streaks and the smudge's power law tails reach past the frame and stop at contamination.minValue.
// Dust and haze take the axial footprint for every source, so they are drawn at the gate scene's field (6, 4 degrees); scratches and smudges scatter from each source's own footprint while the iris mask is the axial footprint's, so they are drawn on the axis, where the two agree.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::stages::contamination;
use lensed_pack::{gate, pack_scene, SceneInput, TextureImages};

const COMPONENTS: [&str; 4] = ["dust", "scratches", "smudge", "haze"];

fn scene(lens: &str, component: Option<&str>, sides: &[&str]) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = if lens == "default" {
        lensed_core::rig::default_rig_value()
    } else {
        serde_json::from_str(&std::fs::read_to_string(root.join(lens)).unwrap()).unwrap()
    };
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(320);
    let mut input = gate::scene("emitter", &raw, &["contamination"], 1, 3).expect("gate scene");
    let c = &mut input.rig.contamination;
    c.enabled = component.is_some();
    for (name, side) in [("front", &mut c.front), ("rear", &mut c.rear)] {
        let on = |k: &str| component == Some(k) && sides.contains(&name);
        side.dust.enabled = on("dust");
        side.scratches.enabled = on("scratches");
        side.smudge.enabled = on("smudge");
        side.haze.enabled = on("haze");
    }
    if matches!(component, Some("scratches") | Some("smudge")) {
        input.emitters[0].dir = [0.0, 0.0, -1.0];
    }
    input.rig = input.rig.normalize().expect("normalized rig");
    input
}

// The specular and transmitted shares of a rig's screen over the axial iris.
fn shares(rig: &Rig) -> (f64, f64) {
    let model = contamination::model(rig, &TextureImages::default()).unwrap().expect("model");
    let sh = contamination::scatter_fractions(rig, &model, &[]).shares;
    (sh.specular(&model), sh.transmitted(&model))
}

fn beauty(engine: &mut Engine, input: &SceneInput) -> f64 {
    engine.set_scene(pack_scene(input).expect("pack")).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&["beauty".to_string()], false)).expect("read_layers");
    set.layers[0].floats().iter().map(|&v| v as f64).sum()
}

#[test]
fn contamination_never_adds_light() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    for lens in ["lenses/dgauss.50mm.json", "default"] {
        for component in COMPONENTS {
            let clean = beauty(&mut engine, &scene(lens, None, &[]));
            let axial = matches!(component, "scratches" | "smudge");
            let clean = if axial {
                let mut s = scene(lens, None, &[]);
                s.emitters[0].dir = [0.0, 0.0, -1.0];
                beauty(&mut engine, &s)
            } else {
                clean
            };
            for sides in [&["front"][..], &["rear"], &["front", "rear"]] {
                let input = scene(lens, Some(component), sides);
                let (specular, transmitted) = shares(&input.rig);
                let got = beauty(&mut engine, &input);
                let ratio = got / clean;
                let floor = if axial { specular - 1e-4 } else { specular + 0.5 * (transmitted - specular) };
                println!("{lens} {component} {sides:?}: {got:.6e} against {clean:.6e}, ratio {ratio:.6}, specular {specular:.6}, transmitted {transmitted:.6}");
                assert!(ratio <= transmitted + 1e-4, "{lens} {component} {sides:?}: the frame keeps {ratio:.6} of its light, more than the screen lets through ({transmitted:.6})");
                assert!(ratio >= floor, "{lens} {component} {sides:?}: the frame keeps {ratio:.6} of its light, less than the floor ({floor:.6})");
            }
        }
    }
}
