// The native viewport path (docs/APP.md, Native viewport) on the Double Gauss of lenses/ at its 1920 by 1280 sensor with the default test emitter of core/scene.js (8, 4 degrees, radiance 20000, radius 0.1 degrees), displayed at 1200 by 800.
// Scene changes pack the scene incrementally; view changes (exposure, layer gains, display size) draw the packed scene again without packing.
// Draft frames draw the ghost layers at the next lower ghost scale, and the first full quality frame after them is the frame drawn before them.
// A scene reached through a sequence of edits draws the frame of the same scene packed from nothing.
// Two draws of one packed scene may differ by one code value on a few pixels, since the GPU accumulates the ghost cells in no fixed order, so frames are compared within one code value.
// The frame times printed are those of Renderer::view_frame, the code the frame server and lensed_view_frame run, without the transfer to the page.
// The frame server answers a GET with the frame's bytes and refuses a path without its token.

use std::path::PathBuf;
use std::time::Instant;

use app_lib::native::render::Renderer;
use app_lib::native::viewport::{FRAME_HEADER_BYTES, ScenePatch, ViewRequest};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rig() -> Value {
    let text = std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).expect("lenses/dgauss.50mm.json");
    serde_json::from_str(&text).unwrap()
}

// The emitter the sources pane makes of a manual test emitter (manualEmitter in core/sources.js, manual_emitter in lensed-pack).
fn emitter(x_deg: f64, y_deg: f64) -> Value {
    let e = lensed_pack::document::manual_emitter(x_deg, y_deg, 20000.0, 0.1, 1e9);
    serde_json::to_value(&e).unwrap()
}

// `n` test emitters on a grid of 32 columns half a degree apart, the first at (8, 4) degrees.
fn emitters(n: usize, dx: f64) -> Vec<Value> {
    (0..n).map(|i| emitter(8.0 - (i % 32) as f64 * 0.5 - dx, 4.0 - (i / 32) as f64 * 0.5)).collect()
}

