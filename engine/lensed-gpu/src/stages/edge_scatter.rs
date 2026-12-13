// Edge scatter stage: the Gaussian splats of the rims' and walls' diffuse scatter (kernels/edgescatter.wgsl).
// It draws into the pattern layer at edgeScatter.gain, which the splat colors carry, and for an export also into the edgeScatter export texture, as the lens contamination draws its own layer.

use super::{FrameCtx, Mode};
use crate::gpu::{additive, bind, entry, pass, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::pack;
use crate::scene::PackedScene;
use wgpu::ShaderStages as S;

pub struct SceneState {
    params: wgpu::Buffer,
    splats: wgpu::Buffer,
    count: u32,
}

impl SceneState {
    // Releases the buffers of the state.
    pub fn release(self, gpu: &Gpu) {
        gpu.release(&[self.params, self.splats][..]);
    }

    // Retires the buffers of the state until the next submit.
    pub fn retire(self, gpu: &Gpu) {
        gpu.retire(&[self.params, self.splats][..]);
    }
}

pub struct EdgeScatter {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    scene: Option<SceneState>,
}

impl EdgeScatter {
    pub fn new(gpu: &Gpu, k: &Kernels) -> EdgeScatter {
        let module = gpu.module("edgescatter.wgsl", k.get("edgescatter.wgsl"));
        let (v, f) = (S::VERTEX, S::FRAGMENT);
        let layout = gpu.layout("edgeScatter", &[entry::uniform(0, v | f, false), entry::ro(1, v | f)]);
        let pl = gpu.pipeline_layout("edgeScatter", &[&layout]);
        EdgeScatter {
            pipeline: gpu.render(RenderDesc::new("edgeScatter", &pl, &module, "vsSplat", "fsSplat", gpu.layer_format).blend(additive())),
            layout,
            scene: None,
        }
    }

    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) {
        if let Some(old) = self.scene.take() {
            old.release(gpu);
        }
        self.scene = Self::state(gpu, s.stages.edge_scatter.as_ref());
    }

    // The tables of an edge scatter section.
    pub fn state(gpu: &Gpu, section: Option<&lensed_pack::scene::EdgeScatter>) -> Option<SceneState> {
        let e = section?;
        // Splat colors carry the pre-scale of the ghost and pattern layers.
        let k = gpu.ghost_pre_scale;
        Some(SceneState {
            params: gpu.buffer_with("edgeScatterParams", &e.params, wgpu::BufferUsages::UNIFORM),
            splats: gpu.buffer_with("edgeScatterSplats", &pack::scaled(&e.splats, 8, &[4, 5, 6], k), wgpu::BufferUsages::STORAGE),
            count: e.count,
        })
    }

    fn draw(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture) {
        self.draw_state(gpu, encoder, target, None);
    }

    // Draws the splats of `state`, or of the scene's own section when it is None, into `target`.
    pub fn draw_state(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture, state: Option<&SceneState>) {
        let Some(st) = state.or(self.scene.as_ref()) else { return };
        if st.count == 0 {
            return;
        }
        let group = gpu.bind_group("edgeScatter", &self.layout, &[bind::buffer(0, &st.params), bind::buffer(1, &st.splats)]);
        let v = view(target);
        // The splats draw in parts of INSTANCES_PER_PART instances, each submitted on its own (Gpu::part).
        for range in crate::gpu::instance_parts(0..st.count) {
            {
                let mut rp = pass(encoder, &v, None);
                rp.set_pipeline(&self.pipeline);
                rp.set_bind_group(0, &group, &[]);
                rp.draw(0..6, range);
            }
            let _ = gpu.part(encoder);
        }
    }

    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) {
        if (ctx.mode != Mode::Frame && ctx.mode != Mode::Export) || !ctx.post_frame() {
            return;
        }
        self.draw(gpu, encoder, &ctx.layers.patterns);
        if let Some(t) = ctx.exports.and_then(|e| e.edge_scatter.as_ref()) {
            self.draw(gpu, encoder, t);
        }
    }
}
