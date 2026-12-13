// Times one plugin frame through the C ABI, stage by stage, as plugins/ofx/src/lensed_ofx_render.cpp drives it.
// bench [rig.json] [width] [height] [frames] [layer] reads back only `layer` (composite by default) and renders a plate with two discs, the second moving 16 pixels per frame, so every frame repacks the scene as a host render does.
// It prints the median time of each stage over the frames after the first, which pays for kernel compilation.

use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::time::Instant;

use lensed_ffi::*;

fn repo() -> PathBuf {
    std::env::var_os("LENSED_REPO").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

// A dim gradient and two bright discs, RGB rows top first; the second disc sits `shift` pixels right of its start.
fn plate(width: usize, height: usize, shift: f64) -> Vec<f32> {
    let mut out = vec![0f32; width * height * 3];
    let discs =
        [(0.3 * width as f64, 0.4 * height as f64, 6.0, [50.0f32, 50.0, 50.0]), (0.5 * width as f64 + shift, 0.62 * height as f64, 4.0, [80.0, 60.0, 40.0])];
    for y in 0..height {
        for x in 0..width {
            let o = (y * width + x) * 3;
            let g = 0.02 + 0.03 * x as f32 / width as f32;
            out[o..o + 3].copy_from_slice(&[g, g, g]);
            for (cx, cy, r, c) in discs {
                let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
                if dx * dx + dy * dy <= r * r {
                    out[o..o + 3].copy_from_slice(&c);
                }
            }
        }
    }
    out
}

fn check(status: LensedStatus, step: &str) {
    if status != LENSED_OK {
        let message = unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy();
        panic!("{step}: {message}");
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rig_path = args.first().map_or_else(|| repo().join("lenses/dgauss.50mm.json"), PathBuf::from);
    let width: usize = args.get(1).map_or(1920, |s| s.parse().unwrap());
    let height: usize = args.get(2).map_or(1080, |s| s.parse().unwrap());
    let frames: usize = args.get(3).map_or(12, |s| s.parse().unwrap());
    let layer = CString::new(args.get(4).map_or("composite", String::as_str)).unwrap();
    // LENSED_BENCH_ALL=1 reads back every layer, as a host that leaves view.layers empty does.
    let read_all = std::env::var_os("LENSED_BENCH_ALL").is_some();

    let kernels = CString::new(repo().join("kernels").to_string_lossy().as_bytes()).unwrap();
    let options = LensedEngineOptions { kernels_dir: kernels.as_ptr(), force_f16: 0 };
    let start = Instant::now();
    let engine = unsafe { lensed_engine_create(&options) };
    assert!(!engine.is_null(), "engine: {}", unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy());
    let create_ms = start.elapsed().as_secs_f64() * 1e3;
    let info = unsafe { CStr::from_ptr(lensed_engine_info(engine)) }.to_string_lossy().into_owned();

    let rig = CString::new(std::fs::read_to_string(&rig_path).unwrap()).unwrap();
    unsafe {
        check(lensed_scene_set_rig_json(engine, rig.as_ptr()), "rig");
        check(lensed_scene_set_sensor_size(engine, width as u32, height as u32), "sensor size");
    }
    let names = ["plate", "extract", "render", "layer", "total"];
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); names.len()];
    let mut pixels = vec![0f32; width * height * 3];
    for frame in 0..frames {
        let data = plate(width, height, 16.0 * frame as f64);
        let wanted = [layer.as_ptr()];
        let (layers, layer_count) = if read_all { (std::ptr::null(), 0) } else { (wanted.as_ptr(), 1) };
        let view = LensedView {
            exposure: 0.0,
            use_rig_exposure: 0,
            per_ghost: 0,
            gains: std::ptr::null(),
            gain_count: 0,
            cancel: None,
            cancel_user: std::ptr::null_mut(),
            layers,
            layer_count,
        };
        let mut t = [0f64; 5];
        let t0 = Instant::now();
        unsafe {
            check(lensed_scene_set_plate(engine, width as u32, height as u32, 3, data.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
            check(lensed_scene_set_frame(engine, frame as u32), "frame");
            t[0] = t0.elapsed().as_secs_f64();
            check(lensed_scene_extract_emitters(engine, 4.0, 1, std::ptr::null_mut(), 0, std::ptr::null_mut()), "extract");
            t[1] = t0.elapsed().as_secs_f64();
            check(lensed_render(engine, &view), "render");
            t[2] = t0.elapsed().as_secs_f64();
            let (mut w, mut h, mut c) = (0u32, 0u32, 0u32);
            check(lensed_layer_get(engine, layer.as_ptr(), &mut w, &mut h, &mut c, pixels.as_mut_ptr(), pixels.len()), "layer");
            t[3] = t0.elapsed().as_secs_f64();
        }
        t[4] = t[3];
        if frame > 0 {
            let mut prev = 0.0;
            for (i, v) in t.iter().enumerate() {
                times[i].push((if i == 4 { *v } else { v - prev }) * 1e3);
                if i < 4 {
                    prev = *v;
                }
            }
        }
    }
    unsafe { lensed_engine_destroy(engine) };
    println!("{info}");
    println!("{}x{} {} frames, layer {}, engine create {create_ms:.1} ms", width, height, frames - 1, layer.to_string_lossy());
    for (name, v) in names.iter().zip(times) {
        println!("{name:>8} {:8.2} ms", median(v));
    }
}
