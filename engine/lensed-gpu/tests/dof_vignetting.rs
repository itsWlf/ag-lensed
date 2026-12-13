// depthOfField.compensateVignetting (docs/schema/depthoffield.md, Vignetting compensation): a uniform plate at the focus distance renders flat with it on and shows the lens's falloff with it off.
// The Leitz THALIA 70mm lookalike at f/2.8 and f/8 is focused at 323.05 mm on a square 29.2966 mm frame with a plate focal length of 97.8651 mm, 9 wavelengths, quality low.
// With it on every patch keeps the plate value within 1.5 percent and the center's within 2 percent; the frame center keeps its value.
// The GPU's flat field, from its kernels, follows the CPU's (dof_reference::flat_field), from the pupil grid's rays.
// The 20 mm f/1.46 of JP2019-117419, whose corners lie 3.4 stops under the center, renders flat into the corners with it on.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};
use lensed_pack::stages::dof_reference::flat_field;

const N: u32 = 192;
const GRAY: f32 = 0.18;
// The side of the patches the frame is measured over, and their inset from the frame's edges, in pixels.
const PATCH: usize = 8;
const INSET: usize = 2;

fn rig(f_number: f64, compensate: bool) -> Rig {
    rig_sized(f_number, compensate, N, N, "low")
}

// The rig of `rig` at w by h pixels on a frame 29.2966 mm wide with quality `quality`.
fn rig_sized(f_number: f64, compensate: bool, w: u32, h: u32, quality: &str) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(w);
    raw["sensor"]["rows"] = serde_json::json!(h);
    raw["sensor"]["width"] = serde_json::json!(29.2966);
    raw["sensor"]["height"] = serde_json::json!(29.2966 * h as f64 / w as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(323.05);
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    raw["render"]["wavelengths"] = serde_json::json!(9);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": quality, "plateFocalMm": 97.8651, "compensateVignetting": compensate });
    Rig::from_value(&raw).expect("rig")
}

// The mean of each channel over a PATCH by PATCH patch whose top left pixel is (x, y).
fn patch(img: &[f32], x: usize, y: usize) -> [f64; 3] {
    let mut m = [0.0f64; 3];
    for yy in y..y + PATCH {
        for xx in x..x + PATCH {
            for (c, v) in m.iter_mut().enumerate() {
                *v += img[(yy * N as usize + xx) * 3 + c] as f64 / (PATCH * PATCH) as f64;
            }
        }
    }
    m
}

// The patches of the frame: its center, the middle of each edge, and each corner.
fn patches() -> Vec<(&'static str, usize, usize)> {
    let (lo, mid, hi) = (INSET, (N as usize - PATCH) / 2, N as usize - PATCH - INSET);
    vec![("center", mid, mid), ("left", lo, mid), ("right", hi, mid), ("top", mid, lo), ("bottom", mid, hi), ("top left", lo, lo), ("top right", hi, lo), ("bottom left", lo, hi), ("bottom right", hi, hi)]
}

