// Times the depth of field stage on a layered plate over a focus sweep and writes the last frame as float RGB; ignored by default.
// Env: RIG (rig JSON), DEPTH (EXR layers, nearest first, separated by ;), UNIT (depth unit, m when left out), QUALITY (depthOfField.quality, the rig's when left out), FOCI (focus distances in mm separated by ,), ENGINE (1 to time the engine's set_scene as well), OUT (raw float RGB of the last frame).
use std::path::PathBuf;

use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_pack::plate::{depth_unit_mm, read_depth_plate, DepthLayerFile, DepthPlateOptions};
use lensed_pack::{pack_scene, SceneInput};

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

#[test]
#[ignore]
fn dof_speed() {
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(env("RIG").expect("RIG")).unwrap()).unwrap();
    if let Some(q) = env("QUALITY") {
        raw["depthOfField"] = serde_json::json!({ "enabled": true, "quality": q });
    }
    let base = raw["sensor"]["focusDistanceMm"].as_f64().unwrap();
    let foci: Vec<f64> = env("FOCI").map_or(vec![base, base * 1.01, base * 0.99, base], |s| s.split(',').map(|v| v.parse().unwrap()).collect());
    let rig0 = lensed_core::Rig::from_value(&raw).expect("rig");
    let files: Vec<DepthLayerFile> = env("DEPTH").expect("DEPTH").split(';').map(|p| DepthLayerFile { path: PathBuf::from(p), layer: None, depth_channel: None, depth: None }).collect();
    let unit = env("UNIT").unwrap_or("m".into());
    let options = DepthPlateOptions { colorspace: None, unit_mm: depth_unit_mm(&unit).unwrap(), inverse: false, ..Default::default() };
    let dp = std::sync::Arc::new(read_depth_plate(&files, &options, rig0.working_space()).expect("depth plate"));
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let t = std::time::Instant::now();
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("gpu");
    let kernels = Kernels::load(None).unwrap();
    eprintln!("device {:.3} s timestamps {}", t.elapsed().as_secs_f64(), gpu.timestamps);
    let t = std::time::Instant::now();
    let mut r = DofRenderer::new(&gpu, &kernels).expect("renderer");
    eprintln!("pipelines {:.3} s", t.elapsed().as_secs_f64());
    let mut last = vec![];
    let mut plate: Option<DofPlate> = None;
    for (i, &focus) in foci.iter().enumerate() {
        let mut v = raw.clone();
        v["sensor"]["focusDistanceMm"] = serde_json::json!(focus);
        let rig = lensed_core::Rig::from_value(&v).expect("rig");
        let input = SceneInput { rig, emitters: vec![], plate: None, depth_plate: Some(dp.clone()), frame: 0, source: serde_json::Value::Null, options: Default::default(), images: Default::default() };
        let t = std::time::Instant::now();
        let scene = pack_scene(&input).expect("pack");
        let pack_s = t.elapsed().as_secs_f64();
        let section = scene.stages.depth_of_field.clone().expect("section");
        let out = scene.plate_effects_size();
        let p = scene.depth_plate.clone().unwrap();
        let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
        if plate.is_none() {
            plate = Some(DofPlate { id: 1, width: p.width, height: p.height, layers: p.layers, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) });
        }
        let t = std::time::Instant::now();
        last = r.render(&gpu, &section, plate.as_ref().unwrap(), out).expect("render");
        let wall = t.elapsed().as_secs_f64();
        let tm = r.times;
        eprintln!(
            "render {i} focus {focus:.1} mm out {}x{} pack {pack_s:.3} wall {wall:.3}: setup {:.3} conv {:.3} exact {:.3} flat {:.3} total {:.3}",
            out[0], out[1], tm.setup, tm.conv, tm.exact, tm.flat, tm.total
        );
    }
    if let Some(o) = env("OUT") {
        let bytes: Vec<u8> = last.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(o, bytes).unwrap();
    }
}
