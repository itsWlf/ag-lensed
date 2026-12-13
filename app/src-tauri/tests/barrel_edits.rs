// The native viewport redraws on every edit of the barrel's surface (lens.barrel, core/wallsurface.js): grooves on, off, and on again, then a waviness and a deeper groove, on the Nikon E 135 with one source at (12, 5) degrees where the barrel's wall paths reach the frame.
// The rig carries overrides of groove order paths, as the layer panel writes them for every drawn ghost; their ids ("w-n:+m") once failed validation, so no frame was drawn after the grooves were turned on.
// Two packs of one scene may differ by a code value on a few pixels (the GPU accumulates the ghost cells in no fixed order), so a return to an earlier scene is compared within 1e-6 of the frame sum.
use std::path::PathBuf;

use app_lib::native::render::Renderer;
use app_lib::native::viewport::{ScenePatch, ViewRequest};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn view() -> ViewRequest {
    serde_json::from_value(
        json!({ "exposure": 0, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": 960, "height": 640 }),
    )
    .unwrap()
}

fn patch(v: Value) -> ScenePatch {
    serde_json::from_value(v).unwrap()
}

fn sum(rgba: &[u8]) -> f64 {
    rgba.iter().map(|&x| x as f64).sum()
}

#[test]
fn barrel_surface_edits_redraw() {
    let text = std::fs::read_to_string(repo().join("lenses/nikon-e-tele-1979.135mm.json")).unwrap();
    let base: Value = serde_json::from_str(&text).unwrap();
    let with = |b: Value| {
        let mut r = base.clone();
        r["lens"]["barrel"] = b;
        r["ghosts"]["overrides"] = json!({ "w-1:+1": { "gain": 1 }, "w-2:-1": { "enabled": true } });
        r
    };
    let e = serde_json::to_value(lensed_pack::document::manual_emitter(12.0, 5.0, 20000.0, 0.1, 1e9)).unwrap();
    let mut r = Renderer::new(repo());
    let frame = |r: &mut Renderer, rig: Value| -> Option<f64> {
        r.viewport.set_scene(&patch(json!({ "rig": rig, "emitters": [e.clone()], "frame": 1 }))).expect("scene");
        match r.view_frame(&view()) {
            Ok(f) => Some(sum(&f.rgba)),
            Err(err) if err.message.contains("adapter") => None,
            Err(err) => panic!("frame: {}", err.message),
        }
    };
    let barrel = |depth: f64, wavy: f64| json!({ "enabled": true, "clearanceMm": 0.25, "grooveDepthUm": depth, "wavinessRad": wavy, "wavinessMm": 0.8 });
    let Some(a) = frame(&mut r, with(barrel(0.3, 0.0))) else {
        println!("skipped: the native engine did not start");
        return;
    };
    let b = frame(&mut r, with(barrel(0.0, 0.0))).unwrap();
    let c = frame(&mut r, with(barrel(0.3, 0.0))).unwrap();
    let d = frame(&mut r, with(barrel(0.3, 0.03))).unwrap();
    let f = frame(&mut r, with(barrel(1.0, 0.03))).unwrap();
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-6 * x.max(y);
    assert!(!close(a, b), "grooves off changes the frame ({a} against {b})");
    assert!(close(a, c), "grooves on again draws the first frame ({a} against {c})");
    assert!(!close(c, d), "a waviness changes the frame ({c} against {d})");
    assert!(!close(d, f), "a deeper groove changes the frame ({d} against {f})");
}
