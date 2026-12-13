// Wave image render on the GPU (kernels/wave_render.wgsl): the render of lensed_core::wave::render_plan, from a plan packed by lensed_pack::stages::wave::plan_section.
// Per wavelength: the pupil's triangles are drawn onto an n by n Rg32Float grid, copied into a storage buffer, transformed (and for the transfer function method multiplied by the transfer function and transformed back), and read out into the image.
// The image is a storage buffer of out * out * 3 float32 values, row 0 at +y and column 0 at -x, in the units of WaveImage::rgb.

use crate::gpu::{bind, entry, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::Error;
use lensed_pack::scene::WavePlan;
use wgpu::ShaderStages as S;

// Bytes between the parameter blocks of the passes and of the transform steps, the dynamic offset alignment WebGPU guarantees.
const BLOCK: u64 = 256;
// Bytes of one pass's parameters, the Pass struct of kernels/wave_render.wgsl.
pub const PASS_BYTES: usize = 112;

pub struct WaveRender {
    raster_layout: wgpu::BindGroupLayout,
    compute_layout: wgpu::BindGroupLayout,
    raster: wgpu::RenderPipeline,
    load: wgpu::ComputePipeline,
    fft: wgpu::ComputePipeline,
    transfer: wgpu::ComputePipeline,
    readout: wgpu::ComputePipeline,
    spread: wgpu::ComputePipeline,
}

impl WaveRender {
    pub fn new(gpu: &Gpu, k: &Kernels) -> WaveRender {
        let module = gpu.module("wave_render.wgsl", k.get("wave_render.wgsl"));
        let raster_layout = gpu.layout("waveRaster", &[entry::uniform(0, S::VERTEX | S::FRAGMENT, true), entry::ro(1, S::VERTEX)]);
        let c = S::COMPUTE;
        let compute_layout = gpu.layout(
            "waveCompute",
            &[
                entry::uniform(0, c, true),
                entry::ro(2, c),
                entry::storage(3, c, false, false),
                entry::ro(4, c),
                entry::storage(5, c, false, false),
                entry::layer(6, c),
                entry::uniform(7, c, true),
                entry::storage(8, c, false, false),
            ],
        );
        let rl = gpu.pipeline_layout("waveRaster", &[&raster_layout]);
        let cl = gpu.pipeline_layout("waveCompute", &[&compute_layout]);
        WaveRender {
            raster: gpu.render(RenderDesc::new("wavePupil", &rl, &module, "vsPupil", "fsPupil", wgpu::TextureFormat::Rg32Float)),
            load: gpu.compute("waveLoad", Some(&cl), &module, "loadGrid"),
            fft: gpu.compute("waveFft", Some(&cl), &module, "fftStep"),
            transfer: gpu.compute("waveTransfer", Some(&cl), &module, "transfer"),
            readout: gpu.compute("waveReadout", Some(&cl), &module, "readout"),
            spread: gpu.compute("waveSpread", Some(&cl), &module, "spreadImage"),
            raster_layout,
            compute_layout,
        }
    }

    // Encodes the render of a plan into `encoder` and returns the image buffer; the grid, the field buffers, and the tables are retired until the next submit.
    pub fn encode(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, plan: &WavePlan) -> wgpu::Buffer {
        let (n, out) = (plan.grid, plan.out);
        let field_bytes = (n as u64) * (n as u64) * 8;
        let image_bytes = ((out as u64) * (out as u64) * 12).max(16);
        let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        let a = gpu.buffer("waveFieldA", field_bytes, wgpu::BufferUsages::STORAGE);
        let b = gpu.buffer("waveFieldB", field_bytes, wgpu::BufferUsages::STORAGE);
        let image = gpu.buffer("waveImage", image_bytes, usage);
        let spread_out = gpu.buffer("waveSpread", if plan.spread > 0.0 { image_bytes } else { 16 }, usage);
        let grid = gpu.texture("waveGrid", [n, n], wgpu::TextureFormat::Rg32Float, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
        let half = (n / 2) as usize;
        let tw: Vec<f32> = (0..half)
            .flat_map(|t| {
                let a = -2.0 * std::f64::consts::PI * t as f64 / n as f64;
                [a.cos() as f32, a.sin() as f32]
            })
            .collect();
        let twiddles = gpu.buffer_with("waveTwiddles", &crate::gpu::f32s(&tw), wgpu::BufferUsages::STORAGE);
        // The parameter blocks: one per pass, each at a multiple of BLOCK.
        let mut blocks = vec![0u8; plan.passes.len().max(1) * BLOCK as usize];
        for (k, p) in plan.passes.iter().enumerate() {
            blocks[k * BLOCK as usize..k * BLOCK as usize + p.params.0.len()].copy_from_slice(&p.params.0);
        }
        let params = gpu.buffer_with("waveParams", &blocks, wgpu::BufferUsages::UNIFORM);
        // The transform steps: p from 1 to n / 2 along rows, then along columns, forward then inverse.
        let log = n.trailing_zeros();
        let mut steps = vec![];
        for inverse in [0u32, 1] {
            for cols in [0u32, 1] {
                for s in 0..log {
                    steps.push([1u32 << s, cols, inverse, 0]);
                }
            }
        }
        let mut step_bytes = vec![0u8; steps.len() * BLOCK as usize];
        for (k, s) in steps.iter().enumerate() {
            step_bytes[k * BLOCK as usize..k * BLOCK as usize + 16].copy_from_slice(&crate::gpu::bytes_of_words(s));
        }
        let step_buffer = gpu.buffer_with("waveSteps", &step_bytes, wgpu::BufferUsages::UNIFORM);
        let grid_view = view(&grid);
        let group = |src: &wgpu::Buffer, dst: &wgpu::Buffer| {
            gpu.bind_group(
                "waveCompute",
                &self.compute_layout,
                &[
                    bind::sized(0, &params, crate::wave::PASS_BYTES as u64),
                    bind::buffer(2, src),
                    bind::buffer(3, dst),
                    bind::buffer(4, &twiddles),
                    bind::buffer(5, &image),
                    bind::view(6, &grid_view),
                    bind::sized(7, &step_buffer, 16),
                    bind::buffer(8, &spread_out),
                ],
            )
        };
        // into_a reads B and writes A, into_b reads A and writes B.
        let (into_a, into_b) = (group(&b, &a), group(&a, &b));
        let groups = |n: u32, size: u32| n.div_ceil(size);
        let mut vertex_buffers = vec![];
        for (k, p) in plan.passes.iter().enumerate() {
            let pass_offset = (k as u64 * BLOCK) as u32;
            let verts = gpu.buffer_with("waveVertices", &p.vertices.0, wgpu::BufferUsages::STORAGE);
            let raster_group = gpu.bind_group("waveRaster", &self.raster_layout, &[bind::sized(0, &params, PASS_BYTES as u64), bind::buffer(1, &verts)]);
            {
                let mut rp = crate::gpu::pass(encoder, &grid_view, Some([0.0; 4]));
                rp.set_pipeline(&self.raster);
                rp.set_bind_group(0, &raster_group, &[pass_offset]);
                rp.draw(0..(p.vertices.0.len() / 28) as u32, 0..1);
            }
            vertex_buffers.push(verts);
            let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("wave"), timestamp_writes: None });
            cp.set_pipeline(&self.load);
            cp.set_bind_group(0, &into_a, &[pass_offset, 0]);
            cp.dispatch_workgroups(groups(n, 8), groups(n, 8), 1);
            // The field is in A after the load and after every whole transform, which has an even count of steps.
            let mut in_a = true;
            let transform = |cp: &mut wgpu::ComputePass, inverse: u32, in_a: &mut bool| {
                cp.set_pipeline(&self.fft);
                for (k, s) in steps.iter().enumerate().filter(|(_, s)| s[2] == inverse) {
                    let g = if *in_a { &into_b } else { &into_a };
                    cp.set_bind_group(0, g, &[pass_offset, (k as u64 * BLOCK) as u32]);
                    if s[1] == 0 {
                        cp.dispatch_workgroups(groups(n / 2, 64), n, 1);
                    } else {
                        cp.dispatch_workgroups(groups(n, 64), n / 2, 1);
                    }
                    *in_a = !*in_a;
                }
            };
            transform(&mut cp, 0, &mut in_a);
            if plan.method == 0 {
                cp.set_pipeline(&self.transfer);
                cp.set_bind_group(0, if in_a { &into_b } else { &into_a }, &[pass_offset, 0]);
                cp.dispatch_workgroups(groups(n, 8), groups(n, 8), 1);
                in_a = !in_a;
                transform(&mut cp, 1, &mut in_a);
            }
            // The readout reads src: B for into_a, A for into_b.
            cp.set_pipeline(&self.readout);
            cp.set_bind_group(0, if in_a { &into_b } else { &into_a }, &[pass_offset, 0]);
            cp.dispatch_workgroups(groups(out, 8), groups(out, 8), 1);
        }
        let result = if plan.spread > 0.0 && !plan.passes.is_empty() {
            let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("waveSpread"), timestamp_writes: None });
            cp.set_pipeline(&self.spread);
            cp.set_bind_group(0, &into_a, &[0, 0]);
            cp.dispatch_workgroups(groups(out, 8), groups(out, 8), 1);
            drop(cp);
            gpu.retire(&image);
            spread_out
        } else {
            gpu.retire(&spread_out);
            image
        };
        gpu.retire(&[a, b, twiddles, params, step_buffer][..]);
        gpu.retire(&vertex_buffers);
        gpu.retire(&grid);
        result
    }

    // Renders a plan and reads the image back: out * out * 3 values.
    pub async fn read(&self, gpu: &Gpu, plan: &WavePlan) -> Result<Vec<f32>, Error> {
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("waveRender") });
        let image = self.encode(gpu, &mut encoder, plan);
        let size = image.size();
        let staging = gpu.buffer("waveReadback", size, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        encoder.copy_buffer_to_buffer(&image, 0, &staging, 0, size);
        gpu.submit([encoder.finish()]);
        gpu.map_wait(&staging, size).await?;
        let values = {
            let mapped = staging.get_mapped_range(0..size).map_err(|e| Error::new(format!("map failed: {e:?}")))?;
            mapped.as_chunks::<4>().0.iter().take((plan.out * plan.out * 3) as usize).map(|c| f32::from_le_bytes(*c)).collect()
        };
        staging.unmap();
        gpu.release(&staging);
        gpu.release(&image);
        Ok(values)
    }
}
