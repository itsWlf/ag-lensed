// The wave image is cut by the hood's opening, the rims, and the barrel's walls as the direct path's meshes are: the same light at the same place.
// The emitter gate scene at 480 by 320 pixels on the Double Gauss at f/2.8, its emitter moved to 15 degrees off axis, with the barrel on and a hood 60 mm long whose opening clears 10 degrees past the first surface's rim, is drawn with PackOptions::wave off and on, focused at 1e9 mm and at 600 mm.
// The hood must take at least 10 percent of the emitter's light, the primary layer's sum with the wave image must be within 4 percent of the sum with the meshes, and its centroid within one pixel of theirs.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{gate, pack_scene, SceneInput};

const COLS: usize = 480;
const ROWS: usize = 320;

fn scene(focus_mm: f64, wave: bool) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(COLS);
    raw["sensor"]["rows"] = serde_json::json!(ROWS);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["iris"]["fNumber"] = serde_json::json!(2.8);
    let rim = raw["lens"]["surfaces"][0]["semiDiameter"].as_f64().unwrap();
    raw["lens"]["hood"] = serde_json::json!({ "enabled": true, "lengthMm": 60.0, "openingRadiusMm": rim + 60.0 * 10f64.to_radians().tan() });
    raw["lens"]["barrel"] = serde_json::json!({ "enabled": true });
    let mut input = gate::scene("emitter", &raw, &[], 1, 3).expect("gate scene");
    input.rig.render.ghosts = false;
    input.rig = input.rig.normalize().expect("normalized rig");
    // The emitter's direction turned out to 15 degrees from the axis, along its own azimuth.
    let e = &mut input.emitters[0];
    let off = e.dir[0].hypot(e.dir[1]);
    let k = 15f64.to_radians().tan() / (off / -e.dir[2]);
    let d = [e.dir[0] * k, e.dir[1] * k, e.dir[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    e.dir = [d[0] / len, d[1] / len, d[2] / len];
    input.options.wave = wave;
    input
}

// The sum of the primary layer and its centroid in pixels.
fn primary(engine: &mut Engine, input: &SceneInput) -> (f64, [f64; 2]) {
    engine.set_scene(pack_scene(input).expect("pack")).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&["primary".to_string()], false)).expect("read_layers");
    let floats = set.layers[0].floats();
    let channels = floats.len() / (COLS * ROWS);
    let (mut sum, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for (i, p) in floats.chunks(channels).enumerate() {
        let v: f64 = p[..3].iter().map(|&v| v as f64).sum();
        sum += v;
        cx += v * (i % COLS) as f64;
        cy += v * (i / COLS) as f64;
    }
    (sum, [cx / sum, cy / sum])
}

#[test]
fn the_hood_and_the_walls_cut_the_wave_image_as_they_cut_the_meshes() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    let probe = scene(1e9, false);
    let pass = probe.rig.lens.hood_pass_fraction(&probe.emitters[0].dir);
    println!("the hood passes {pass:.3} of the emitter's light");
    assert!(pass < 0.9, "the hood passes {pass} of the light, too little vignetting to test");
    for focus in [1e9, 600.0] {
        let (mesh, at_mesh) = primary(&mut engine, &scene(focus, false));
        let (wave, at_wave) = primary(&mut engine, &scene(focus, true));
        let ratio = wave / mesh;
        let moved = (at_wave[0] - at_mesh[0]).hypot(at_wave[1] - at_mesh[1]);
        println!("focus {focus} mm: the wave image holds {ratio:.4} of the meshes' light, {moved:.3} pixels from their centroid ({at_mesh:?})");
        assert!(mesh > 0.0, "focus {focus}: the meshes draw nothing");
        assert!((ratio - 1.0).abs() < 0.04, "focus {focus}: the wave image holds {ratio:.4} of the meshes' light");
        assert!(moved < 1.0, "focus {focus}: the wave image lies {moved:.3} pixels from the meshes' centroid");
    }
}

// The Canon FD 50 mm f/1.2 L of US 4,364,644 wide open, an emitter 12.7 degrees off axis, focused at 900 mm: the wave image's frame holds the whole vignetted image, as the meshes draw it, even where the aberrations ask for a finer pupil than the largest grid gives.
#[test]
fn a_strongly_aberrated_image_keeps_its_whole_frame() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let canon = |wave: bool| {
        let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/patents/photo/US004364644_Example01P.json")).unwrap()).unwrap();
        raw["sensor"]["cols"] = serde_json::json!(COLS);
        raw["sensor"]["rows"] = serde_json::json!(ROWS);
        raw["sensor"]["z"] = serde_json::json!("auto");
        raw["sensor"]["focusDistanceMm"] = serde_json::json!(900.0);
        let mut input = gate::scene("emitter", &raw, &[], 1, 3).expect("gate scene");
        input.rig.render.ghosts = false;
        input.rig = input.rig.normalize().expect("normalized rig");
        let a = 12.7f64.to_radians();
        let (sx, sy) = (150f64.to_radians().cos(), 150f64.to_radians().sin());
        let d = [a.tan() * sx, a.tan() * sy, -1.0];
        let l = (d[0] * d[0] + d[1] * d[1] + 1.0).sqrt();
        input.emitters[0].dir = [d[0] / l, d[1] / l, d[2] / l];
        input.emitters[0].angular_radius = 0.0;
        input.options.wave = wave;
        input
    };
    let (mesh, at_mesh) = primary(&mut engine, &canon(false));
    let (wave, at_wave) = primary(&mut engine, &canon(true));
    let ratio = wave / mesh;
    let moved = (at_wave[0] - at_mesh[0]).hypot(at_wave[1] - at_mesh[1]);
    println!("Canon 50 f/1.2, 12.7 degrees: the wave image holds {ratio:.4} of the meshes' light, {moved:.3} pixels from their centroid");
    assert!((ratio - 1.0).abs() < 0.04, "the wave image holds {ratio:.4} of the meshes' light");
    assert!(moved < 1.0, "the wave image lies {moved:.3} pixels from the meshes' centroid");
}
