// Glare stage: the veiling glare halo of every emitter into a glare layer, then the glare layer and the uniform veil added to the target (kernels/glare.wgsl).
// It draws into the pattern layer at sensor resolution; for an export it draws into its own texture at the sensor size, which is then added to the pattern layer.

use super::{FrameCtx, Helpers, Mode};
use crate::gpu::{additive, bind, entry, full, pass, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::pack;
use crate::scene::PackedScene;
use wgpu::ShaderStages as S;

pub struct SceneState {
    params: wgpu::Buffer,
    halos: wgpu::Buffer,
    count: u32,
    kernel: wgpu::Texture,
}

impl SceneState {
    // Releases the kernel and buffers of the state.
    pub fn release(self, gpu: &Gpu) {
        gpu.release(&[self.params, self.halos][..]);
        gpu.release(&self.kernel);
    }

    // Retires the kernel and buffers of the state until the next submit.
    pub fn retire(self, gpu: &Gpu) {
        gpu.retire(&[self.params, self.halos][..]);
        gpu.retire(&self.kernel);
    }
}

pub struct Glare {
    halo_layout: wgpu::BindGroupLayout,
    merge_layout: wgpu::BindGroupLayout,
    halo: wgpu::RenderPipeline,
    merge: wgpu::RenderPipeline,
    scene: Option<SceneState>,
}

impl Glare {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Glare {
        let module = gpu.module("glare.wgsl", k.get("glare.wgsl"));
        let (v, f) = (S::VERTEX, S::FRAGMENT);
        let halo_layout =
            gpu.layout("glareHalo", &[entry::uniform(0, v | f, false), entry::ro(1, v | f), entry::texture(2, f, false, wgpu::TextureViewDimension::D1)]);
        let merge_layout = gpu.layout("glareMerge", &[entry::uniform(0, f, false), entry::layer(3, f)]);
        let hpl = gpu.pipeline_layout("glareHalo", &[&halo_layout]);
        let mpl = gpu.pipeline_layout("glareMerge", &[&merge_layout]);
        let fmt = gpu.layer_format;
        Glare {
            halo: gpu.render(RenderDesc::new("glareHalo", &hpl, &module, "vsHalo", "fsHalo", fmt).blend(additive())),
            merge: gpu.render(RenderDesc::new("glareMerge", &mpl, &module, "vsMerge", "fsMerge", fmt).blend(additive())),
            halo_layout,
            merge_layout,
            scene: None,
        }
    }

    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) {
        if let Some(old) = self.scene.take() {
            old.release(gpu);
        }
        self.scene = Self::state(gpu, s.stages.glare.as_ref());
    }

    // The kernel and tables of a glare section.
    pub fn state(gpu: &Gpu, section: Option<&lensed_pack::scene::Glare>) -> Option<SceneState> {
        let g = section?;
        let kernel = gpu.create_texture(&wgpu::TextureDescriptor {
            label: Some("glareKernel"),
            size: wgpu::Extent3d { width: g.kernel.count, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D1,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            kernel.as_image_copy(),
            &g.kernel.data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(g.kernel.count * 4), rows_per_image: None },
            wgpu::Extent3d { width: g.kernel.count, height: 1, depth_or_array_layers: 1 },
        );
        // Halo colors and the veil carry the pre-scale of the ghost and pattern layers.
        let k = gpu.ghost_pre_scale;
        Some(SceneState {
            params: gpu.buffer_with("glareParams", &pack::scaled(&g.params, 12, &[8, 9, 10], k), wgpu::BufferUsages::UNIFORM),
            halos: gpu.buffer_with("glareHalos", &pack::scaled(&g.halos, 8, &[4, 5, 6], k), wgpu::BufferUsages::STORAGE),
            count: g.count,
            kernel,
        })
    }

    fn draw(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture) {
        self.draw_state(gpu, encoder, target, None);
    }

    // Draws the halos of `state`, or of the scene's own section when it is None, into the glare layer and adds it and the veil to `target`.
    pub fn draw_state(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture, state: Option<&SceneState>) {
        let Some(st) = state.or(self.scene.as_ref()) else { return };
        // The glare layer, halos only in the target's units, comes from the pool (pool.rs) and goes back once the merge is encoded.
        let layer = &gpu.scratch(
            "glareLayer",
            [target.width(), target.height()],
            target.format(),
            crate::gpu::SCRATCH_USAGE,
        );
        let kernel_view = st.kernel.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D1), ..Default::default() });
        let halo_group =
            gpu.bind_group("glareHalo", &self.halo_layout, &[bind::buffer(0, &st.params), bind::buffer(1, &st.halos), bind::view(2, &kernel_view)]);
        let merge_group = gpu.bind_group("glareMerge", &self.merge_layout, &[bind::buffer(0, &st.params), bind::view(3, &view(layer))]);
        // The halos draw in parts of INSTANCES_PER_PART instances, each submitted on its own (Gpu::part); the first part clears the glare layer.
        let v = view(layer);
        for (i, range) in crate::gpu::instance_parts(0..st.count).into_iter().enumerate() {
            {
                let mut rp = pass(encoder, &v, if i == 0 { Some([0.0; 4]) } else { None });
                if st.count > 0 {
                    rp.set_pipeline(&self.halo);
                    rp.set_bind_group(0, &halo_group, &[]);
                    rp.draw(0..6, range);
                }
            }
            if st.count > 0 {
                let _ = gpu.part(encoder);
            }
        }
        full(encoder, target, &self.merge, &merge_group);
        gpu.give_scratch(layer.clone());
    }

    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx, helpers: &Helpers) {
        if (ctx.mode != Mode::Frame && ctx.mode != Mode::Export) || !ctx.post_frame() || !ctx.scene.enabled.glare {
            return;
        }
        let own = ctx.exports.and_then(|e| e.glare.as_ref());
        let target = own.unwrap_or(&ctx.layers.patterns);
        self.draw(gpu, encoder, target);
        if let Some(t) = own {
            helpers.accumulate(gpu, encoder, t, &ctx.layers.patterns);
        }
    }
}