#[test]
fn a_uniform_plate_at_the_focus_distance_renders_flat() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let n = (N * N) as usize;
    let g = DofGeometry { out: [N, N], plate: [N, N], overscan: 0.0 };
    let mut failures = Vec::new();
    for f_number in [2.8, 8.0] {
        let mut frames = vec![];
        for compensate in [false, true] {
            let rg = rig(f_number, compensate);
            let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
            let plate = DofPlate { id: 1, width: N, height: N, layers: 1, rgba: [GRAY, GRAY, GRAY, 1.0].repeat(n), inv_z: vec![s.focus_q as f32; n] };
            frames.push(r.render(&gpu, &s, &plate, [N, N]).expect("render"));
        }
        let (off, on) = (&frames[0], &frames[1]);
        let (c_off, c_on) = (patch(off, (N as usize - PATCH) / 2, (N as usize - PATCH) / 2), patch(on, (N as usize - PATCH) / 2, (N as usize - PATCH) / 2));
        let mut darkest_off = 0.0f64;
        for (name, x, y) in patches() {
            let (a, b) = (patch(off, x, y), patch(on, x, y));
            println!(
                "f/{f_number} {name}: off {:+.3} {:+.3} {:+.3} stops, on {:+.3} {:+.3} {:+.3} stops against the center; on over the plate {:.4} {:.4} {:.4}",
                (a[0] / c_off[0]).log2(),
                (a[1] / c_off[1]).log2(),
                (a[2] / c_off[2]).log2(),
                (b[0] / c_on[0]).log2(),
                (b[1] / c_on[1]).log2(),
                (b[2] / c_on[2]).log2(),
                b[0] / GRAY as f64,
                b[1] / GRAY as f64,
                b[2] / GRAY as f64
            );
            darkest_off = darkest_off.min((a[1] / c_off[1]).log2());
            for c in 0..3 {
                if (b[c] / GRAY as f64 - 1.0).abs() >= 0.015 {
                    failures.push(format!("f/{f_number} {name}: channel {c} {} not within 1.5 percent of the plate {GRAY}", b[c]));
                }
                if (b[c] / c_on[c] - 1.0).abs() >= 0.02 {
                    failures.push(format!("f/{f_number} {name}: channel {c} {} not within 2 percent of the center {}", b[c], c_on[c]));
                }
            }
        }
        if darkest_off > -0.05 {
            failures.push(format!("f/{f_number}: the darkest patch without the compensation is {darkest_off} stops, not under -0.05"));
        }
        for c in 0..3 {
            if (c_on[c] / c_off[c] - 1.0).abs() >= 0.002 {
                failures.push(format!("f/{f_number}: channel {c} center {} with the compensation against {} without", c_on[c], c_off[c]));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// The CPU's flat field against the GPU's frame ratio: the GPU frame with the compensation over the one without is the GPU's gain.
#[test]
fn the_gpu_flat_field_follows_the_cpu_flat_field() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let n = (N * N) as usize;
    let g = DofGeometry { out: [N, N], plate: [N, N], overscan: 0.0 };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let mut frames = vec![];
    let mut cpu = None;
    for compensate in [false, true] {
        let rg = rig(2.8, compensate);
        let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
        let plate = DofPlate { id: 1, width: N, height: N, layers: 1, rgba: [GRAY, GRAY, GRAY, 1.0].repeat(n), inv_z: vec![s.focus_q as f32; n] };
        frames.push(r.render(&gpu, &s, &plate, [N, N]).expect("render"));
        if compensate {
            cpu = Some(flat_field(&rg, &s, [N, N], threads).expect("flat field"));
        }
    }
    let cpu = cpu.unwrap();
    let mut worst = 0.0f64;
    for (name, x, y) in patches() {
        let (a, b) = (patch(&frames[0], x, y), patch(&frames[1], x, y));
        let want = cpu.gain_at((x + PATCH / 2) as f64, (y + PATCH / 2) as f64);
        println!("{name}: GPU gain {:.4} {:.4} {:.4}, CPU gain {:.4} {:.4} {:.4}", b[0] / a[0], b[1] / a[1], b[2] / a[2], want[0], want[1], want[2]);
        for c in 0..3 {
            worst = worst.max((b[c] / a[c] / want[c] - 1.0).abs());
        }
    }
    assert!(worst < 0.005, "the GPU's gain differs from the CPU's by {worst}");
}

// The 20 mm f/1.46 of JP2019-117419 wide open, whose corners lie 3.4 stops under the center, focused at 2 m on a 36 mm frame at 192 by 108 pixels, a uniform plate at the focus distance with plate overscan 0.1: with the compensation every patch keeps the center's value within WIDE_TOLERANCE_STOPS, the corners included.
#[test]
fn a_wide_lens_wide_open_renders_flat_into_the_corners() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let (w, h) = (192usize, 108usize);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut frames = vec![];
    for compensate in [false, true] {
        let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/patents/photo/JP2019-117419_Example01P.json")).unwrap()).unwrap();
        raw["sensor"]["cols"] = serde_json::json!(w);
        raw["sensor"]["rows"] = serde_json::json!(h);
        raw["sensor"]["width"] = serde_json::json!(36.0);
        raw["sensor"]["height"] = serde_json::json!(20.25);
        raw["sensor"]["focusDistanceMm"] = serde_json::json!(2000.0);
        raw["iris"]["fNumber"] = serde_json::json!(1.46);
        raw["render"]["wavelengths"] = serde_json::json!(9);
        raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": "low", "compensateVignetting": compensate, "plateOverscan": 0.1 });
        let rg = Rig::from_value(&raw).expect("rig");
        let (pw, ph) = ((w as f64 * 1.2).round() as u32, (h as f64 * 1.2).round() as u32);
        let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &DofGeometry { out: [w as u32, h as u32], plate: [pw, ph], overscan: 0.1 }).expect("section");
        let n = (pw * ph) as usize;
        let plate = DofPlate { id: 3, width: pw, height: ph, layers: 1, rgba: [GRAY, GRAY, GRAY, 1.0].repeat(n), inv_z: vec![s.focus_q as f32; n] };
        frames.push(r.render(&gpu, &s, &plate, [w as u32, h as u32]).expect("render"));
    }
    let mean = |img: &[f32], x: usize, y: usize| -> f64 { (y..y + PATCH).flat_map(|yy| (x..x + PATCH).map(move |xx| img[(yy * w + xx) * 3 + 1] as f64)).sum::<f64>() / (PATCH * PATCH) as f64 };
    let (lo, mx, my, hx, hy) = (INSET, (w - PATCH) / 2, (h - PATCH) / 2, w - PATCH - INSET, h - PATCH - INSET);
    let spots = [("left", lo, my), ("right", hx, my), ("top", mx, lo), ("bottom", mx, hy), ("top left", lo, lo), ("top right", hx, lo), ("bottom left", lo, hy), ("bottom right", hx, hy)];
    let (c_off, c_on) = (mean(&frames[0], mx, my), mean(&frames[1], mx, my));
    let mut worst = 0.0f64;
    for (name, x, y) in spots {
        let (a, b) = ((mean(&frames[0], x, y) / c_off).log2(), (mean(&frames[1], x, y) / c_on).log2());
        println!("{name}: off {a:+.3} stops, on {b:+.3} stops");
        worst = worst.max(b.abs());
    }
    println!("worst patch with the compensation {worst:.4} stops");
    assert!(worst < WIDE_TOLERANCE_STOPS, "a patch misses the center by {worst} stops");
}

