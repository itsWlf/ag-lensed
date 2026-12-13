// The depth of field stage in the engine: a scene with a layered plate and depthOfField on draws the stage's frame into the plate layer, with neither the plate draw nor the lens blur.
// The plate is two layers at 240 by 135 pixels: a gray card with bright dots 20 m away, and a half covering square 1.2 m away; the Double Gauss is focused at 1.2 m.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::{pack_scene, DepthPlateImage, SceneInput};

const W: u32 = 240;
const H: u32 = 135;

fn input(mode: &str) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["sensor"]["cols"] = serde_json::json!(W);
    raw["sensor"]["rows"] = serde_json::json!(H);
    raw["sensor"]["width"] = serde_json::json!(36.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * H as f64 / W as f64);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1200.0);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": mode, "pupilSamples": 48, "nodePx": 64, "exactThreshold": 4 });
    let rig = lensed_core::Rig::from_value(&raw).expect("rig");
    let n = (W * H) as usize;
    let mut rgba = vec![0.0f32; 2 * n * 4];
    let mut depth = vec![0.0f32; 2 * n];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            // The near square covers the left half of the middle, half transparent at its right column.
            if (60..120).contains(&x) && (40..95).contains(&y) {
                let a = if x == 119 { 0.5 } else { 1.0 };
                rgba[4 * i..4 * i + 4].copy_from_slice(&[0.2 * a, 0.1 * a, 0.05 * a, a]);
                depth[i] = 1200.0;
            }
            let j = n + i;
            let dot = x % 24 == 12 && y % 24 == 12;
            let v = if dot { 50.0 } else { 0.18 };
            rgba[4 * j..4 * j + 4].copy_from_slice(&[v, v, v, 1.0]);
            depth[j] = 20000.0;
        }
    }
    let depth_plate = DepthPlateImage { width: W, height: H, layers: 2, rgba, depth_mm: depth };
    SceneInput { rig, emitters: vec![], plate: None, depth_plate: Some(std::sync::Arc::new(depth_plate)), frame: 0, source: serde_json::Value::Null, options: Default::default(), images: Default::default() }
}

fn plate_layer(engine: &mut Engine) -> Vec<f32> {
    let set = engine.read_layers(&LayerRequest::only(&["plate".to_string()], false)).expect("read_layers");
    set.layers.iter().find(|l| l.key == "plate").expect("the plate layer").floats()
}

#[test]
fn the_stage_draws_its_frame_into_the_plate_layer() {
    for mode in ["draft", "full"] {
        let scene = pack_scene(&input(mode)).expect("pack");
        assert!(scene.enabled.depth_of_field && scene.depth_plate.is_some() && scene.stages.depth_of_field.is_some());
        let section = scene.stages.depth_of_field.clone().unwrap();
        let p = scene.depth_plate.clone().unwrap();
        let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
        let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
        engine.set_scene(scene).expect("set_scene");
        let layer = plate_layer(&mut engine);
        // The stage's own render of the same section.
        let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
        let mut r = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
        let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
        let plate = DofPlate { id: 1, width: p.width, height: p.height, layers: p.layers, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) };
        let own = r.render(&gpu, &section, &plate, [W, H]).expect("render");
        assert_eq!(layer.len(), (W * H * 3) as usize);
        let mut worst = 0.0f32;
        let mut sum = 0.0f64;
        for i in 0..(W * H) as usize {
            for c in 0..3 {
                let (a, b) = (layer[3 * i + c], own[3 * i + c]);
                worst = worst.max((a - b).abs() / b.abs().max(0.05));
                sum += a as f64;
            }
        }
        let mean = sum / (3.0 * (W * H) as f64);
        println!("{mode}: plate layer mean {mean:.4}, largest relative difference to the stage's own render {worst:.2e}");
        assert!(mean > 0.1 && mean < 5.0, "{mode}: the plate layer holds the frame (mean {mean})");
        assert!(worst < 1e-3, "{mode}: the plate layer is the stage's frame (difference {worst})");
    }
}
