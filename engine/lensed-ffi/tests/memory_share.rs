// The GPU memory share (lensed_engine_set_memory_share): a frame refused at a small share renders at a large one with a clean budget error between, a new share is not a scene change, and shares outside the range are refused.
// Every test here opens a GPU device.

use lensed_ffi::*;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    std::env::var_os("LENSED_REPO").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

fn last_error() -> String {
    unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy().into_owned()
}

fn check(status: LensedStatus, what: &str) {
    assert_eq!(status, LENSED_OK, "{what}: {}", last_error());
}

// The composite of the last render.
fn composite(engine: *mut LensedEngine) -> Vec<f32> {
    let c = CString::new("composite").unwrap();
    let (mut w, mut h, mut ch) = (0u32, 0u32, 0u32);
    unsafe {
        check(lensed_layer_get(engine, c.as_ptr(), &mut w, &mut h, &mut ch, std::ptr::null_mut(), 0), "layer size");
        let mut data = vec![0f32; (w * h * ch) as usize];
        check(lensed_layer_get(engine, c.as_ptr(), &mut w, &mut h, &mut ch, data.as_mut_ptr(), data.len()), "layer data");
        data
    }
}

// The Double Gauss with three sources on a frame of 4096 by 4096 pixels, whose layers alone take more than a twentieth of any adapter's memory and fit in all of it.
fn set_scene(e: *mut LensedEngine) {
    let rig = std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap();
    let rig = CString::new(rig).unwrap();
    let emitters: Vec<LensedEmitter> = (0..3)
        .map(|i| {
            let x = 0.05 * i as f64;
            let n = (x * x + 1.0).sqrt();
            LensedEmitter { dir: [x / n, 0.02, -1.0 / n], distance_mm: 0.0, radiance: [40.0, 30.0, 20.0], angular_radius: 0.0 }
        })
        .collect();
    unsafe {
        check(lensed_scene_set_rig_json(e, rig.as_ptr()), "rig");
        check(lensed_scene_set_sensor_size(e, 4096, 4096), "sensor size");
        check(lensed_scene_set_emitters(e, emitters.as_ptr(), emitters.len()), "emitters");
    }
}

fn render(e: *mut LensedEngine, exposure: f64) -> LensedStatus {
    let composite = CString::new("composite").unwrap();
    let layers = [composite.as_ptr()];
    let view = LensedView {
        exposure,
        use_rig_exposure: 0,
        per_ghost: 0,
        gains: std::ptr::null(),
        gain_count: 0,
        cancel: None,
        cancel_user: std::ptr::null_mut(),
        layers: layers.as_ptr(),
        layer_count: 1,
    };
    unsafe { lensed_render(e, &view) }
}

// A refused frame at a share of LENSED_MEMORY_SHARE_MIN, the same frame at the whole adapter, and the share moved with nothing else changed.
fn refused_then_drawn(e: *mut LensedEngine, what: &str) {
    unsafe { check(lensed_engine_set_memory_policy(e, LENSED_MEMORY_KEEP_REQUESTED_LAYERS | LENSED_MEMORY_RELEASE_READBACK), "policy") };
    set_scene(e);
    unsafe { check(lensed_engine_set_memory_share(e, LENSED_MEMORY_SHARE_MIN), "small share") };
    assert_ne!(render(e, 0.0), LENSED_OK, "{what}: the frame renders at a share of {LENSED_MEMORY_SHARE_MIN}");
    let message = last_error();
    assert!(message.contains("GPU memory") && message.contains("over the budget"), "{what}: the refusal is not the budget's: {message}");
    unsafe { check(lensed_engine_set_memory_share(e, LENSED_MEMORY_SHARE_MAX), "whole adapter") };
    check(render(e, 0.0), &format!("{what}: the frame at the whole adapter"));
    let drawn = composite(e);
    assert!(drawn.iter().any(|v| *v > 0.0), "{what}: the frame is black");
    // Another share that fits draws nothing again: the render returns the layers it holds, bit for bit.
    unsafe { check(lensed_engine_set_memory_share(e, 0.6), "share 0.6") };
    check(render(e, 0.0), &format!("{what}: the frame at 0.6"));
    assert!(composite(e).iter().zip(&drawn).all(|(a, b)| a.to_bits() == b.to_bits()), "{what}: a new share changed the picture");
    // A share the scene held no longer fits: the next render that draws is refused with the budget's message.
    unsafe { check(lensed_engine_set_memory_share(e, LENSED_MEMORY_SHARE_MIN), "small share again") };
    assert_ne!(render(e, 1.0), LENSED_OK, "{what}: a new view draws on a scene over the budget");
    let message = last_error();
    assert!(message.contains("GPU memory") && message.contains("over the budget"), "{what}: the second refusal is not the budget's: {message}");
}

#[test]
fn a_frame_refused_at_a_small_share_renders_at_a_large_one() {
    let own = unsafe { lensed_engine_create(std::ptr::null()) };
    assert!(!own.is_null(), "{}", last_error());
    refused_then_drawn(own, "an engine of its own");
    unsafe { lensed_engine_destroy(own) };
    let pooled = unsafe { lensed_engine_create_pooled(std::ptr::null()) };
    assert!(!pooled.is_null(), "{}", last_error());
    refused_then_drawn(pooled, "a pooled engine");
    unsafe { lensed_engine_destroy(pooled) };
}

#[test]
fn a_share_outside_the_range_is_refused() {
    let e = unsafe { lensed_engine_create_pooled(std::ptr::null()) };
    assert!(!e.is_null(), "{}", last_error());
    for share in [0.0, LENSED_MEMORY_SHARE_MIN / 2.0, 1.5, f64::NAN, f64::INFINITY] {
        assert_eq!(unsafe { lensed_engine_set_memory_share(e, share) }, LENSED_INVALID_ARGUMENT, "share {share}");
    }
    unsafe { lensed_engine_destroy(e) };
}
