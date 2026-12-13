// A session whose engine's device is lost makes a new engine on a new device at its next render, and draws the same.
// Opens GPU devices; the test runs alone in this binary, since it marks the shared device lost.

use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::SceneInput;
use lensed_session::{Session, Space, ViewSettings};

// The scene with the sensor noise and grain off.
// A noise or grain sample is quantized, so the last-bit differences of two draws (DRAWS) move a few samples by a whole quantum; without them two draws differ by those last bits alone.
fn quiet(mut input: SceneInput) -> SceneInput {
    input.rig.sensor.noise.enabled = false;
    input.rig.sensor.grain.enabled = false;
    input
}

#[test]
fn a_lost_device_is_replaced_at_the_next_render() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    let input = quiet(gate::scene("plate", &raw, &STAGE_FLAGS, 24, 3).unwrap());
    let view = ViewSettings { layers: Some(vec!["composite".to_string()]), ..Default::default() };
    let draw = |s: &mut Session| {
        s.set_rig_json(&input.rig.to_json()).unwrap();
        let p = input.plate.as_ref().unwrap();
        s.set_plate(p.width, p.height, 3, Some(&p.data), Space::Rec709).unwrap();
        s.set_emitters(input.emitters.clone());
        s.set_frame(input.frame).unwrap();
        s.release_layers();
        s.render(&view, &|| false).unwrap();
        s.layer("composite").unwrap().data.clone()
    };
    let mut s = Session::new(None, false).unwrap();
    let first = draw(&mut s);
    // Twelve draws, two on each of six engines of their own, give the tolerance: 1.25 times their largest pairwise difference (the blend order of atomically compacted cell lists and the mesh skip of a second draw vary, see tests/pool.rs).
    let mut draws = vec![first.clone()];
    for _ in 0..6 {
        let mut other = Session::new(None, false).unwrap();
        draws.push(draw(&mut other));
        draws.push(draw(&mut other));
    }
    let peak = first.iter().map(|v| v.abs() as f64).fold(0.0, f64::max);
    let diff = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max);
    let mut spread = 0.0f64;
    for i in 0..draws.len() {
        for j in i + 1..draws.len() {
            spread = spread.max(diff(&draws[i], &draws[j]));
        }
    }
    let tol = (1.25 * spread).max(1e-6 * peak);

    let old = s.engine_handle().gpu().unwrap();
    old.mark_lost();
    let again = draw(&mut s);
    let new = s.engine_handle().gpu().unwrap();
    assert!(!new.same_device(&old), "the session kept the lost device");
    // The nearest of the reference draws: a reordering of the blends lies within their spread from one of them.
    let nearest = draws.iter().map(|d| diff(&again, d)).fold(f64::INFINITY, f64::min);
    assert!(nearest <= tol, "a render on the new device differs by {nearest:.3e}");
    assert_eq!(s.counts().uploads, 2, "the scene was not uploaded to the new engine");
}
