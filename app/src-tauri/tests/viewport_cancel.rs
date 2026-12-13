// A full mode depth of field frame in flight in the native viewport is canceled by a later scene change (docs/APP.md, Native viewport; docs/ENGINE.md, Progress).
// The plate is one layer of 960 by 540 pixels, every pixel over depthOfField.exactThreshold with depthOfField.exactBlurPx 0, so a full mode frame traces every pixel one by one and runs for minutes.
// The frame server answers the canceled frame with 409 Conflict, and the frame posted with the change draws a draft frame within CANCEL_BOUND.
// The draft frame drawn after the cancel matches the same frame drawn by a new renderer within one code value, as two draws of one scene do (viewport_native.rs).
// While the full frame runs, the progress route counts finished exact chunks, rising through values between 0 and the plan.
// A change applied through view_change, as the lensed_view_scene command applies it, returns within CANCEL_BOUND too.
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_lib::native::render::Renderer;
use app_lib::native::viewport::{FRAME_HEADER_BYTES, ScenePatch, ViewRequest};
use exr::prelude::*;
use serde_json::{Value, json};

const W: usize = 960;
const H: usize = 540;

// The longest wait from a scene change to the draft frame it asks for: one exact chunk or kernel batch of the full frame, the cancel grace (lensed_core::progress::CANCEL_GRACE_MS), and a draft frame at 960 by 540, about 0.2 s together, with room for a loaded machine.
const CANCEL_BOUND: Duration = Duration::from_secs(5);

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// One layer at luminance 8 (twice exactThreshold, so every pixel goes to the exact splat in full mode) with a depth ramp from 1 m to 10 m across the frame.
fn write_layer(path: &Path) {
    let n = W * H;
    let lit = |i: usize| 8.0 + (i % 7) as f32 * 0.01;
    let channel = |name: &str, f: &dyn Fn(usize) -> f32| AnyChannel::new(name, FlatSamples::F32((0..n).map(f).collect()));
    let channels = vec![
        channel("R", &lit),
        channel("G", &lit),
        channel("B", &lit),
        channel("A", &|_| 1.0),
        channel("Z", &|i| 1.0 + 9.0 * (i % W) as f32 / W as f32),
    ];
    Image::from_layer(Layer::new((W, H), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(channels.into()))).write().to_file(path).unwrap();
}

fn rig(mode: &str) -> Value {
    let mut rig: Value = serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    rig["sensor"]["cols"] = json!(W);
    rig["sensor"]["rows"] = json!(H);
    rig["sensor"]["height"] = json!(36.0 * H as f64 / W as f64);
    rig["sensor"]["focusDistanceMm"] = json!(3000.0);
    rig["iris"]["fNumber"] = json!(4.0);
    rig["render"]["wavelengths"] = json!(3);
    rig["depthOfField"] = json!({ "enabled": true, "mode": mode, "nodePx": 64, "pupilSamples": 32, "exactThreshold": 4, "exactBlurPx": 0 });
    rig
}