// The largest |log2| of an 8 by 8 patch over the center's that a_wide_lens_wide_open_renders_flat_into_the_corners allows.
const WIDE_TOLERANCE_STOPS: f64 = 0.03;

// Times the flat field (DofTimes::flat, its trace and its application) and the frame of the Thalia at f/2.8 on a uniform plate at the focus distance: at 1920 by 1080 with quality low, at 960 by 540 with quality preview (the viewport's draft), and at 480 by 270 in full mode with a plate of 9, over exactThreshold, which the exact splat traces pixel by pixel; the fastest of 4 renders after one; ignored by default.
#[test]
#[ignore]
fn flat_field_timing() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    // DOF_TIMING_FULL (w by h, as "240x135") times only full mode at that size.
    let cases: Vec<(u32, u32, &str, f32)> = match std::env::var("DOF_TIMING_FULL").ok().and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap()))) {
        Some((w, h)) => vec![(w, h, "full", 9.0)],
        None => vec![(1920, 1080, "low", GRAY), (960, 540, "preview", GRAY), (480, 270, "full", 9.0)],
    };
    for (w, h, quality, value) in cases {
        let rg = rig_sized(2.8, true, w, h, quality);
        let g = DofGeometry { out: [w, h], plate: [w, h], overscan: 0.0 };
        let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
        let n = (w * h) as usize;
        let plate = DofPlate { id: 7, width: w, height: h, layers: 1, rgba: [value, value, value, 1.0].repeat(n), inv_z: vec![s.focus_q as f32; n] };
        let (mut flat, mut total, mut exact, mut conv) = (f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::INFINITY);
        for k in 0..5 {
            r.render(&gpu, &s, &plate, [w, h]).expect("render");
            if k > 0 {
                flat = flat.min(r.times.flat);
                total = total.min(r.times.total);
                exact = exact.min(r.times.exact);
                conv = conv.min(r.times.conv);
            }
        }
        println!("{w} by {h}, {quality}: flat field {flat:.4} s of a frame of {total:.4} s, exact splat {exact:.4} s, band passes {conv:.4} s");
    }
}