fn view(exposure: f64) -> ViewRequest {
    serde_json::from_value(
        json!({ "exposure": exposure, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": 1200, "height": 800 }),
    )
    .unwrap()
}

fn patch(v: Value) -> ScenePatch {
    serde_json::from_value(v).unwrap()
}

fn renderer_with(list: Vec<Value>, rig: Value) -> Option<Renderer> {
    let mut r = Renderer::new(repo());
    r.viewport.set_scene(&patch(json!({ "rig": rig, "emitters": list, "frame": 1 }))).expect("scene");
    match r.view_frame(&view(0.0)) {
        Ok(_) => Some(r),
        Err(e) => {
            println!("skipped: the native engine did not start ({})", e.message);
            None
        }
    }
}

fn renderer() -> Option<Renderer> {
    renderer_with(vec![emitter(8.0, 4.0)], rig())
}

// Asserts that two frames agree within one code value everywhere, with at most 0.1 percent of the bytes differing at all.
fn same_frame(a: &[u8], b: &[u8], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: frame sizes");
    let differing = a.iter().zip(b).filter(|(x, y)| x != y).count();
    let worst = a.iter().zip(b).map(|(&x, &y)| x.abs_diff(y)).max().unwrap_or(0);
    assert!(worst <= 1 && differing * 1000 <= a.len(), "{what}: {differing} bytes differ, by up to {worst}");
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

// Times an exposure scrub, an emitter drag, and a layer toggle with `n` emitters.
fn interactions(n: usize) {
    let Some(mut r) = renderer_with(emitters(n, 0.0), rig()) else { return };
    let first = r.view_frame(&view(0.0)).unwrap();
    assert!(!first.packed, "an unchanged scene is not packed again");

    let mut times = vec![];
    for k in 0..30 {
        let t = Instant::now();
        let f = r.view_frame(&view(-2.0 + k as f64 * 0.1)).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        assert!(!f.packed);
    }
    println!("{n} emitters, exposure scrub: median {:.1} ms", median(times));

    let (mut times, mut pack, mut upload) = (vec![], vec![], vec![]);
    for k in 0..30 {
        let mut list = emitters(n, 0.0);
        list[0] = emitter(8.0 - k as f64 * 0.05, 4.0);
        let t = Instant::now();
        r.viewport.set_scene(&patch(json!({ "emitters": list }))).unwrap();
        let mut v = view(0.0);
        v.draft = true;
        let f = r.view_frame(&v).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        pack.push(f.pack_ms as f64);
        upload.push(f.upload_ms as f64);
        assert!(f.packed);
    }
    println!("{n} emitters, emitter drag (draft): median {:.1} ms (pack {:.1} ms, upload {:.1} ms)", median(times), median(pack), median(upload));

    let mut times = vec![];
    for k in 0..20 {
        let mut doc = rig();
        doc["render"]["ghosts"] = json!(k % 2 == 1);
        let t = Instant::now();
        r.viewport.set_scene(&patch(json!({ "rig": doc }))).unwrap();
        let f = r.view_frame(&view(0.0)).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        assert!(f.packed);
    }
    println!("{n} emitters, layer toggle: median {:.1} ms {:?}", median(times.clone()), times.iter().map(|t| t.round()).collect::<Vec<_>>());
}

#[test]
fn interactions_with_one_emitter() {
    interactions(1);
}

#[test]
fn interactions_with_512_emitters() {
    interactions(512);
}

#[test]
fn view_changes_draw_without_packing() {
    let Some(mut r) = renderer() else { return };
    let first = r.view_frame(&view(0.0)).unwrap();
    assert_eq!((first.width, first.height), (1200, 800));
    assert_eq!(first.rgba.len(), 1200 * 800 * 4);
    assert!(!first.packed, "an unchanged scene is not packed again");
    let bytes = first.to_bytes();
    assert_eq!(&bytes[0..4], b"VGF1");
    assert_eq!(bytes.len(), FRAME_HEADER_BYTES + first.rgba.len());
    let brighter = r.view_frame(&view(2.0)).unwrap();
    assert!(!brighter.packed);
    let sum = |f: &[u8]| f.iter().map(|&b| b as u64).sum::<u64>();
    assert!(sum(&brighter.rgba) > sum(&first.rgba), "two stops brighten the frame");
    let mut v = view(0.0);
    v.layer_gains.primary = 0.0;
    let f = r.view_frame(&v).unwrap();
    assert!(!f.packed);
    assert!(sum(&f.rgba) < sum(&first.rgba), "the primary layer's gain darkens the frame");
}

#[test]
fn draft_frames_restore_the_full_frame() {
    // The page sends a drafted rig (here a lower ghost scale) as a scene change and the authored rig again at rest; the draft flag of the view only labels the frame.
    let Some(mut r) = renderer() else { return };
    let full = r.view_frame(&view(4.0)).unwrap();
    let mut drafted = rig();
    drafted["render"]["ghostScale"] = json!(0.5);
    r.viewport.set_scene(&patch(json!({ "rig": drafted }))).expect("drafted rig");
    let mut v = view(4.0);
    v.draft = true;
    let draft = r.view_frame(&v).unwrap();
    assert!(draft.packed && draft.draft, "the drafted rig packs the scene");
    assert!(!r.view_frame(&v).unwrap().packed, "a second draft frame draws the draft scene again");
    assert!(draft.rgba != full.rgba, "the draft frame draws its ghosts at a lower resolution");
    r.viewport.set_scene(&patch(json!({ "rig": rig() }))).expect("authored rig");
    let rest = r.view_frame(&view(4.0)).unwrap();
    assert!(rest.packed && !rest.draft);
    same_frame(&rest.rgba, &full.rgba, "the frame at rest is the full quality frame");
}

#[test]
fn edited_scene_draws_as_packed_from_nothing() {
    let Some(mut r) = renderer() else { return };
    for k in 0..5 {
        r.viewport.set_scene(&patch(json!({ "emitters": [emitter(8.0 - k as f64 * 0.3, 4.0), emitter(-3.0, 2.0)] }))).unwrap();
        r.view_frame(&view(0.0)).unwrap();
    }
    let mut doc = rig();
    doc["iris"]["fNumber"] = json!(4.0);
    r.viewport.set_scene(&patch(json!({ "rig": doc.clone() }))).unwrap();
    let edited = r.view_frame(&view(1.0)).unwrap();
    let Some(mut fresh) = renderer_with(vec![emitter(8.0 - 4.0 * 0.3, 4.0), emitter(-3.0, 2.0)], doc) else { return };
    let packed = fresh.view_frame(&view(1.0)).unwrap();
    same_frame(&edited.rgba, &packed.rgba, "the incrementally packed scene");
}

#[test]
fn readback_follows_the_view_gains() {
    let Some(mut r) = renderer() else { return };
    let (all, image) = r.view_readback(&view(0.0), 0.0).unwrap();
    assert!(image.is_some());
    assert_eq!((all.width, all.height), (1920, 1280));
    assert!(all.peak > 0.0 && all.sum > 0.0);
    let (again, image) = r.view_readback(&view(0.0), 0.0).unwrap();
    assert!(image.is_none() && again.sum == all.sum, "the same readback again returns the last result");
    let mut ghosts_only = view(0.0);
    ghosts_only.layer_gains.primary = 0.0;
    let (ghosts, _) = r.view_readback(&ghosts_only, 0.0).unwrap();
    assert!(ghosts.sum > 0.0 && ghosts.sum < all.sum, "the primary layer's gain leaves the ghosts: {} of {}", ghosts.sum, all.sum);
    // Exposure scales the primary and ghost layers; there is no plate here.
    let (up, _) = r.view_readback(&view(0.0), 1.0).unwrap();
    assert!((up.sum / all.sum - 2.0).abs() < 1e-4, "one stop doubles the sum: {} and {}", up.sum, all.sum);
}

// One GET on the frame server, returning the status line and the body.
fn get(port: u16, path: &str) -> (String, Vec<u8>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut r = BufReader::new(s);
    let mut status = String::new();
    r.read_line(&mut status).unwrap();
    let mut length = 0;
    loop {
        let mut h = String::new();
        r.read_line(&mut h).unwrap();
        if h == "\r\n" {
            break;
        }
        if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).unwrap();
    (status.trim().to_string(), body)
}

#[test]
fn frame_server_answers_with_frames() {
    let Some(r) = renderer() else { return };
    let progress = r.viewport.progress();
    let server = app_lib::native::frame_server::start(std::sync::Arc::new(std::sync::Mutex::new(r)), progress).unwrap();
    let view = r#"{"exposure":0,"width":600,"height":400}"#;
    let query: String = view.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let (status, body) = get(server.port, &format!("/frame/{}?view={query}", server.token));
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(&body[0..4], b"VGF1");
    assert_eq!(u32::from_le_bytes(body[4..8].try_into().unwrap()), 600);
    assert_eq!(body.len(), FRAME_HEADER_BYTES + 600 * 400 * 4);
    let (status, _) = get(server.port, &format!("/frame/wrong?view={query}"));
    assert_eq!(status, "HTTP/1.1 404 Not Found");
    // The progress route reports the frame drawn: one frame begun, and idle once it was answered.
    let (status, body) = get(server.port, &format!("/progress/{}", server.token));
    assert_eq!(status, "HTTP/1.1 200 OK");
    let report: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["frame"], 1);
    assert_eq!(report["phase"], "");
    assert!(report["seq"].is_null(), "a GET frame carries no frame number");
    let (status, _) = get(server.port, "/progress/wrong");
    assert_eq!(status, "HTTP/1.1 404 Not Found");
}