fn view() -> ViewRequest {
    serde_json::from_value(json!({ "exposure": -3, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": W, "height": H })).unwrap()
}

fn view_json() -> Value {
    json!({ "exposure": -3, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": W, "height": H })
}

fn patch(v: Value) -> ScenePatch {
    serde_json::from_value(v).unwrap()
}

// A renderer with the plate's depth layer and the rig of `mode`, or None when the native engine does not start.
fn renderer(dir: &Path, mode: &str) -> Option<Renderer> {
    let mut r = Renderer::new(repo());
    r.viewport.set_scene(&patch(json!({ "rig": rig(mode), "emitters": [], "frame": 1 }))).expect("scene");
    r.viewport.set_depth(Some(json!({ "layers": [{ "path": dir.join("plate.exr").to_string_lossy() }], "depthUnit": "m" }))).expect("depth layer");
    match r.view_frame(&view()) {
        Ok(_) => Some(r),
        Err(e) => {
            println!("skipped: the native engine did not start ({})", e.message);
            None
        }
    }
}

// One request on the frame server, returning the status line and the body.
fn request(port: u16, method: &str, path: &str, body: &str) -> (String, Vec<u8>) {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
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
    let mut out = vec![0; length];
    r.read_exact(&mut out).unwrap();
    (status.trim().to_string(), out)
}

// Asserts that two frames agree within one code value everywhere, with at most 0.1 percent of the bytes differing at all.
fn same_frame(a: &[u8], b: &[u8], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: frame sizes");
    let differing = a.iter().zip(b).filter(|(x, y)| x != y).count();
    let worst = a.iter().zip(b).map(|(&x, &y)| x.abs_diff(y)).max().unwrap_or(0);
    println!("{what}: {differing} bytes differ, by up to {worst}");
    assert!(worst <= 1 && differing * 1000 <= a.len(), "{what}: {differing} bytes differ, by up to {worst}");
}

// Waits until the progress route reports the exact step of the depth of field stage with some chunks finished, and returns the (done, planned) readings seen, read every 50 ms for `span`.
fn watch_exact(port: u16, token: &str, span: Duration) -> Vec<(u64, u64)> {
    let t = Instant::now();
    let mut seen = vec![];
    while t.elapsed() < span {
        let (_, body) = request(port, "GET", &format!("/progress/{token}"), "");
        let r: Value = serde_json::from_slice(&body).unwrap();
        if r["stage"] == "depthOfField" && r["step"] == "exact" {
            assert_eq!(r["finished"], true, "the exact step counts finished chunks");
            seen.push((r["done"].as_u64().unwrap(), r["planned"].as_u64().unwrap()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    seen
}

#[test]
fn a_scene_change_cancels_a_full_frame_in_flight() {
    let dir = std::env::temp_dir().join(format!("lensed-app-cancel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_layer(&dir.join("plate.exr"));
    // The draft frame drawn cold, by a renderer that drew nothing else.
    let Some(mut cold) = renderer(&dir, "draft") else { return };
    let cold_frame = cold.view_frame(&view()).unwrap().rgba;
    drop(cold);

    let r = renderer(&dir, "draft").unwrap();
    let progress = r.viewport.progress();
    let renderer = Arc::new(Mutex::new(r));
    let server = app_lib::native::frame_server::start(renderer.clone(), progress.clone()).unwrap();
    let (port, token) = (server.port, server.token.clone());
    let session = "cancel-test";
    let post = move |seq: u64, scene: Value| {
        let body = json!({ "view": view_json(), "scene": scene, "session": session, "seq": seq }).to_string();
        let t = Instant::now();
        let (status, bytes) = request(port, "POST", &format!("/frame/{token}"), &body);
        (status, bytes, t.elapsed())
    };

    // Frame 1 switches to full mode and runs; its progress rises through the exact chunks.
    let full = std::thread::spawn({
        let post = post.clone();
        move || post(1, json!({ "rig": rig("full"), "version": 1, "session": session }))
    });
    let seen = watch_exact(port, &server.token, Duration::from_secs(4));
    assert!(seen.len() >= 3, "the exact step was read {} times", seen.len());
    assert!(seen.windows(2).all(|w| w[1].0 >= w[0].0 && w[1].1 == w[0].1), "the fraction never falls: {seen:?}");
    let (first, last) = (seen[0], *seen.last().unwrap());
    println!("exact chunks finished: {} to {} of {}", first.0, last.0, last.1);
    assert!(last.0 > first.0 && last.0 < last.1, "the fraction passes through values between 0 and 1: {seen:?}");

    // Frame 2 switches back to draft: frame 1 is canceled, and frame 2 is the draft frame.
    let (status, bytes, waited) = post(2, json!({ "rig": rig("draft"), "version": 2, "session": session }));
    let (full_status, _, full_ms) = full.join().unwrap();
    println!("full frame answered {full_status} after {:.2} s; draft frame {status} after {:.3} s", full_ms.as_secs_f64(), waited.as_secs_f64());
    assert_eq!(full_status, "HTTP/1.1 409 Conflict", "the full frame is canceled");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert!(waited < CANCEL_BOUND, "the draft frame came {:.2} s after the change", waited.as_secs_f64());
    same_frame(&bytes[FRAME_HEADER_BYTES..], &cold_frame, "the draft frame after the cancel against the cold draft frame");

    // A change applied as lensed_view_scene applies it returns within the bound while a full frame runs.
    let full = std::thread::spawn({
        let post = post.clone();
        move || post(3, json!({ "rig": rig("full"), "version": 3, "session": session }))
    });
    watch_exact(port, &server.token, Duration::from_secs(2));
    let t = Instant::now();
    app_lib::native::view_change(&renderer, &progress, |r| r.viewport.set_scene(&patch(json!({ "rig": rig("draft"), "version": 4, "session": session })))).unwrap();
    let command = t.elapsed();
    let (full_status, _, _) = full.join().unwrap();
    println!("command returned after {:.3} s, full frame answered {full_status}", command.as_secs_f64());
    assert_eq!(full_status, "HTTP/1.1 409 Conflict");
    assert!(command < CANCEL_BOUND, "the command returned {:.2} s after it was sent", command.as_secs_f64());
    let (status, bytes, _) = post(4, Value::Null);
    assert_eq!(status, "HTTP/1.1 200 OK");
    same_frame(&bytes[FRAME_HEADER_BYTES..], &cold_frame, "the draft frame after the command against the cold draft frame");
    let _ = std::fs::remove_dir_all(&dir);
}

// A frame request with another view and no scene change cancels a full mode frame in flight, as the page's request after a zoom or a gain change does.
// A request that waits for the renderer while a later request arrives is not drawn: it answers 409 Conflict, and the later one draws the draft frame within CANCEL_BOUND.
#[test]
fn a_new_view_cancels_a_full_frame_and_a_frame_overtaken_while_it_waits_is_not_drawn() {
    let dir = std::env::temp_dir().join(format!("lensed-app-overtaken-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_layer(&dir.join("plate.exr"));
    let Some(mut cold) = renderer(&dir, "draft") else { return };
    let cold_frame = cold.view_frame(&view()).unwrap().rgba;
    drop(cold);

    let r = renderer(&dir, "draft").unwrap();
    let progress = r.viewport.progress();
    let renderer = Arc::new(Mutex::new(r));
    let server = app_lib::native::frame_server::start(renderer, progress).unwrap();
    let (port, token) = (server.port, server.token.clone());
    let session = "overtaken-test";
    let path = format!("/frame/{token}");
    let post = move |seq: u64, view: Value, scene: Value| {
        let body = json!({ "view": view, "scene": scene, "session": session, "seq": seq }).to_string();
        let t = Instant::now();
        let (status, bytes) = request(port, "POST", &path, &body);
        (status, bytes, t.elapsed())
    };
    let spawn = |seq: u64, view: Value, scene: Value| {
        let post = post.clone();
        std::thread::spawn(move || post(seq, view, scene))
    };
    let full = spawn(1, view_json(), json!({ "rig": rig("full"), "version": 1, "session": session }));
    let seen = watch_exact(port, &token, Duration::from_secs(2));
    assert!(!seen.is_empty(), "the full frame reached its exact step");
    // Frame 2 has another exposure and no scene change; frame 3 follows it before it holds the renderer.
    let mut brighter = view_json();
    brighter["exposure"] = json!(-2);
    let changed = Instant::now();
    let waiting = spawn(2, brighter, Value::Null);
    std::thread::sleep(Duration::from_millis(50));
    let (status, bytes, _) = post(3, view_json(), json!({ "rig": rig("draft"), "version": 2, "session": session }));
    let drawn = changed.elapsed();
    let (full_status, _, _) = full.join().unwrap();
    let (waiting_status, _, _) = waiting.join().unwrap();
    println!("full frame {full_status}, waiting frame {waiting_status}, newest frame {status} {:.3} s after the view change", drawn.as_secs_f64());
    assert_eq!(full_status, "HTTP/1.1 409 Conflict", "the full frame is canceled by the new view");
    assert_eq!(waiting_status, "HTTP/1.1 409 Conflict", "the frame overtaken while it waited is not drawn");
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert!(drawn < CANCEL_BOUND, "the newest frame came {:.2} s after the view change", drawn.as_secs_f64());
    same_frame(&bytes[FRAME_HEADER_BYTES..], &cold_frame, "the newest frame against the cold draft frame");
    let _ = std::fs::remove_dir_all(&dir);
}

// The highest GPU memory in use, in MiB, that nvidia-smi reported while `f` ran, read every 500 ms; None without nvidia-smi.
fn peak_gpu_memory<T>(f: impl FnOnce() -> T) -> (T, Option<u64>) {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = std::thread::spawn({
        let stop = stop.clone();
        move || {
            let mut peak: Option<u64> = None;
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let out = std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"]).output();
                if let Some(mb) = out.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().and_then(|l| l.trim().parse::<u64>().ok())) {
                    peak = Some(peak.map_or(mb, |p| p.max(mb)));
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            peak
        }
    });
    let out = f();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    (out, watcher.join().unwrap())
}

// The attic plate at 3840 by 2160 (attic_shot01_4k_depth.exr of LENSED_DEPTH_SAMPLES, docs/TESTING.md) through the SIGMA Cine FF Classic 50mm lookalike at f/8 focused at 5 m with 9 wavelengths.
// A full mode frame runs for 5 s, then a change back to draft must draw the draft frame within the time of a draft frame drawn before it plus 3 s (one exact chunk, the cancel grace, and the scheduling of a loaded machine), with GPU memory under 12 GB.
// Ignored by default: it renders at 4K. Run it alone with cargo test --release --test viewport_cancel -- --ignored.
#[test]
#[ignore]
fn a_scene_change_cancels_a_4k_full_frame() {
    let Some(dir) = std::env::var_os("LENSED_DEPTH_SAMPLES").map(PathBuf::from) else {
        println!("skipped: LENSED_DEPTH_SAMPLES is not set");
        return;
    };
    let plate = dir.join("attic_shot01_4k_depth.exr");
    let mut base: Value = serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/lookalike/sigma-cine-ff-classic/sigma-cine-ff-classic.50mm.json")).unwrap()).unwrap();
    base["sensor"]["cols"] = json!(3840);
    base["sensor"]["rows"] = json!(2160);
    base["sensor"]["height"] = json!(base["sensor"]["width"].as_f64().unwrap() * 2160.0 / 3840.0);
    base["sensor"]["focusDistanceMm"] = json!(5000.0);
    base["iris"]["fNumber"] = json!(8.0);
    base["render"]["wavelengths"] = json!(9);
    let rig4k = |mode: &str| {
        let mut r = base.clone();
        r["depthOfField"] = json!({ "enabled": true, "mode": mode });
        r
    };
    let view4k = json!({ "exposure": 0, "layerGains": { "primary": 1, "ghost": 1, "plate": { "on": true, "gain": 1 } }, "width": 1920, "height": 1080 });
    let mut r = Renderer::new(repo());
    r.viewport.set_scene(&patch(json!({ "rig": rig4k("draft"), "emitters": [], "frame": 1 }))).expect("scene");
    r.viewport.set_depth(Some(json!({ "layers": [{ "path": plate.to_string_lossy() }], "depthUnit": "m" }))).expect("depth layer");
    let ((), peak) = peak_gpu_memory(|| {
        let t = Instant::now();
        r.view_frame(&serde_json::from_value(view4k.clone()).unwrap()).expect("draft frame");
        let draft_s = t.elapsed();
        let progress = r.viewport.progress();
        let renderer = Arc::new(Mutex::new(r));
        let server = app_lib::native::frame_server::start(renderer.clone(), progress).unwrap();
        let (port, token) = (server.port, server.token.clone());
        let post = move |seq: u64, scene: Value| {
            let body = json!({ "view": view4k, "scene": scene, "session": "4k", "seq": seq }).to_string();
            let t = Instant::now();
            let (status, _) = request(port, "POST", &format!("/frame/{token}"), &body);
            (status, t.elapsed())
        };
        let full = std::thread::spawn({
            let post = post.clone();
            let rig = rig4k("full");
            move || post(1, json!({ "rig": rig, "version": 1, "session": "4k" }))
        });
        std::thread::sleep(Duration::from_secs(5));
        let (status, waited) = post(2, json!({ "rig": rig4k("draft"), "version": 2, "session": "4k" }));
        let (full_status, full_s) = full.join().unwrap();
        println!("4K: draft frame alone {:.2} s; full frame answered {full_status} after {:.2} s; draft frame {status} {:.2} s after the change", draft_s.as_secs_f64(), full_s.as_secs_f64(), waited.as_secs_f64());
        assert_eq!(full_status, "HTTP/1.1 409 Conflict");
        assert_eq!(status, "HTTP/1.1 200 OK");
        assert!(waited < draft_s + Duration::from_secs(3), "the draft frame came {:.2} s after the change", waited.as_secs_f64());
    });
    println!("4K: peak GPU memory {peak:?} MiB");
    if let Some(mb) = peak {
        assert!(mb < 12 * 1024, "GPU memory reached {mb} MiB");
    }
}
