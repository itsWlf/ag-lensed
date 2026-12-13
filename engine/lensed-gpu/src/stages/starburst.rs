// Starburst stage: one diffraction billboard per emitter (kernels/starburst.wgsl) into the pattern layer at sensor resolution.
// For an export it draws into its own texture at the sensor size, which is then added to the pattern layer.
// The pattern texture with its mip levels, the billboards, and the parameters (lod for the sensor pixel) come from the packed scene.
// With starburst.fieldDependent the scene also carries the field patterns and one draw per texture (scene::StarburstDraw), each with its own bind group.

use super::{FrameCtx, Helpers, Mode};
use crate::gpu::{additive, bind, entry, pass, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::pack;
use crate::scene::PackedScene;
use wgpu::ShaderStages as S;

pub struct SceneState {
    // One bind group per texture, and the draws as (texture, first, count).
    groups: Vec<wgpu::BindGroup>,
    draws: Vec<(usize, u32, u32)>,
    // The textures with the tables each was uploaded from, which a later scene with the same tables draws from again.
    textures: Vec<(lensed_pack::scene::StarburstTexture, wgpu::Texture)>,
    // The parameter and billboard buffers.
    buffers: Vec<wgpu::Buffer>,
}

impl SceneState {
    // Releases the buffers of the state and each texture `kept` does not draw from.
    pub fn release(self, gpu: &Gpu, kept: Option<&SceneState>) {
        gpu.release(&self.buffers);
        for (_, t) in &self.textures {
            if !kept.is_some_and(|k| k.textures.iter().any(|(_, other)| other == t)) {
                gpu.release(t);
            }
        }
    }
}

pub struct Starburst {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    scene: Option<SceneState>,
}

impl Starburst {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Starburst {
        let module = gpu.module("starburst.wgsl", k.get("starburst.wgsl"));
        let vf = S::VERTEX | S::FRAGMENT;
        let layout = gpu.layout(
            "starburst",
            &[
                entry::uniform(0, vf, false),
                entry::ro(1, vf),
                entry::texture(2, S::FRAGMENT, true, wgpu::TextureViewDimension::D2),
                entry::sampler(3, S::FRAGMENT),
                entry::ro(4, S::FRAGMENT),
            ],
        );
        let pl = gpu.pipeline_layout("starburst", &[&layout]);
        let pipeline = gpu.render(RenderDesc::new("starburst", &pl, &module, "vsStarburst", "fsStarburst", gpu.layer_format).blend(additive()));
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        Starburst { layout, pipeline, sampler, scene: None }
    }

    fn upload(gpu: &Gpu, t: &lensed_pack::scene::StarburstTexture, label: &str) -> wgpu::Texture {
        let texture = gpu.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: t.size, height: t.size, depth_or_array_layers: 1 },
            mip_level_count: t.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (mip, level) in t.levels.iter().enumerate() {
            let n = (t.size >> mip).max(1);
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: mip as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                level,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(n * 8), rows_per_image: Some(n) },
                wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 },
            );
        }
        texture
    }

    // Sets the scene's section, keeping the textures of the last scene whose tables are the same.
    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) {
        let old = self.scene.take();
        self.scene = self.state_from(gpu, s.stages.starburst.as_ref(), old.as_ref());
        if let Some(old) = old {
            old.release(gpu, self.scene.as_ref());
        }
    }

    // Retires a state made by `state` until the next submit, keeping the textures the scene's own state draws from.
    pub fn retire_state(&self, gpu: &Gpu, state: Option<SceneState>) {
        if let Some(st) = state {
            gpu.retire(&st.buffers);
            for (_, t) in &st.textures {
                if !self.scene.as_ref().is_some_and(|k| k.textures.iter().any(|(_, other)| other == t)) {
                    gpu.retire(t);
                }
            }
        }
    }

    // The textures, tables, and draws of a starburst section, or None for a section that draws nothing.
    pub fn state(&self, gpu: &Gpu, section: Option<&lensed_pack::scene::Starburst>) -> Option<SceneState> {
        self.state_from(gpu, section, self.scene.as_ref())
    }

    // As state, taking each texture from `kept` when it holds one uploaded from the same tables.
    fn state_from(&self, gpu: &Gpu, section: Option<&lensed_pack::scene::Starburst>, kept: Option<&SceneState>) -> Option<SceneState> {
        let sb = section?;
        let t = sb.texture.as_ref()?;
        let texture = |t: &lensed_pack::scene::StarburstTexture, label: &str| match kept.and_then(|k| k.textures.iter().find(|(source, _)| source == t)) {
            Some((_, texture)) => texture.clone(),
            None => Self::upload(gpu, t, label),
        };
        let mut sources = vec![(t.clone(), texture(t, "starburst"))];
        for f in &sb.fields {
            sources.push((f.clone(), texture(f, "starburstField")));
        }
        let textures: Vec<&wgpu::Texture> = sources.iter().map(|(_, texture)| texture).collect();
        let params = gpu.buffer_with("starburstParams", &sb.params, wgpu::BufferUsages::UNIFORM);
        // Billboard color and core fill carry the pre-scale of the ghost and pattern layers; a billboard is 16 words, its color words 4 to 6 and its fill words 12 to 14.
        let billboards =
            gpu.buffer_with("starburstBillboards", &pack::scaled(&sb.billboards, 16, &[4, 5, 6, 12, 13, 14], gpu.ghost_pre_scale), wgpu::BufferUsages::STORAGE);
        // The far field outlines, one zero point when the scene has none.
        let points: &[u8] = if sb.outlines.0.is_empty() { &[0u8; 16] } else { &sb.outlines.0 };
        let outlines = gpu.buffer_with("starburstOutlines", points, wgpu::BufferUsages::STORAGE);
        let groups = textures
            .iter()
            .map(|tex| {
                gpu.bind_group(
                    "starburst",
                    &self.layout,
                    &[bind::buffer(0, &params), bind::buffer(1, &billboards), bind::view(2, &view(tex)), bind::sampler(3, &self.sampler), bind::buffer(4, &outlines)],
                )
            })
            .collect();
        let draws = if sb.draws.is_empty() { vec![(0, 0, sb.count)] } else { sb.draws.iter().map(|d| (d.texture as usize, d.first, d.count)).collect() };
        Some(SceneState { groups, draws, textures: sources, buffers: vec![params, billboards, outlines] })
    }

    fn draw(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture) {
        self.draw_state(encoder, target, None);
    }

    // Draws the billboards of `state`, or of the scene's own section when it is None, into `target`.
    pub fn draw_state(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture, state: Option<&SceneState>) {
        let Some(st) = state.or(self.scene.as_ref()) else { return };
        if st.draws.iter().all(|d| d.2 == 0) {
            return;
        }
        let v = view(target);
        let mut rp = pass(encoder, &v, None);
        rp.set_pipeline(&self.pipeline);
        for &(texture, first, count) in &st.draws {
            if count == 0 {
                continue;
            }
            rp.set_bind_group(0, &st.groups[texture], &[]);
            rp.draw(0..6, first..first + count);
        }
    }

    pub fn encode(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx, helpers: &Helpers) {
        if (ctx.mode != Mode::Frame && ctx.mode != Mode::Export) || !ctx.post_frame() || !ctx.scene.enabled.starburst {
            return;
        }
        let own = ctx.exports.and_then(|e| e.starburst.as_ref());
        let target = own.unwrap_or(&ctx.layers.patterns);
        self.draw(encoder, target);
        if let Some(t) = own {
            helpers.accumulate(gpu, encoder, t, &ctx.layers.patterns);
        }
    }
}
