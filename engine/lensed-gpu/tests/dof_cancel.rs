// A depth of field frame stops at its next unit of GPU work when it is canceled (docs/ENGINE.md, Cancel), and the next frame is the frame a new renderer draws, within the float32 run to run noise.
// The plate is 480 by 270 pixels at luminance 8, every pixel over exactThreshold, and exactBlurPx is 0, so a full mode frame traces every pixel one by one for many seconds.
// While it runs, another thread reads the exact step's finished chunks rising, then records a change; the render returns the CANCELED error within CANCEL_BOUND.
// A host's own cancel check (with_cancel_check) stops a frame the same way.
// A frame canceled during its setup stops before its kernel reaches are traced, and a frame whose blur fits no transform fails before them.
// Runs on the first backend with an adapter.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lensed_core::progress::{with_cancel_check, Progress, CANCELED};
use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};

const W: u32 = 480;
const H: u32 = 270;

// The longest time from a change to the canceled render's return: one exact chunk of 64 pixels at 3 wavelengths, well under a second here.
const CANCEL_BOUND: Duration = Duration::from_secs(2);

fn rig(mode: &str) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(3000.0);
    raw["iris"]["fNumber"] = serde_json::json!(4.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": mode, "nodePx": 64, "pupilSamples": 32, "exactThreshold": 4, "exactBlurPx": 0 });
    Rig::from_value(&raw).expect("rig")
}

fn plate() -> DofPlate {
    let n = (W * H) as usize;
    let mut rgba = Vec::with_capacity(4 * n);
    let mut inv_z = Vec::with_capacity(n);
    for i in 0..n {
        let v = 8.0 + (i % 7) as f32 * 0.01;
        rgba.extend_from_slice(&[v, v, v, 1.0]);
        inv_z.push(1.0 / (1.0 + 9.0 * (i % W as usize) as f32 / W as f32));
    }
    DofPlate { id: 1, width: W, height: H, layers: 1, rgba, inv_z }
}

// The float32 noise between two renders of one frame from the order of the GPU's atomic sums, relative to the larger of the value and the frame mean, under the 1e-4 of the reference gate (tools/refs.mjs).
const NOISE: f32 = 4e-5;

// Asserts that two frames agree within NOISE.
fn same(a: &[f32], b: &[f32], what: &str) {
    assert_eq!(a.len(), b.len());
    let mean = b.iter().sum::<f32>() / b.len() as f32;
    let worst = a.iter().zip(b).map(|(x, y)| (x - y).abs() / y.abs().max(mean)).fold(0.0f32, f32::max);
    println!("{what}: largest difference {worst:.2e}");
    assert!(worst <= NOISE, "{what}: largest difference {worst:.2e}");
}

fn renderer(gpu: &Gpu) -> DofRenderer {
    DofRenderer::new(gpu, &Kernels::load(None).unwrap()).expect("renderer")
}

#[test]
fn a_change_cancels_a_full_frame_and_the_next_frame_is_right() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let plate = plate();
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let section = |mode: &str| {
        let r = rig(mode);
        dof_frame(&r, &dof_shot(&r).unwrap(), &g).expect("section")
    };
    // The draft frame of a renderer that drew nothing else.
    let cold = renderer(&gpu).render(&gpu, &section("draft"), &plate, [W, H]).expect("cold draft");

    let mut r = renderer(&gpu);
    let progress = Progress::default();
    progress.set_cancel_grace(0);
    r.progress = progress.clone();
    progress.begin(Some(1));
    let reader = progress.clone();
    let watcher = std::thread::spawn(move || {
        let t = Instant::now();
        let mut seen = vec![];
        while t.elapsed() < Duration::from_secs(3) {
            let rep = reader.report();
            if rep.step == "exact" {
                seen.push((rep.done, rep.planned, rep.finished));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let changed = Instant::now();
        reader.supersede();
        (seen, changed)
    });
    let full = r.render(&gpu, &section("full"), &plate, [W, H]);
    let returned = Instant::now();
    let (seen, changed) = watcher.join().unwrap();
    let err = full.expect_err("the full frame is canceled");
    assert_eq!(err.to_string(), CANCELED);
    let latency = returned.duration_since(changed);
    println!("canceled {:.3} s after the change; exact chunks read {:?} to {:?}", latency.as_secs_f64(), seen.first(), seen.last());
    assert!(latency < CANCEL_BOUND, "the frame returned {:.2} s after the change", latency.as_secs_f64());
    assert!(seen.iter().all(|s| s.2), "the exact step counts finished chunks");
    assert!(seen.windows(2).all(|w| w[1].0 >= w[0].0), "the finished chunks never fall: {seen:?}");
    let (first, last) = (seen[0], *seen.last().unwrap());
    assert!(last.0 > first.0 && last.0 < last.1, "the fraction passes through values between 0 and 1: {first:?} to {last:?}");

    // The next frame shows the change and is the cold frame.
    progress.begin(Some(2));
    let next = r.render(&gpu, &section("draft"), &plate, [W, H]).expect("draft after the cancel");
    same(&next, &cold, "the draft frame after the cancel against the cold draft frame");

    // A host's own cancel check stops the frame at the first unit.
    let t = Instant::now();
    let stopped = with_cancel_check(&|| true, || r.render(&gpu, &section("full"), &plate, [W, H]));
    assert_eq!(stopped.expect_err("canceled by the check").to_string(), CANCELED);
    assert!(t.elapsed() < CANCEL_BOUND);
    let again = r.render(&gpu, &section("draft"), &plate, [W, H]).expect("draft after the check");
    same(&again, &cold, "the draft frame after the check against the cold draft frame");
}

#[test]
fn the_setup_stops_for_a_cancel_and_before_tracing_a_blur_that_fits_no_transform() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let mut raw = rig("draft");
    raw.depth_of_field.band_px = 4.0;
    let section = dof_frame(&raw, &dof_shot(&raw).unwrap(), &g).expect("section");

    // The reaches of a canceled setup are not kept, so a frame canceled in its setup holds none.
    let mut r = renderer(&gpu);
    let stopped = with_cancel_check(&|| true, || r.render(&gpu, &section, &plate(), [W, H]));
    assert_eq!(stopped.expect_err("canceled in the setup").to_string(), CANCELED);
    assert_eq!(r.reach_counts(), [0, 0], "the setup went on after the cancel");

    // Half the plate 1 mm from the camera: its blur is wider than any transform holds at the smallest conv scale.
    // The cancel check would stop the first reach traced, so the margin's error shows that none was.
    let mut near = plate();
    near.id = 2;
    for (i, q) in near.inv_z.iter_mut().enumerate() {
        if i % W as usize >= W as usize / 2 {
            *q = 1000.0;
        }
    }
    let wide = with_cancel_check(&|| true, || r.render(&gpu, &section, &near, [W, H])).expect_err("the blur fits no transform").to_string();
    assert!(wide.starts_with("depthOfField: ") && wide.contains("does not fit a transform"), "{wide}");
}
