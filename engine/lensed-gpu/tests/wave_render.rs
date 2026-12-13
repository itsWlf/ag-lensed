// The GPU render of a wave plan (kernels/wave_render.wgsl) against the CPU reference (lensed_core::wave::render_plan).
// Plans of a point source at infinity 10 degrees off axis on the Canon FD 50 mm f/1.2 L of US 4,364,644 at f/2, at focus distances and frames that take both propagation methods and both readouts, and one with an extended source's spread.
// Over the pixels above 1 percent of the image's peak the GPU image must be within 1 percent rms of the CPU image, and its sum within 0.5 percent.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::color::{spectral_rgb_weights, WorkingSpace};
use lensed_core::wave::{render_plan, wave_plan, WaveMethod, WaveOptions};
use lensed_core::Rig;
use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_gpu::wave::WaveRender;
use lensed_pack::stages::wave::plan_section;

fn rig(focus: f64) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/patents/photo/US004364644_Example01P.json")).unwrap()).unwrap();
    raw["iris"]["fNumber"] = serde_json::json!(2.0);
    raw["sensor"]["z"] = serde_json::json!("auto");
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus);
    Rig::from_value(&raw).unwrap()
}

#[test]
fn the_gpu_render_is_the_cpu_render() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::on_backends(&DeviceOptions::default(), Some(backend)).expect("device");
    let render = WaveRender::new(&gpu, &Kernels::load(None).expect("kernels"));
    let lambdas: Vec<f64> = vec![450.0, 550.0, 650.0];
    let weights = spectral_rgb_weights(&lambdas, WorkingSpace::Rec709);
    let base = WaveOptions { source_mm: 1e9, field: [0.0, 10f64.to_radians().tan()], out: 128, half_mm: None, center: None, grid: 1024, rays: 129, lambdas, weights, method: None, reach_mm: None };
    let mut methods = vec![];
    for (focus, spread, out, half) in [(400.0, 0.0, 128, None), (1500.0, 0.0, 128, None), (8000.0, 0.0, 128, None), (1e9, 0.0, 128, None), (1e9, 0.0, 32, Some(0.5)), (1500.0, 3.5, 128, None)] {
        let plan = wave_plan(&rig(focus), &WaveOptions { out, half_mm: half, ..base.clone() }).expect("plan");
        let section = plan_section(&plan, spread);
        let mut cpu = render_plan(&plan).rgb;
        if spread > 0.0 {
            // The disc average of lensed_pack::stages::wave, which the GPU's spreadImage runs.
            let r = spread.ceil() as isize;
            let taps: Vec<(isize, isize)> = (-r..=r).flat_map(|y| (-r..=r).map(move |x| (x, y))).filter(|&(x, y)| ((x * x + y * y) as f64).sqrt() <= spread).collect();
            let n = out as isize;
            let mut spreadout = vec![0.0; cpu.len()];
            for j in 0..n {
                for i in 0..n {
                    for c in 0..3 {
                        let s: f64 = taps.iter().filter(|&&(x, y)| i + x >= 0 && j + y >= 0 && i + x < n && j + y < n).map(|&(x, y)| cpu[(((j + y) * n + i + x) * 3) as usize + c]).sum();
                        spreadout[((j * n + i) * 3) as usize + c] = s / taps.len() as f64;
                    }
                }
            }
            cpu = spreadout;
        }
        let gpu_image = pollster::block_on(render.read(&gpu, &section)).expect("gpu render");
        let peak = cpu.iter().fold(0.0f64, |m, &v| m.max(v));
        let (mut n, mut sq, mut mean) = (0.0, 0.0, 0.0);
        for (a, b) in cpu.iter().zip(&gpu_image) {
            if *a > 0.01 * peak {
                n += 1.0;
                mean += a;
                sq += (a - *b as f64).powi(2);
            }
        }
        let rms = (sq / n).sqrt() / (mean / n);
        let ratio = gpu_image.iter().map(|&v| v as f64).sum::<f64>() / cpu.iter().sum::<f64>();
        let points = lensed_core::wave::readout(&plan, &plan.passes[0]).points;
        println!("focus {focus} mm, {:?}, grid {}, {} pixels, points {points}, spread {spread}: rms {rms:.2e} of the mean, sum ratio {ratio:.6}", plan.method, plan.grid, out);
        assert!(rms < 0.01, "focus {focus}: the GPU image differs by {rms} rms");
        assert!((ratio - 1.0).abs() < 0.005, "focus {focus}: the GPU image holds {ratio} of the CPU image's light");
        methods.push((plan.method, points == 0));
    }
    assert!(methods.iter().any(|m| m.0 == WaveMethod::Transfer) && methods.iter().any(|m| m.0 == WaveMethod::Single), "both methods ran: {methods:?}");
    assert!(methods.iter().any(|m| m.1) && methods.iter().any(|m| !m.1), "both readouts ran: {methods:?}");
}
