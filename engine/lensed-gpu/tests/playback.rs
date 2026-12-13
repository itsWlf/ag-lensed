// Engine::capture and Engine::present against a frame rendered directly: a frame captured into the textures of a playback cache entry and presented from them is the frame render draws.
// The scenes are the emitter and plate gate scenes of the Double Gauss with every artifact section, the lens contamination included.
// The starburst is at gain 0.5 and the glare at gain 2, so the captured post layers (drawn at gain 1 from lensed_pack::pack::capture_stages) only match with their gains applied by present.
// Each is drawn at render.flareOutput and render.plateEffectsOutput 1, and at 1/4, where the capture draws the flare layers and the lens blurred plate at the reduced size and upsamples them.
// The sums and the peaks of the two frames must agree within 1e-4, the tolerance of tests/equivalence.rs.

use lensed_gpu::{CacheSlot, CacheSlots, Engine, EngineOptions, PresentFrame, View};
use lensed_pack::{gate, PackCache};
use std::path::PathBuf;

const STAGES: [&str; 8] = ["starburst", "glare", "lensBlur", "contamination", "bloom", "halation", "sensorDust", "response"];
const TOLERANCE: f64 = 1e-4;

fn stats(data: &[f32]) -> (f64, f64) {
    data.iter().fold((0.0, 0.0), |(sum, peak), &v| (sum + v as f64, f64::max(peak, v as f64)))
}

fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        0.0
    } else {
        (a - b).abs() / a.abs().max(b.abs())
    }
}

#[test]
fn a_presented_capture_is_the_rendered_frame() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let mut engine = Engine::new(EngineOptions::default()).expect("engine");
    for (scale, name) in [(1.0, "emitter"), (1.0, "plate"), (0.25, "emitter"), (0.25, "plate")] {
        let mut input = gate::scene(name, &raw, &STAGES, 512, 3).expect("gate scene");
        input.rig.starburst.gain = 0.5;
        input.rig.glare.gain = 2.0;
        input.rig.render.flare_output = scale;
        input.rig.render.plate_effects_output = scale;
        input.rig = input.rig.normalize().expect("normalized rig");
        let name = format!("{name} at output scale {scale}");
        let scene = lensed_pack::pack_scene(&input).expect("pack");
        let exposure = scene.render.exposure;
        let (sensor, ghost, pattern) = (scene.layer_size(), scene.ghost_layer_size(), scene.pattern_layer_size());
        let has_plate = scene.plate.is_some();
        engine.set_scene(scene).expect("set scene");
        let view = View::default();
        engine.render(&view).expect("render");
        let direct = engine.readback(exposure).expect("readback");

        let format = engine.gpu().layer_format;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let slot = |label: &str, size: [u32; 2]| Some(CacheSlot { texture: engine.gpu().texture(label, size, format, usage), scale: 1.0 });
        let slots = CacheSlots {
            primary: slot("cache primary", sensor),
            ghosts: slot("cache ghosts", ghost),
            plate: if has_plate { slot("cache plate", sensor) } else { None },
            starburst: slot("cache starburst", pattern),
            glare: slot("cache glare", pattern),
            contamination: slot("cache contamination", pattern),
            edge_scatter: slot("cache edgeScatter", pattern),
        };
        let post = lensed_pack::pack::capture_stages(&mut PackCache::default(), &input, &["starburst", "glare", "contamination", "edgeScatter"])
            .expect("capture stages");
        assert!(post.starburst.is_some() && post.glare.is_some(), "{name}: the post layers are packed at gain 1");
        let captured = engine.capture(&slots, &["plate", "primary", "ghosts", "starburst", "glare", "contamination", "edgeScatter"], &post).expect("capture");
        assert_eq!(captured.plate, has_plate, "{name}: the plate layer");
        let contamination = input.rig.contamination.gain;
        let frame = PresentFrame { plate: captured.plate, number: 3, gains: [0.5, 2.0, contamination, 0.0], sensor: None };
        engine.present(&view, None, &slots, &frame).expect("present");
        let presented = engine.readback_presented(exposure).expect("readback");

        assert_eq!((direct.width, direct.height), (presented.width, presented.height));
        let ((ds, dp), (ps, pp)) = (stats(&direct.data), stats(&presented.data));
        println!("{name}: direct sum {ds:e} peak {dp:e}, presented sum {ps:e} peak {pp:e}, relative {:.2e} and {:.2e}", relative(ds, ps), relative(dp, pp));
        assert!(ds > 0.0, "{name}: the frame is not black");
        assert!(
            relative(ds, ps) <= TOLERANCE && relative(dp, pp) <= TOLERANCE,
            "{name}: presented sum {ps:e} peak {pp:e} against direct sum {ds:e} peak {dp:e}"
        );

        // The post layers follow the gains of the present: without them the frame loses the starburst and the glare.
        engine.present(&view, None, &slots, &PresentFrame { gains: [0.0; 4], ..frame }).expect("present");
        let bare = stats(&engine.readback_presented(exposure).expect("readback").data);
        assert!(bare.0 < ps * (1.0 - TOLERANCE), "{name}: sum {:e} without the post layers against {ps:e} with them", bare.0);
    }
}

