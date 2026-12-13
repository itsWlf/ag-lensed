// Light the depth of field stage collects from a gray card 2 m away through the Double Gauss at f/2, at several output sizes and focus distances.
// A small frame and a plate coarser than the output must image the card as the matched plate does: the same frame mean and center, and the center as even in focus.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::dof_shot;

const GRAY: f32 = 0.18;
const CARD_M: f32 = 2.0;

fn rig(cols: u32, rows: u32, focus_mm: f64) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(cols);
    raw["sensor"]["rows"] = serde_json::json!(rows);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * rows as f64 / cols as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "pupilSamples": 48 });
    Rig::from_value(&raw).expect("rig")
}

fn card(w: u32, h: u32) -> DofPlate {
    let n = (w * h) as usize;
    DofPlate { id: (w as u64) << 16 | h as u64, width: w, height: h, layers: 1, rgba: [GRAY, GRAY, GRAY, 1.0].repeat(n), inv_z: vec![1.0 / CARD_M; n] }
}

// The frame's green mean, and the mean, least, and largest green value over the middle fifth of each side.
fn measure(img: &[f32], w: u32, h: u32) -> (f64, f64, f32, f32) {
    let (w, h) = (w as usize, h as usize);
    let (mut all, mut mid, mut n, mut lo, mut hi) = (0.0f64, 0.0f64, 0usize, f32::MAX, f32::MIN);
    for y in 0..h {
        for x in 0..w {
            let v = img[3 * (y * w + x) + 1];
            all += v as f64;
            if (2 * x).abs_diff(w) * 5 < w && (2 * y).abs_diff(h) * 5 < h {
                mid += v as f64;
                n += 1;
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
    }
    (all / (w * h) as f64, mid / n as f64, lo, hi)
}

#[test]
fn small_frames_and_coarse_plates_collect_the_light_of_a_matched_plate() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let mut render = |out: [u32; 2], plate: [u32; 2], focus_mm: f64| {
        let rg = rig(out[0], out[1], focus_mm);
        let img = r.render_rig(&gpu, &rg, &dof_shot(&rg).unwrap(), &card(plate[0], plate[1]), out).expect("render");
        measure(&img, out[0], out[1])
    };
    for focus in [2000.0, 600.0, 1e6] {
        // The reference: a 768 by 432 frame from a plate of the same size.
        let (m0, c0, lo0, hi0) = render([768, 432], [768, 432], focus);
        // A frame of 192 by 108 has under two nodes of the default spacing across it.
        let (m1, c1, _, _) = render([192, 108], [192, 108], focus);
        // A plate of 96 by 54 pixels under the reference frame.
        let (m2, c2, lo2, hi2) = render([768, 432], [96, 54], focus);
        println!("focus {focus} mm: matched mean {m0:.4} center {c0:.4} ({lo0:.4} to {hi0:.4}); small frame mean {m1:.4} center {c1:.4}; coarse plate mean {m2:.4} center {c2:.4} ({lo2:.4} to {hi2:.4})");
        assert!(c0 > 0.85 * GRAY as f64 && c0 < 1.05 * GRAY as f64, "focus {focus}: the center keeps the card's value ({c0})");
        assert!((m1 / m0 - 1.0).abs() < 0.03 && (c1 / c0 - 1.0).abs() < 0.03, "focus {focus}: the small frame's mean {m1} and center {c1} against {m0} and {c0}");
        assert!((m2 / m0 - 1.0).abs() < 0.03 && (c2 / c0 - 1.0).abs() < 0.03, "focus {focus}: the coarse plate's mean {m2} and center {c2} against {m0} and {c0}");
        let spread = |lo: f32, hi: f32, c: f64| (hi - lo) as f64 / c;
        assert!(spread(lo2, hi2, c2) < spread(lo0, hi0, c0) + 0.06, "focus {focus}: the coarse plate's center spans {lo2} to {hi2} against {lo0} to {hi0}");
    }
}
