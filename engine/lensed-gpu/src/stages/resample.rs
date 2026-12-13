// Upsampling of a layer drawn at a reduced size (render.flareOutput, render.plateEffectsOutput) to its output size with kernels/resample.wgsl, as lensed_core::resample::resample computes it on the CPU.
// One parameter buffer is kept per source size, target size, and filter, so passes of different sizes encoded for one submit each read their own.

use crate::gpu::{bind, entry, full, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use lensed_core::resample::OutputFilter;
use std::collections::HashMap;
use wgpu::ShaderStages as S;

// Byte size of ResampleParams in kernels/resample.wgsl.
const PARAMS_BYTES: u64 = 32;

// Parameter buffers kept before the oldest are released.
const MAX_PARAMS: usize = 64;

type ParamsKey = ([u32; 2], [u32; 2], OutputFilter);

pub struct Resampler {
    module: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    params: Vec<(ParamsKey, wgpu::Buffer)>,
    // The passes encoded since the engine was made, for the checks.
    pub passes: u64,
}

impl Resampler {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Resampler {
        let module = gpu.module("resample.wgsl", k.get("resample.wgsl"));
        let f = S::FRAGMENT;
        let layout = gpu.layout("resample", &[entry::uniform(0, f, false), entry::layer(1, f)]);
        let pipeline_layout = gpu.pipeline_layout("resample", &[&layout]);
        Resampler { module, layout, pipeline_layout, pipelines: HashMap::new(), params: Vec::new(), passes: 0 }
    }

    // The parameter buffer of a source size, target size, and filter, written when it is made.
    fn params(&mut self, gpu: &Gpu, key: ParamsKey) -> wgpu::Buffer {
        if let Some((_, b)) = self.params.iter().find(|(k, _)| *k == key) {
            return b.clone();
        }
        if self.params.len() >= MAX_PARAMS {
            let (_, old) = self.params.remove(0);
            gpu.retire(&old);
        }
        let (src, dst, filter) = key;
        let (b, c) = filter.bc();
        let mut w = [0u32; 8];
        w[..4].copy_from_slice(&[src[0], src[1], dst[0], dst[1]]);
        w[4] = (b as f32).to_bits();
        w[5] = (c as f32).to_bits();
        let buffer = gpu.uniform("resampleParams", PARAMS_BYTES);
        gpu.write(&buffer, 0, bytemuck::cast_slice(&w));
        self.params.push((key, buffer.clone()));
        buffer
    }

    // Writes `src` resampled with `filter` to the size of `dst` into every channel of `dst`.
    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, src: &wgpu::Texture, dst: &wgpu::Texture, filter: OutputFilter) {
        let key = ([src.width(), src.height()], [dst.width(), dst.height()], filter);
        let params = self.params(gpu, key);
        let format = dst.format();
        let pipeline = self
            .pipelines
            .entry(format)
            .or_insert_with(|| gpu.render(RenderDesc::new("resample", &self.pipeline_layout, &self.module, "vsResample", "fsResample", format)));
        let group = gpu.bind_group("resample", &self.layout, &[bind::buffer(0, &params), bind::view(1, &view(src))]);
        full(encoder, dst, pipeline, &group);
        self.passes += 1;
    }
}
