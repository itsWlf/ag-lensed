// Color of an in focus gray plate through the depth of field stage over an iris rack (docs/schema/depthoffield.md): the frame center keeps the plate value in every channel at every f-number.
// The SIGMA Cine FF Classic 50mm lookalike is focused at 1000 km with 9 wavelengths and 128 pupil samples; the gray card lies 5 m away.
// At f/36 the center kernel's 550 nm image is a point at float32 resolution, the case splatTriangle must keep the light of.
// Each rung of depthOfField.quality keeps the center within the same tolerance at f/2.8 and f/11.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::stages::depth_of_field::{dof_frame, dof_shot, DofGeometry};

const W: u32 = 192;
const H: u32 = 108;
const GRAY: f32 = 0.18;
const CARD_M: f32 = 5.0;

fn rig(mode: &str, f_number: f64) -> Rig {
    rig_with(f_number, serde_json::json!({ "enabled": true, "mode": mode, "pupilSamples": 128, "exactThreshold": 0.01 }))
}

fn rig_with(f_number: f64, dof: serde_json::Value) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/lookalike/sigma-cine-ff-classic/sigma-cine-ff-classic.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1e9);
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    raw["render"]["wavelengths"] = serde_json::json!(9);
    raw["depthOfField"] = dof;
    Rig::from_value(&raw).expect("rig")
}

// The mean of each channel over the 4 by 4 pixels at the frame center.
fn center(img: &[f32]) -> [f64; 3] {
    let mut m = [0.0f64; 3];
    for y in H as usize / 2 - 2..H as usize / 2 + 2 {
        for x in W as usize / 2 - 2..W as usize / 2 + 2 {
            for (c, v) in m.iter_mut().enumerate() {
                *v += img[(y * W as usize + x) * 3 + c] as f64 / 16.0;
            }
        }
    }
    m
}

#[test]
fn an_in_focus_gray_plate_keeps_its_color_at_every_stop() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let n = (W * H) as usize;
    let plate = DofPlate { id: 1, width: W, height: H, layers: 1, rgba: [GRAY, GRAY, GRAY, 1.0].repeat(n), inv_z: vec![1.0 / CARD_M; n] };
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    // Every stop is rendered before the check, so a failure lists each stop that is off.
    let mut failures = Vec::new();
    for mode in ["draft", "full"] {
        for f_number in [2.8, 11.0, 22.0, 36.0] {
            let rg = rig(mode, f_number);
            let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
            let frame = r.render(&gpu, &s, &plate, [W, H]).expect("render");
            let c = center(&frame);
            println!("{mode} f/{f_number}: center over the plate {:.4} {:.4} {:.4}", c[0] / GRAY as f64, c[1] / GRAY as f64, c[2] / GRAY as f64);
            for (k, v) in c.iter().enumerate() {
                if (v / GRAY as f64 - 1.0).abs() >= 0.03 {
                    failures.push(format!("{mode} f/{f_number}: channel {k} center {v} not within 3 percent of {GRAY}"));
                }
            }
            if (c[0] / c[1] - 1.0).abs() >= 0.015 || (c[2] / c[1] - 1.0).abs() >= 0.015 {
                failures.push(format!("{mode} f/{f_number}: center {c:?} not gray within 1.5 percent"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("
"));
}

// Every rung of depthOfField.quality keeps the in focus gray at the frame center within the same 3 percent, at f/2.8 and f/11.
#[test]
fn every_quality_rung_keeps_the_in_focus_gray() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let n = (W * H) as usize;
    let plate = DofPlate { id: 1, width: W, height: H, layers: 1, rgba: [GRAY, GRAY, GRAY, 1.0].repeat(n), inv_z: vec![1.0 / CARD_M; n] };
    let g = DofGeometry { out: [W, H], plate: [W, H], overscan: 0.0 };
    let mut failures = Vec::new();
    for rung in lensed_core::rig::DEPTH_OF_FIELD_RUNGS {
        for f_number in [2.8, 11.0] {
            let rg = rig_with(f_number, serde_json::json!({ "enabled": true, "quality": rung.quality }));
            assert_eq!(rg.depth_of_field.pupil_samples, rung.pupil_samples);
            let s = dof_frame(&rg, &dof_shot(&rg).unwrap(), &g).expect("section");
            let frame = r.render(&gpu, &s, &plate, [W, H]).expect("render");
            let c = center(&frame);
            println!("{} f/{f_number}: center over the plate {:.4} {:.4} {:.4}", rung.quality, c[0] / GRAY as f64, c[1] / GRAY as f64, c[2] / GRAY as f64);
            for (k, v) in c.iter().enumerate() {
                if (v / GRAY as f64 - 1.0).abs() >= 0.03 {
                    failures.push(format!("{} f/{f_number}: channel {k} center {v} not within 3 percent of {GRAY}", rung.quality));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("
"));
}
