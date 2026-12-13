// The kept engine's mesh skipping (count.traceSkippedMeshes) against new engines, in a test file of its own.
// The profile counters it reads are global to the process, so it runs apart from the other render tests, which would add to them from other threads.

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

// One layer of the last render through lensed_layer_get.
fn layer(engine: *mut LensedEngine, name: &str) -> (u32, u32, Vec<f32>) {
    let c = CString::new(name).unwrap();
    let (mut w, mut h, mut ch) = (0u32, 0u32, 0u32);
    unsafe {
        check(lensed_layer_get(engine, c.as_ptr(), &mut w, &mut h, &mut ch, std::ptr::null_mut(), 0), "layer size");
        assert_eq!(ch, 3);
        let mut data = vec![0f32; (w * h * ch) as usize];
        check(lensed_layer_get(engine, c.as_ptr(), &mut w, &mut h, &mut ch, data.as_mut_ptr(), data.len()), "layer data");
        (w, h, data)
    }
}

fn layer_names(engine: *mut LensedEngine) -> Vec<String> {
    let mut len = 0usize;
    unsafe {
        check(lensed_layer_names(engine, std::ptr::null_mut(), 0, &mut len), "layer names length");
        let mut buf = vec![0u8; len + 1];
        check(lensed_layer_names(engine, buf.as_mut_ptr() as *mut _, buf.len(), &mut len), "layer names");
        CStr::from_bytes_until_nul(&buf).unwrap().to_str().unwrap().lines().map(String::from).collect()
    }
}

// `count` emitters at field slopes up to about 0.3 along a spiral, every third one extended (an angular radius of 0.01 rad).
fn spiral_emitters(count: usize) -> Vec<LensedEmitter> {
    (0..count)
        .map(|i| {
            let (a, r) = (i as f64 * 2.4, 0.05 + 0.25 * i as f64 / count.max(1) as f64);
            let d = [r * a.cos(), r * a.sin(), -1.0];
            let n = (d[0] * d[0] + d[1] * d[1] + 1.0).sqrt();
            LensedEmitter {
                dir: [d[0] / n, d[1] / n, d[2] / n],
                distance_mm: 0.0,
                radiance: [40.0, 30.0, 20.0],
                angular_radius: if i % 3 == 2 { 0.01 } else { 0.0 },
            }
        })
        .collect()
}

#[test]
fn an_engine_that_skips_meshes_drawing_nothing_draws_what_a_new_engine_does() {
    // One engine draws a sequence in which one of six sources moves, stops, and moves again, the sources come in another order, and the rig changes and changes back.
    // Every layer of every frame matches that of a new engine given only that frame, and the kept engine leaves out meshes whose inputs drew nothing in the frame before (count.traceSkippedMeshes).
    // The thresholds are those of an_engine_kept_across_scene_shapes_draws_what_a_new_engine_does.
    let read = |name: &str| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(repo().join(name)).unwrap()).unwrap().to_string();
    let rigs = [CString::new(read("lenses/cooke-anamorphic-zoom-2013.40mm.json")).unwrap(), CString::new(read("lenses/dgauss.50mm.json")).unwrap()];
    // The six sources with the first one turned by `step` times 0.01 rad about the y axis, in reverse order when `reversed`.
    let sources = |step: u32, reversed: bool| -> Vec<LensedEmitter> {
        let mut e = spiral_emitters(6);
        let (s, c) = (0.01 * step as f64).sin_cos();
        let d = e[0].dir;
        e[0].dir = [c * d[0] + s * d[2], d[1], -s * d[0] + c * d[2]];
        if reversed {
            e.reverse();
        }
        e
    };
    // (rig, position of the moving source, reversed order, whether the kept engine skips meshes)
    // The fourth step repeats the third and the ninth the eighth: the engine's layer cache holds that scene's layers, so it traces nothing and skips nothing.
    let steps: [(usize, u32, bool, bool); 10] = [
        (0, 0, false, false),
        (0, 1, false, true),
        (0, 2, false, true),
        (0, 2, false, false),
        (0, 2, true, true),
        (0, 3, true, true),
        (1, 3, true, false),
        (0, 3, true, false),
        (0, 3, true, false),
        (0, 4, false, true),
    ];
    let draw = |e: *mut LensedEngine, rig: usize, step: u32, reversed: bool| unsafe {
        check(lensed_scene_set_rig_json(e, rigs[rig].as_ptr()), "rig");
        check(lensed_scene_set_sensor_size(e, 320, 180), "sensor size");
        let emitters = sources(step, reversed);
        check(lensed_scene_set_emitters(e, emitters.as_ptr(), emitters.len()), "emitters");
        // Released layers make a step with the inputs of the step before draw again, where the render cache would answer with the layers it holds.
        check(lensed_layers_release(e), "release");
        check(lensed_render(e, std::ptr::null()), "render");
        layer_names(e).into_iter().map(|n| (n.clone(), layer(e, &n).2)).collect::<Vec<(String, Vec<f32>)>>()
    };
    lensed_core::profile::set_enabled(true);
    let kept = unsafe { lensed_engine_create(std::ptr::null()) };
    assert!(!kept.is_null(), "{}", last_error());
    let mut worst = [0f64; 2];
    for (i, &(rig, step, reversed, skips)) in steps.iter().enumerate() {
        lensed_core::profile::take();
        let got = draw(kept, rig, step, reversed);
        let skipped = lensed_core::profile::take().iter().filter(|r| r.0 == "count.traceSkippedMeshes").map(|r| r.1).sum::<f64>();
        assert_eq!(skipped > 0.0, skips, "step {i} skipped {skipped} meshes");
        let fresh = unsafe { lensed_engine_create(std::ptr::null()) };
        assert!(!fresh.is_null(), "{}", last_error());
        let want = draw(fresh, rig, step, reversed);
        unsafe { lensed_engine_destroy(fresh) };
        assert_eq!(got.iter().map(|l| &l.0).collect::<Vec<_>>(), want.iter().map(|l| &l.0).collect::<Vec<_>>(), "step {i} layer names");
        for ((name, a), (_, b)) in got.iter().zip(&want) {
            assert_eq!(a.len(), b.len(), "step {i} {name} size");
            assert!(a.iter().zip(b).all(|(x, y)| x.is_finite() == y.is_finite()), "step {i} {name} finite values");
            let (mut d2, mut r2, mut peak, mut most) = (0f64, 0f64, 0f64, 0f64);
            for (x, y) in a.iter().zip(b).filter(|(_, y)| y.is_finite()) {
                let d = (*x as f64 - *y as f64).abs();
                d2 += d * d;
                r2 += (*y as f64) * (*y as f64);
                peak = peak.max((*y as f64).abs());
                most = most.max(d);
            }
            let relative = if r2 > 0.0 {
                (d2 / r2).sqrt()
            } else if d2 > 0.0 {
                f64::INFINITY
            } else {
                0.0
            };
            let over_peak = if peak > 0.0 {
                most / peak
            } else if most > 0.0 {
                f64::INFINITY
            } else {
                0.0
            };
            assert!(relative <= 1e-4 && over_peak <= 1e-3, "step {i} {name}: relative RMS {relative:e}, max over peak {over_peak:e}");
            worst[0] = worst[0].max(relative);
            worst[1] = worst[1].max(over_peak);
        }
    }
    eprintln!("engine that skips against a new engine: largest relative RMS {:e}, largest max over peak {:e}", worst[0], worst[1]);
    unsafe { lensed_engine_destroy(kept) };
    lensed_core::profile::set_enabled(false);
    lensed_core::profile::take();
}
