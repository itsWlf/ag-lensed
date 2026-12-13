// The layer cache through a session's display and readback, the viewport's path (docs/RENDERING.md, Stage order and the layer cache): an edit runs only the stages that read it and the finishing stages, a frame drawn from the cache has the picture a frame drawn from nothing has, and an edit of the finishing stages alone takes a short time.
// Every test here opens a GPU device.

use std::time::Instant;

use lensed_gpu::{Trim, View};
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::{DepthPlateImage, SceneInput};
use lensed_session::{Session, Space};

// The time an edit of the finishing stages alone may take, pack, upload, and frame together, at 480 by 270.
const FINISHING_MS: f64 = 1500.0;

// Full draws of a scene that give the tolerance of a comparison (render_cache.rs: the cell lists and bloom tiles are compacted with atomic counters, so the last bits of the sums change from draw to draw).
const DRAWS: usize = 4;
const MARGIN: f64 = 1.25;

// The Double Gauss with the barrel, the hood, an inked edge finish, the depth of field on a flat depth plate, the window plate with its emitters, and every gate stage, at 480 by 270, without noise and grain, whose quantized samples would make two draws differ by whole steps.
fn scene() -> (SceneInput, DepthPlateImage) {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(480);
    raw["sensor"]["rows"] = serde_json::json!(270);
    raw["lens"]["barrel"] = serde_json::json!({ "enabled": true });
    raw["lens"]["hood"] = serde_json::json!({ "enabled": true });
    raw["lens"]["edgeFinish"] = serde_json::json!("inked");
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "preview" });
    let mut input = gate::scene("plate", &raw, &STAGE_FLAGS, 24, 3).expect("scene");
    input.rig.sensor.noise.enabled = false;
    input.rig.sensor.grain.enabled = false;
    let (w, h) = (48u32, 27u32);
    let n = (w * h) as usize;
    let depth = DepthPlateImage { width: w, height: h, layers: 1, rgba: vec![0.5; 4 * n], depth_mm: vec![3000.0; n] };
    (input, depth)
}

fn session(input: &SceneInput, depth: &DepthPlateImage) -> Session {
    let mut s = Session::new(None, false).unwrap();
    s.set_rig_json(&input.rig.to_json()).unwrap();
    let p = input.plate.as_ref().unwrap();
    s.set_plate(p.width, p.height, 3, Some(&p.data), Space::Rec709).unwrap();
    s.set_depth_plate(Some(depth.clone()));
    s.set_emitters(input.emitters.clone());
    s.set_frame(input.frame).unwrap();
    s
}

fn view(exposure: f64) -> View {
    View { exposure: Some(exposure), ..Default::default() }
}

// A display frame of the view, as the viewport draws one.
fn display(s: &mut Session, v: &View) {
    s.display(v, [240, 135]).unwrap();
}

// The linear composite (the response image while the response is on) of the frame the layers hold.
fn readback(s: &mut Session, v: &View) -> Vec<f32> {
    s.readback(v, v.exposure.unwrap_or(0.0)).unwrap().data
}

// Adds `patch` to the merge patch the session holds (Session::patch_rig sets one patch, so each edit is merged into the edits before it).
fn edit(s: &mut Session, held: &mut serde_json::Value, patch: &str) {
    fn merge(a: &mut serde_json::Value, b: &serde_json::Value) {
        match (a, b) {
            (serde_json::Value::Object(x), serde_json::Value::Object(y)) => {
                for (k, v) in y {
                    merge(x.entry(k.clone()).or_insert(serde_json::Value::Null), v);
                }
            }
            (a, b) => *a = b.clone(),
        }
    }
    merge(held, &serde_json::from_str(patch).unwrap());
    s.patch_rig(&held.to_string()).unwrap();
}

// The stages that ran during `f`.
fn ran(s: &mut Session, f: impl FnOnce(&mut Session)) -> Vec<&'static str> {
    let before = s.stage_runs();
    f(s);
    let after = s.stage_runs();
    before.iter().zip(&after).filter(|(a, b)| b.1 > a.1).map(|(a, _)| a.0).collect()
}

fn max_diff(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max)
}

// Draws of the scene the session holds from nothing: the layer cache and the scene released before each.
fn full_draws(s: &mut Session, v: &View) -> Vec<Vec<f32>> {
    (0..DRAWS)
        .map(|_| {
            s.trim(Trim::Scene);
            readback(s, v)
        })
        .collect()
}

// Checks that `cached` lies within the spread of the full draws of the scene from one of them.
fn same_picture(cached: &[f32], draws: &[Vec<f32>], what: &str) {
    let mut spread = 0.0f64;
    for i in 0..draws.len() {
        for j in i + 1..draws.len() {
            spread = spread.max(max_diff(&draws[i], &draws[j]));
        }
    }
    let peak = draws[0].iter().map(|v| v.abs() as f64).fold(0.0, f64::max);
    let tol = (MARGIN * spread).max(1e-6 * peak);
    let nearest = draws.iter().map(|d| max_diff(cached, d)).fold(f64::INFINITY, f64::min);
    eprintln!("{what}: {nearest:.3e} from the nearest full draw, tolerance {tol:.3e}");
    assert!(nearest <= tol, "{what}: the frame drawn from the layer cache differs from a full draw by {nearest:.3e}, over {tol:.3e}");
}

