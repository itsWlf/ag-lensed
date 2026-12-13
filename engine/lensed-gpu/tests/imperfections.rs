// Renders the ghosts of a bright point light and a bokeh chart through one rig with a surface figure error (surface.figure) on chosen surfaces, for each variant of FIGS; ignored by default.
// Env: LENS, OUT, PUPIL (depthOfField.pupilSamples), BOKEH_FOCUS (mm), FIGS (variants separated by ';', each name=ringsNm,ringsPeriodMm,irregularityNm,irregularityMm@surfaces, surfaces "all" or a list like 0,1), GHOST_FNUM, BOKEH_FNUM, SIZE (output width; height 9 / 16 of it).
use std::path::PathBuf;

use lensed_core::Rig;
use lensed_gpu::dof::{DofPlate, DofRenderer};
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::stages::depth_of_field::dof_shot;
use lensed_pack::{pack_scene, SceneInput};

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or(d.to_string())
}

fn write(path: PathBuf, v: &[f32]) {
    std::fs::write(path, v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
}

#[test]
#[ignore]
fn imperfections() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lens_path = env("LENS", "lenses/patents/photo/US004364644_Example01P.json");
    let out = std::env::var("OUT").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join("lensed_imperfections"));
    std::fs::create_dir_all(&out).unwrap();
    let w: u32 = env("SIZE", "1920").parse().unwrap();
    let h = w * 9 / 16;
    let base: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(&lens_path)).unwrap()).unwrap();
    let count = base["lens"]["surfaces"].as_array().unwrap().len();
    let figs = env("FIGS", "perfect=0,0.5,0,2@all");
    let gpu = Gpu::new(&DeviceOptions::default()).expect("gpu");
    let mut dof = DofRenderer::new(&gpu, &Kernels::load(None).unwrap()).expect("renderer");
    let mut engine = Engine::new(EngineOptions::default()).expect("engine");
    // The bokeh chart: 5 by 3 small bright discs on black at 50 m, one layer covering the frame.
    let (pw, ph) = (w, h);
    let n = (pw * ph) as usize;
    let mut rgba = vec![0.0f32; n * 4];
    let mut inv_z = vec![-1.0f32; n];
    for j in 0..3 {
        for i in 0..5 {
            let (x0, y0) = ((i as f32 + 0.5) / 5.0 * pw as f32, (j as f32 + 0.5) / 3.0 * ph as f32);
            for y in (y0 - 3.0) as i64..=(y0 + 3.0) as i64 {
                for x in (x0 - 3.0) as i64..=(x0 + 3.0) as i64 {
                    let d = ((x as f32 + 0.5 - x0).powi(2) + (y as f32 + 0.5 - y0).powi(2)).sqrt();
                    let a = (1.5 + 0.5 - d).clamp(0.0, 1.0);
                    if a > 0.0 {
                        let k = y as usize * pw as usize + x as usize;
                        rgba[4 * k..4 * k + 4].copy_from_slice(&[400.0 * a, 400.0 * a, 400.0 * a, a]);
                        inv_z[k] = 1.0 / 50.0;
                    }
                }
            }
        }
    }
    let plate = DofPlate { id: 1, width: pw, height: ph, layers: 1, rgba, inv_z };
    for spec in figs.split(';').filter(|s| !s.trim().is_empty()) {
        let (name, rest) = spec.split_once('=').unwrap();
        let (vals, where_) = rest.split_once('@').unwrap();
        let v: Vec<f64> = vals.split(',').map(|x| x.parse().unwrap()).collect();
        let surfaces: Vec<usize> = if where_ == "all" { (0..count).collect() } else { where_.split(',').map(|x| x.parse().unwrap()).collect() };
        let rig_at = |fnum: f64, focus_mm: f64, wide: bool| -> Rig {
            let mut raw = base.clone();
            raw["sensor"]["cols"] = serde_json::json!(w);
            raw["sensor"]["rows"] = serde_json::json!(h);
            raw["sensor"]["width"] = serde_json::json!(36.0);
            raw["sensor"]["height"] = serde_json::json!(36.0 * h as f64 / w as f64);
            raw["sensor"]["z"] = serde_json::json!("auto");
            raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus_mm);
            raw["iris"]["fNumber"] = serde_json::json!(fnum);
            raw["render"]["wavelengths"] = serde_json::json!(if wide { 9 } else { 5 });
            raw["render"]["ghostScale"] = serde_json::json!(1);
            raw["ghosts"]["gridSize"] = serde_json::json!(512);
            raw["starburst"]["enabled"] = serde_json::json!(false);
            raw["glare"]["enabled"] = serde_json::json!(false);
            for &k in &surfaces {
                if v.iter().any(|&x| x != 0.0) {
                    raw["lens"]["surfaces"][k]["figure"] = serde_json::json!({ "ringsNm": v[0], "ringsPeriodMm": v[1], "irregularityNm": v[2], "irregularityMm": v[3], "seed": 7 + k as u32 });
                }
            }
            raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": "full", "pupilSamples": env("PUPIL", "384").parse::<u32>().unwrap(), "exactThreshold": 1, "plateOverscan": 0 });
            Rig::from_value(&raw).expect("rig")
        };
        // Ghosts: one bright point light off axis at infinity.
        let rig = rig_at(env("GHOST_FNUM", "4").parse().unwrap(), 1e9, false);
        let e: lensed_core::Emitter = serde_json::from_value(serde_json::json!({ "dir": [0.12, 0.07, -0.9903], "distanceMm": 1e9, "radiance": [4e6, 4e6, 4e6], "angularRadius": 0.002 })).unwrap();
        let input = SceneInput { rig: rig.clone(), emitters: vec![e], plate: None, depth_plate: None, frame: 0, source: serde_json::Value::Null, options: Default::default(), images: Default::default() };
        let t = std::time::Instant::now();
        engine.set_scene(pack_scene(&input).expect("pack")).expect("set_scene");
        let set = engine.read_layers(&LayerRequest::only(&["ghosts".to_string(), "primary".to_string()], false)).expect("read_layers");
        for l in &set.layers {
            if l.key == "ghosts" || l.key == "primary" {
                write(out.join(format!("{name}_{}.f32", l.key)), &l.floats());
            }
        }
        let t_ghost = t.elapsed().as_secs_f64();
        // Bokeh: the chart focused at 0.6 m.
        let rig = rig_at(env("BOKEH_FNUM", "1.4").parse().unwrap(), env("BOKEH_FOCUS", "600").parse().unwrap(), true);
        let shot = dof_shot(&rig).expect("shot");
        let t = std::time::Instant::now();
        let img = dof.render_rig(&gpu, &rig, &shot, &plate, [w, h]).expect("dof");
        write(out.join(format!("{name}_bokeh.f32")), &img);
        println!("{name}: ghosts {t_ghost:.2} s, bokeh {:.2} s, surfaces {surfaces:?}, figure {v:?}", t.elapsed().as_secs_f64());
    }
    std::fs::write(out.join("size.txt"), format!("{w} {h}")).unwrap();
}
