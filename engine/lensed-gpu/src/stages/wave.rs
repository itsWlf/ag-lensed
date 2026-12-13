// Wave stage: one quad per emitter's wave image (kernels/wave.wgsl) into the primary layer, in place of the direct path's meshes.
// The images are rendered on the GPU from the plans of the packed scene (crate::wave, kernels/wave_render.wgsl) when the scene is set; an image whose plan is the one of the scene before is kept.

use std::sync::Arc;

use super::{FrameCtx, Mode};
use crate::gpu::{additive, bind, entry, pass, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::scene::PackedScene;
use crate::wave::WaveRender;
use wgpu::ShaderStages as S;

pub struct SceneState {
    // One bind group per image, in the order of the quads.
    groups: Vec<wgpu::BindGroup>,
    // The images with the vertices of the plan each was rendered from, which a later scene with the same plan draws from again.
    images: Vec<(Arc<Vec<u8>>, wgpu::Buffer)>,
    // The parameter and quad buffers.
    buffers: Vec<wgpu::Buffer>,
}

impl SceneState {
    // Releases the buffers of the state and each image `kept` does not draw from.
    fn release(self, gpu: &Gpu, kept: Option<&SceneState>) {
        gpu.release(&self.buffers);
        for (_, b) in &self.images {
            if !kept.is_some_and(|k| k.images.iter().any(|(_, other)| other == b)) {
                gpu.release(b);
            }
        }
    }
}

pub struct Wave {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    render: WaveRender,
    scene: Option<SceneState>,
}

impl Wave {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Wave {
        let module = gpu.module("wave.wgsl", k.get("wave.wgsl"));
        let vf = S::VERTEX | S::FRAGMENT;
        let layout = gpu.layout("wave", &[entry::uniform(0, vf, false), entry::ro(1, vf), entry::ro(2, S::FRAGMENT)]);
        let pl = gpu.pipeline_layout("wave", &[&layout]);
        let pipeline = gpu.render(RenderDesc::new("wave", &pl, &module, "vsWave", "fsWave", gpu.layer_format).blend(additive()));
        Wave { layout, pipeline, render: WaveRender::new(gpu, k), scene: None }
    }

    // Sets the scene's section, rendering each image whose plan the last scene did not hold.
    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) {
        let old = self.scene.take();
        self.scene = s.stages.wave.as_ref().map(|w| {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("waveImages") });
            let mut rendered = 0;
            let images: Vec<(Arc<Vec<u8>>, wgpu::Buffer)> = w
                .images
                .iter()
                .map(|plan| {
                    let id = plan.passes.first().map(|p| p.vertices.0.clone()).unwrap_or_default();
                    match old.as_ref().and_then(|o| o.images.iter().find(|(v, _)| Arc::ptr_eq(v, &id))) {
                        Some((_, b)) => (id, b.clone()),
                        None => {
                            rendered += 1;
                            (id, self.render.encode(gpu, &mut encoder, plan))
                        }
                    }
                })
                .collect();
            if rendered > 0 {
                gpu.submit([encoder.finish()]);
            }
            let params = gpu.buffer_with("waveParams", &w.params, wgpu::BufferUsages::UNIFORM);
            let quads = gpu.buffer_with("waveQuads", &w.quads, wgpu::BufferUsages::STORAGE);
            let groups = images.iter().map(|(_, b)| gpu.bind_group("wave", &self.layout, &[bind::buffer(0, &params), bind::buffer(1, &quads), bind::buffer(2, b)])).collect();
            SceneState { groups, images, buffers: vec![params, quads] }
        });
        if let Some(old) = old {
            old.release(gpu, self.scene.as_ref());
        }
    }

    // Adds the scene's wave images to the primary layer.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) {
        if ctx.mode == Mode::Present {
            return;
        }
        let Some(st) = self.scene.as_ref() else { return };
        if st.groups.is_empty() {
            return;
        }
        let v = view(&ctx.layers.primary);
        let mut rp = pass(encoder, &v, None);
        rp.set_pipeline(&self.pipeline);
        for (i, group) in st.groups.iter().enumerate() {
            rp.set_bind_group(0, group, &[]);
            rp.draw(0..6, i as u32..i as u32 + 1);
        }
    }
}
