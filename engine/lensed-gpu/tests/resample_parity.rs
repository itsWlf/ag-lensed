// kernels/resample.wgsl against its CPU reference, lensed_core::resample::resample, for every filter of render.outputFilter.
// Layers of positive values with sharp spots are upsampled at the factors of render.flareOutput and at a size that is no multiple of the source's, on an rgba32float target.
// The GPU sums 16 float32 products per channel in another order than the float64 reference, so they agree to a few float32 steps of the largest term: 1e-5 of the value, or of 1 below 1.
// Runs on the first backend with an adapter.

use lensed_core::resample::{resample, OutputFilter};
use lensed_gpu::export::read_rgba32;
use lensed_gpu::gpu::{available_backends, DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_gpu::stages::resample::Resampler;

// A deterministic RGB image of values in [0, 1) with 3 percent of them at up to 1000.
fn image(w: u32, h: u32, seed: u32) -> Vec<f32> {
    let mut s = seed.wrapping_mul(2654435761).wrapping_add(1);
    (0..w * h * 3)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let u = s as f32 / u32::MAX as f32;
            if u > 0.97 {
                1000.0 * u
            } else {
                u
            }
        })
        .collect()
}

#[test]
fn the_kernel_matches_the_cpu_reference() {
    let backend = available_backends().expect("backends").into_iter().next().expect("an adapter");
    let gpu = Gpu::shared(&DeviceOptions::default(), Some(backend)).expect("device");
    let kernels = Kernels::load(None).expect("kernels");
    let mut resampler = Resampler::new(&gpu, &kernels);
    let fmt = wgpu::TextureFormat::Rgba32Float;
    for filter in [OutputFilter::Cubic, OutputFilter::Hermite] {
        for (sw, sh, dw, dh) in [(120u32, 80u32, 240u32, 160u32), (60, 40, 240, 160), (30, 20, 240, 160), (23, 13, 91, 50)] {
            let rgb = image(sw, sh, sw * 7 + sh);
            let rgba: Vec<f32> = rgb.chunks(3).flat_map(|p| [p[0], p[1], p[2], 0.0]).collect();
            let src = gpu.texture_with("resample source", [sw, sh], fmt, 16, bytemuck::cast_slice(&rgba));
            let dst = gpu.texture(
                "resample target",
                [dw, dh],
                fmt,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            resampler.encode(&gpu, &mut encoder, &src, &dst, filter);
            let got = pollster::block_on(read_rgba32(&gpu, encoder, &dst)).expect("read back");
            let want = resample(&rgb, sw, sh, 3, dw, dh, filter);
            let worst = got.iter().zip(&want).map(|(a, b)| ((a - b).abs() / b.abs().max(1.0)) as f64).fold(0.0, f64::max);
            let (sg, sc) = (got.iter().map(|&v| v as f64).sum::<f64>(), want.iter().map(|&v| v as f64).sum::<f64>());
            let (wi, _) = got.iter().zip(&want).enumerate().map(|(i, (a, b))| (i, ((a - b).abs() / b.abs().max(1.0)) as f64)).fold((0, 0.0), |m, v| if v.1 > m.1 { v } else { m });
            println!("worst at value {wi}: pixel {} {} channel {}, GPU {} CPU {}", (wi / 3) as u32 % dw, (wi / 3) as u32 / dw, wi % 3, got[wi], want[wi]);
            println!("{filter:?} {sw}x{sh} to {dw}x{dh}: largest relative difference {worst:.2e}, sums {sg:.6} GPU and {sc:.6} CPU");
            assert!(worst < 1e-5, "{filter:?} {sw}x{sh} to {dw}x{dh}: largest relative difference {worst:e}");
            gpu.release(&[src, dst][..]);
        }
    }
}
