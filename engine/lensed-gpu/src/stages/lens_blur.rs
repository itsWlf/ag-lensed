// Lens blur stage: blurs the plate wherever the plate stage drew it this frame, with the field varying PSF atlas of core/psf.js and kernels/psf.wgsl.
// The drawn layer is copied into a scratch texture, cleared, and the blurred scratch is added back, before any direct path disk is added.
// For an export the plate layer is final after this stage, and the engine copies the export's plate layer once the plate effects drawn at a reduced size are upsampled into it.
// A new scene uploads the atlas and the taps only when they differ from those of the section the stage holds.

use super::{FrameCtx, Mode, Relensed};
use crate::gpu::{additive, bind, copy, entry, full, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::scene::PackedScene;
use wgpu::ShaderStages as S;

const PARAMS_BYTES: u64 = 32;

// The tables of a lens blur section that differ between the section `before` and `next`: "atlas" and "taps"; both when there is no section before.
// The pass parameters (sizes, mix, edge) are written for every section.
pub fn changed_tables(before: Option<&lensed_pack::scene::LensBlur>, next: &lensed_pack::scene::LensBlur) -> Vec<&'static str> {
    let mut out = vec![];
    if before.is_none_or(|b| b.atlas != next.atlas) {
        out.push("atlas");
    }
    if before.is_none_or(|b| b.taps != next.taps) {
        out.push("taps");
    }
    out
}

// The 3D texture of a PSF atlas, uploaded.
fn atlas_texture(gpu: &Gpu, a: &lensed_pack::scene::PsfAtlas) -> wgpu::Texture {
    let texture = gpu.create_texture(&wgpu::TextureDescriptor {
        label: Some("psfAtlas"),
        size: wgpu::Extent3d { width: a.field_cols, height: a.field_rows, depth_or_array_layers: a.tap_count },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &a.data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(a.field_cols * 8), rows_per_image: Some(a.field_rows) },
        wgpu::Extent3d { width: a.field_cols, height: a.field_rows, depth_or_array_layers: a.tap_count },
    );
    texture
}

struct Atlas {
    cols: u32,
    rows: u32,
    texture: wgpu::Texture,
    taps: wgpu::Buffer,
}

pub struct LensBlur {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    sampler: wgpu::Sampler,
    atlas: Option<Atlas>,
    // True when the last frame drew the blur.
    pub drawn: bool,
}

impl LensBlur {
    pub fn new(gpu: &Gpu, k: &Kernels) -> LensBlur {
        let module = gpu.module("psf.wgsl", k.get("psf.wgsl"));
        let f = S::FRAGMENT;
        let layout = gpu.layout(
            "psf",
            &[
                entry::uniform(0, f, false),
                entry::layer(1, f),
                entry::texture(2, f, true, wgpu::TextureViewDimension::D3),
                entry::sampler(3, f),
                entry::ro(4, f),
            ],
        );
        let pl = gpu.pipeline_layout("psf", &[&layout]);
        let pipeline = gpu.render(RenderDesc::new("psf add", &pl, &module, "vsPsf", "fsPsf", gpu.layer_format).blend(additive()));
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("psfAtlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        LensBlur { layout, pipeline, params: gpu.uniform("psfParams", PARAMS_BYTES), sampler, atlas: None, drawn: false }
    }

    // Uploads the scene's atlas and taps and writes the pass parameters, or drops the atlas when lensBlur is off.
    // `before` is the section of the scene before, whose tables the stage holds: an atlas or taps table equal to its own is not uploaded again (changed_tables).
    pub fn set_scene(&mut self, gpu: &Gpu, before: Option<&lensed_pack::scene::LensBlur>, s: &PackedScene) {
        let Some(lb) = s.stages.lens_blur.as_ref() else {
            if let Some(old) = self.atlas.take() {
                gpu.release(&old.texture);
                gpu.release(&old.taps);
            }
            return;
        };
        let a = &lb.atlas;
        let changed = changed_tables(before.filter(|_| self.atlas.is_some()), lb);
        let held = self.atlas.take();
        let (texture, taps) = match held {
            Some(h) => {
                let texture = if changed.contains(&"atlas") {
                    gpu.release(&h.texture);
                    atlas_texture(gpu, a)
                } else {
                    h.texture
                };
                let mut taps = h.taps;
                if changed.contains(&"taps") {
                    let size = lb.taps.len().div_ceil(16).max(1) * 16;
                    if taps.size() == size as u64 {
                        let mut padded = lb.taps.to_vec();
                        padded.resize(size, 0);
                        gpu.write(&taps, 0, &padded);
                    } else {
                        gpu.release(&taps);
                        taps = gpu.buffer_with("psfTaps", &lb.taps, wgpu::BufferUsages::STORAGE);
                    }
                }
                (texture, taps)
            }
            None => (atlas_texture(gpu, a), gpu.buffer_with("psfTaps", &lb.taps, wgpu::BufferUsages::STORAGE)),
        };
        let mut w = [0u32; 8];
        w[..5].copy_from_slice(&[lb.cols, lb.rows, a.field_cols, a.field_rows, a.tap_count]);
        w[5] = lb.mix.to_bits();
        w[6] = lb.edge;
        gpu.write(&self.params, 0, bytemuck::cast_slice(&w));
        self.atlas = Some(Atlas { cols: lb.cols, rows: lb.rows, texture, taps });
    }

    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) {
        if ctx.mode != Mode::Frame && ctx.mode != Mode::Export && ctx.mode != Mode::Capture {
            return;
        }
        self.drawn = false;
        let only = ctx.exports.is_some_and(|e| e.only);
        // The depth of field stage's frame holds the lens's blur already.
        if ctx.isolate.is_none() && !only && ctx.plate_loaded && ctx.scene.enabled.lens_blur && !super::depth_of_field::active(ctx.scene) {
            // The atlas is built for the size the plate effects are drawn at, the size of the layer it blurs.
            let size = ctx.scene.plate_effects_size();
            let ready = self.atlas.as_ref().is_some_and(|a| a.cols == size[0] && a.rows == size[1]);
            // The layer the plate stage drew the plate into: the primary layer for an export in relensed mode, else the plate layer.
            let (target, drawn) = if ctx.relensed == Some(Relensed::Primary) {
                (&ctx.layers.primary, ctx.plate_drawn.primary)
            } else {
                (&ctx.layers.plate, ctx.plate_drawn.plate)
            };
            if ready && drawn {
                self.blur_into(gpu, encoder, target);
            }
        }
    }

    fn blur_into(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture) {
        // The scratch comes from the pool (pool.rs) and goes back once the blur is encoded.
        let scratch = &gpu.scratch(
            "blurScratch",
            [target.width(), target.height()],
            target.format(),
            crate::gpu::SCRATCH_USAGE,
        );
        let atlas = self.atlas.as_ref().unwrap();
        copy(encoder, target, scratch);
        crate::gpu::clear(encoder, target);
        let atlas_view = atlas.texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D3), ..Default::default() });
        let group = gpu.bind_group(
            "psf",
            &self.layout,
            &[
                bind::buffer(0, &self.params),
                bind::view(1, &crate::gpu::view(scratch)),
                bind::view(2, &atlas_view),
                bind::sampler(3, &self.sampler),
                bind::buffer(4, &atlas.taps),
            ],
        );
        full(encoder, target, &self.pipeline, &group);
        gpu.give_scratch(scratch.clone());
        self.drawn = true;
    }
}