// The gain of a post layer reaches the copy pass as data: presents at many starburst gains on an engine with rgba16float layers make one pipeline per target format, and the same gain gives the same frame again within TOLERANCE (the sensor stages after the copies do not add in a fixed order).
#[test]
fn post_gains_on_float16_slots_make_no_new_pipelines() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let mut engine = Engine::new(EngineOptions { device: lensed_gpu::gpu::DeviceOptions { force_f16: true }, ..Default::default() }).expect("engine");
    assert_eq!(engine.gpu().layer_format, wgpu::TextureFormat::Rgba16Float, "the engine draws rgba16float layers");
    let input = gate::scene("emitter", &raw, &STAGES, 512, 3).expect("gate scene");
    let scene = lensed_pack::pack_scene(&input).expect("pack");
    let exposure = scene.render.exposure;
    let (sensor, ghost, pattern) = (scene.layer_size(), scene.ghost_layer_size(), scene.pattern_layer_size());
    engine.set_scene(scene).expect("set scene");
    let view = View::default();
    engine.render(&view).expect("render");
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let half = wgpu::TextureFormat::Rgba16Float;
    let slot = |label: &str, size: [u32; 2]| Some(CacheSlot { texture: engine.gpu().texture(label, size, half, usage), scale: 1.0 });
    let slots = CacheSlots {
        primary: slot("cache primary", sensor),
        ghosts: slot("cache ghosts", ghost),
        starburst: slot("cache starburst", pattern),
        ..Default::default()
    };
    let post = lensed_pack::pack::capture_stages(&mut PackCache::default(), &input, &["starburst"]).expect("capture stages");
    engine.capture(&slots, &["primary", "ghosts", "starburst"], &post).expect("capture");
    let mut sums = Vec::new();
    let mut first = None;
    for i in 0..20 {
        let gain = 0.25 + 0.1 * i as f64;
        let frame = PresentFrame { plate: false, number: 3, gains: [gain, 0.0, 0.0, 0.0], sensor: None };
        engine.present(&view, None, &slots, &frame).expect("present");
        let data = engine.readback_presented(exposure).expect("readback").data;
        if i == 0 {
            first = Some(data.clone());
        }
        sums.push(stats(&data).0);
    }
    let pipelines = engine.playback_pipelines();
    println!("pipelines {pipelines}, sums {:e} to {:e}", sums[0], sums[19]);
    assert!(pipelines <= 2, "{pipelines} copy pipelines after 20 gains, expected one per target format");
    assert!(sums.windows(2).all(|w| w[1] > w[0]), "the frame grows with the starburst gain: {sums:?}");
    engine.present(&view, None, &slots, &PresentFrame { plate: false, number: 3, gains: [0.25, 0.0, 0.0, 0.0], sensor: None }).expect("present");
    let again = engine.readback_presented(exposure).expect("readback").data;
    let ((fs, fp), (gs, gp)) = (stats(&first.expect("first frame")), stats(&again));
    println!("first gain again: sum {:.2e}, peak {:.2e} relative", relative(fs, gs), relative(fp, gp));
    assert!(relative(fs, gs) <= TOLERANCE && relative(fp, gp) <= TOLERANCE, "the first gain gives the same frame again: sum {gs:e} against {fs:e}");
}