const FINISHING: [&str; 3] = ["sensorDust", "sensorStage", "response"];
const PLATE: [&str; 3] = ["plate", "depthOfField", "lensBlur"];
const TRACE: [&str; 2] = ["primary", "ghosts"];
const PATTERN: [&str; 4] = ["starburst", "glare", "dust", "edgeScatter"];

#[test]
fn an_edit_runs_only_the_stages_that_read_it() {
    let (input, depth) = scene();
    let mut s = session(&input, &depth);
    let v = view(0.0);
    let all = ran(&mut s, |s| display(s, &v));
    assert_eq!(all.len(), 12, "the first frame ran {all:?}");

    // Each edit as the viewport makes it: a rig patch, then a display frame; the stages it may run and those it must run.
    let edits: [(&str, &str, Vec<&str>, Vec<&str>); 7] = [
        ("response", r#"{"sensor": {"highlights": {"desaturation": 0.5}}}"#, vec!["response"], vec!["response"]),
        ("bloom", r#"{"sensor": {"bloom": {"gain": 0.05}}}"#, FINISHING.to_vec(), FINISHING.to_vec()),
        ("starburst size", r#"{"starburst": {"size": 20}}"#, [&PATTERN[..], &FINISHING[..]].concat(), vec!["starburst", "response"]),
        ("lens blur mix", r#"{"lensBlur": {"mix": 0.5}}"#, [&PLATE[..], &FINISHING[..]].concat(), vec!["plate", "response"]),
        ("depth of field", r#"{"depthOfField": {"quality": "low"}}"#, [&PLATE[..], &FINISHING[..]].concat(), vec!["depthOfField", "response"]),
        ("ghost grid", r#"{"ghosts": {"gridSize": 64}}"#, [&TRACE[..], &FINISHING[..]].concat(), vec!["ghosts", "response"]),
        ("ghost layer off", r#"{"render": {"ghosts": false}}"#, [&["ghosts"][..], &FINISHING[..]].concat(), vec!["ghosts", "response"]),
    ];
    let mut held = serde_json::json!({});
    for (what, patch, may, must) in edits {
        edit(&mut s, &mut held, patch);
        let t = Instant::now();
        let stages = ran(&mut s, |s| display(s, &v));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!("{what}: {ms:.0} ms, ran {stages:?}");
        assert!(stages.iter().all(|x| may.contains(x)), "{what} ran {stages:?}");
        assert!(must.iter().all(|x| stages.contains(x)), "{what} did not run {must:?}: {stages:?}");
        if what == "response" || what == "bloom" {
            assert!(ms < FINISHING_MS, "{what} took {ms:.0} ms");
        }
    }

    // An exposure change of the view runs the response alone.
    let stages = ran(&mut s, |s| display(s, &view(1.0)));
    assert_eq!(stages, vec!["response"], "exposure");
    // An emitter drag keeps the plate group's layer.
    let mut moved = input.emitters.clone();
    moved[0].dir[0] += 0.01;
    s.set_emitters(moved);
    let stages = ran(&mut s, |s| display(s, &v));
    assert!(stages.iter().all(|x| !PLATE.contains(x)), "an emitter drag ran {stages:?}");
    assert!(stages.contains(&"primary"), "an emitter drag did not trace: {stages:?}");
}

#[test]
fn a_frame_from_the_layer_cache_has_the_picture_of_a_full_draw() {
    let (input, depth) = scene();
    let mut s = session(&input, &depth);
    let v = view(0.0);
    readback(&mut s, &v);
    let edits: [(&str, &str); 8] = [
        ("response", r#"{"sensor": {"highlights": {"desaturation": 0.5}}}"#),
        ("bloom", r#"{"sensor": {"bloom": {"gain": 0.05}}}"#),
        ("starburst size", r#"{"starburst": {"size": 20}}"#),
        ("lens blur mix", r#"{"lensBlur": {"mix": 0.5}}"#),
        ("depth of field", r#"{"depthOfField": {"quality": "low"}}"#),
        ("ghost grid", r#"{"ghosts": {"gridSize": 64}}"#),
        ("ghost layer off", r#"{"render": {"ghosts": false}}"#),
        ("starburst gain", r#"{"starburst": {"gain": 0.3}}"#),
    ];
    let mut held = serde_json::json!({});
    for (what, patch) in edits {
        edit(&mut s, &mut held, patch);
        let cached = readback(&mut s, &v);
        let draws = full_draws(&mut s, &v);
        same_picture(&cached, &draws, what);
    }
    // The response alone after the sensor stage ran on the layers in place: the second readback runs the response alone.
    edit(&mut s, &mut held, r#"{"sensor": {"highlights": {"desaturation": 0.25}}}"#);
    readback(&mut s, &v);
    edit(&mut s, &mut held, r#"{"sensor": {"highlights": {"desaturation": 0.75}}}"#);
    let cached = readback(&mut s, &v);
    let draws = full_draws(&mut s, &v);
    same_picture(&cached, &draws, "response after the response");
}
