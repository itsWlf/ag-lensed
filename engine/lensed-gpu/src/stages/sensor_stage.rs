// Sensor stage (kernels/sensor.wgsl): bloom from the light that reaches the sensor (the plate, the primary layer, the ghost layer, and the pattern layer), and one halation splat per emitter, into their layers, then those layers into the primary layer.
// The plate is added into the primary layer so the stage reads the sum, then removed again unless the primary layer is about to be cleared (render.primary off with bloom on).
// The bloom source is a copy of that sum with the ghost and pattern layers added at unit gains with the flare tint.

use super::{FrameCtx, Helpers, Mode};
use crate::gpu::{additive, bind, copy, entry, full, pass, view, words, Gpu, Held, RenderDesc};
use crate::kernels::Kernels;
use crate::scene::PackedScene;
use wgpu::ShaderStages as S;

// Byte size of the BloomTile struct in sensor.wgsl.
const BLOOM_TILE_BYTES: u64 = 32;

// Byte size of the LensLightParams struct in sensor.wgsl.
const LENS_LIGHT_BYTES: u64 = 32;

// Workgroup size of bloomTiles per axis (BLOOM_TILE_WORKGROUP).
const TILE_WORKGROUP: u32 = 8;

struct BloomState {
    core: wgpu::Buffer,
    tail: wgpu::Buffer,
    tile: u32,
    levels: u32,
    downsample: u32,
    core_on: bool,
    tail_on: bool,
}

pub struct HalationState {
    group: wgpu::BindGroup,
    count: u32,
    held: Held,
}

impl HalationState {
    // Releases the buffers of the state.
    pub fn release(self, gpu: &Gpu) {
        gpu.release(&self.held);
    }
}

pub struct SensorStage {
    splat_layout: wgpu::BindGroupLayout,
    merge_layout: wgpu::BindGroupLayout,
    tiles_layout: wgpu::BindGroupLayout,
    bloom_layout: wgpu::BindGroupLayout,
    upsample_layout: wgpu::BindGroupLayout,
    lens_light_layout: wgpu::BindGroupLayout,
    lens_light: wgpu::RenderPipeline,
    lens_light_params: wgpu::Buffer,
    splat: wgpu::RenderPipeline,
    merge: wgpu::RenderPipeline,
    bloom_draw: wgpu::RenderPipeline,
    upsample: wgpu::RenderPipeline,
    tiles: wgpu::ComputePipeline,
    bloom_args: wgpu::Buffer,
    tile_buffer: Option<wgpu::Buffer>,
    bloom: Option<BloomState>,
    halation: Option<HalationState>,
    // The bloom and halation layers of the last frame, in the primary layer's units.
    pub bloom_layer: Option<wgpu::Texture>,
    pub halation_layer: Option<wgpu::Texture>,
}

impl SensorStage {
    pub fn new(gpu: &Gpu, k: &Kernels) -> SensorStage {
        let module = gpu.module("sensor.wgsl", k.get("sensor.wgsl"));
        let (v, f, c) = (S::VERTEX, S::FRAGMENT, S::COMPUTE);
        let splat_layout = gpu.layout("sensorSplat", &[entry::uniform(0, v | f, false), entry::ro(1, v | f)]);
        let merge_layout = gpu.layout("sensorMerge", &[entry::layer(2, f)]);
        let tiles_layout = gpu
            .layout("bloomTiles", &[entry::uniform(3, c, false), entry::layer(4, c), entry::storage(5, c, false, false), entry::storage(6, c, false, false)]);
        let bloom_layout = gpu.layout("bloomDraw", &[entry::uniform(3, v | f, false), entry::ro(7, v | f)]);
        let upsample_layout = gpu.layout("bloomUpsample", &[entry::uniform(3, f, false), entry::layer(8, f)]);
        let lens_light_layout = gpu.layout("bloomLensLight", &[entry::uniform(9, f, false), entry::layer(10, f), entry::layer(11, f)]);
        let fmt = gpu.layer_format;
        let draw = |label: &str, layout: &wgpu::BindGroupLayout, vs: &str, fs: &str| {
            let pl = gpu.pipeline_layout(label, &[layout]);
            gpu.render(RenderDesc::new(label, &pl, &module, vs, fs, fmt).blend(additive()))
        };
        SensorStage {
            splat: draw("sensorSplat", &splat_layout, "vsSplat", "fsSplat"),
            merge: draw("sensorMerge", &merge_layout, "vsMerge", "fsMerge"),
            bloom_draw: draw("bloomDraw", &bloom_layout, "vsBloom", "fsBloom"),
            upsample: draw("bloomUpsample", &upsample_layout, "vsMerge", "fsUpsample"),
            lens_light: draw("bloomLensLight", &lens_light_layout, "vsMerge", "fsLensLight"),
            lens_light_params: gpu.uniform("bloomLensLightParams", LENS_LIGHT_BYTES),
            lens_light_layout,
            tiles: gpu.compute("bloomTiles", Some(&gpu.pipeline_layout("bloomTiles", &[&tiles_layout])), &module, "bloomTiles"),
            bloom_args: gpu.buffer("bloomArgs", 16, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST),
            splat_layout,
            merge_layout,
            tiles_layout,
            bloom_layout,
            upsample_layout,
            tile_buffer: None,
            bloom: None,
            halation: None,
            bloom_layer: None,
            halation_layer: None,
        }
    }

    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) {
        if let Some(b) = self.bloom.take() {
            gpu.release(&[b.core, b.tail][..]);
        }
        if let Some(h) = self.halation.take() {
            h.release(gpu);
        }
        // A part that is off releases its layers and tiles.
        let st = s.stages.sensor_stage.as_ref();
        if st.is_none_or(|x| x.bloom.is_none()) {
            gpu.retire(&self.bloom_layer.take());
            gpu.retire(&self.tile_buffer.take());
        }
        if st.is_none_or(|x| x.halation.is_none()) {
            gpu.retire(&self.halation_layer.take());
        }
        let Some(st) = st else { return };
        if let Some(b) = st.bloom.as_ref() {
            // BloomParams words: fraction at 6, pixel at 7, tileSize at 9, tileLevels at 14.
            let core = words(&b.core);
            let tail = words(&b.tail);
            self.bloom = Some(BloomState {
                core: gpu.buffer_with("bloomCoreParams", &b.core, wgpu::BufferUsages::UNIFORM),
                tail: gpu.buffer_with("bloomTailParams", &b.tail, wgpu::BufferUsages::UNIFORM),
                tile: core[9],
                levels: core[14],
                downsample: f32::from_bits(tail[7]).round() as u32,
                core_on: f32::from_bits(core[6]) > 0.0,
                tail_on: f32::from_bits(tail[6]) > 0.0,
            });
        }
        self.halation = self.halation_state(gpu, Some(st));
    }

    // The halation splats of a sensor stage section.
    pub fn halation_state(&self, gpu: &Gpu, section: Option<&lensed_pack::scene::SensorStage>) -> Option<HalationState> {
        let h = section?.halation.as_ref()?;
        let mut held = Held::default();
        let params = held.buffer(gpu.buffer_with("sensorParams", &h.params, wgpu::BufferUsages::UNIFORM));
        let splats = held.buffer(gpu.buffer_with("sensorSplats", &h.splats, wgpu::BufferUsages::STORAGE));
        let group = gpu.bind_group("sensorSplat", &self.splat_layout, &[bind::buffer(0, &params), bind::buffer(1, &splats)]);
        Some(HalationState { group, count: h.count, held })
    }

    // Swaps the halation splats the stage draws with `state`, for a frame presented with the emitters of a playback cache entry; a second call with what the first left in `state` restores them.
    pub fn swap_halation(&mut self, state: &mut Option<HalationState>) {
        std::mem::swap(&mut self.halation, state);
    }

    fn layer(gpu: &Gpu, slot: &mut Option<wgpu::Texture>, label: &str, size: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
        let fits = slot.as_ref().is_some_and(|t| t.width() == size[0] && t.height() == size[1] && t.format() == format);
        if !fits {
            gpu.retire(&slot.take());
            *slot = Some(gpu.texture(
                label,
                size,
                format,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            ));
        }
        slot.clone().unwrap()
    }

    // The light that reaches the sensor, in the primary layer's units: a copy of the primary layer (with the plate merged) plus the ghost and pattern layers at unit gains with the flare tint.
    fn encode_bloom_source(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) -> wgpu::Texture {
        let primary = &ctx.layers.primary;
        let (w, h) = (primary.width(), primary.height());
        // The source comes from the pool (pool.rs); encode gives it back once the bloom is encoded.
        let source = gpu.scratch(
            "bloomSource",
            [w, h],
            primary.format(),
            crate::gpu::SCRATCH_USAGE,
        );
        copy(encoder, primary, &source);
        let t = ctx.scene.render.flare_tint.map(|c| c as f32);
        let params = [t[0], t[1], t[2], 1.0 / ctx.ghost_pre_scale, w as f32, h as f32, 0.0, 0.0];
        gpu.write(&self.lens_light_params, 0, bytemuck::cast_slice(&params));
        let group = gpu.bind_group(
            "bloomLensLight",
            &self.lens_light_layout,
            &[bind::buffer(9, &self.lens_light_params), bind::view(10, &view(&ctx.layers.ghosts)), bind::view(11, &view(&ctx.layers.patterns))],
        );
        full(encoder, &source, &self.lens_light, &group);
        source
    }

    fn encode_bloom(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, source: &wgpu::Texture, target: &wgpu::Texture) {
        let Some(b) = self.bloom.as_ref() else { return };
        let (w, h) = (target.width(), target.height());
        let mut needed = 0u64;
        for l in 0..b.levels {
            let side = b.tile << l;
            needed += (w.div_ceil(side) * h.div_ceil(side)) as u64;
        }
        let fits = self.tile_buffer.as_ref().is_some_and(|t| t.size() >= needed.max(1) * BLOOM_TILE_BYTES);
        if !fits {
            gpu.retire(&self.tile_buffer.take());
            self.tile_buffer = Some(gpu.buffer("bloomTiles", needed.max(1) * BLOOM_TILE_BYTES, wgpu::BufferUsages::STORAGE));
        }
        let tiles = self.tile_buffer.as_ref().unwrap();
        let d = b.downsample;
        let bloom_layer = Self::layer(gpu, &mut self.bloom_layer, "bloomLayer", [w, h], target.format());
        let tail_layer = gpu.scratch(
            "bloomTailLayer",
            [w.div_ceil(d), h.div_ceil(d)],
            target.format(),
            crate::gpu::SCRATCH_USAGE,
        );
        let tiles_group = gpu.bind_group(
            "bloomTiles",
            &self.tiles_layout,
            &[bind::buffer(3, &b.core), bind::view(4, &view(source)), bind::buffer(5, tiles), bind::buffer(6, &self.bloom_args)],
        );
        let core_group = gpu.bind_group("bloomCore", &self.bloom_layout, &[bind::buffer(3, &b.core), bind::buffer(7, tiles)]);
        let tail_group = gpu.bind_group("bloomTail", &self.bloom_layout, &[bind::buffer(3, &b.tail), bind::buffer(7, tiles)]);
        let up_group = gpu.bind_group("bloomUpsample", &self.upsample_layout, &[bind::buffer(3, &b.tail), bind::view(8, &view(&tail_layer))]);
        // Six vertices per tile quad; bloomTiles counts the tiles into the instance count.
        gpu.write(&self.bloom_args, 0, bytemuck::cast_slice(&[6u32, 0, 0, 0]));
        {
            let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("bloomTiles"), timestamp_writes: None });
            cp.set_pipeline(&self.tiles);
            cp.set_bind_group(0, &tiles_group, &[]);
            cp.dispatch_workgroups(w.div_ceil(b.tile).div_ceil(TILE_WORKGROUP), h.div_ceil(b.tile).div_ceil(TILE_WORKGROUP), b.levels);
        }
        for (layer, group, on) in [(&bloom_layer, &core_group, b.core_on), (&tail_layer, &tail_group, b.tail_on)] {
            let v = view(layer);
            let mut rp = pass(encoder, &v, Some([0.0; 4]));
            if on {
                rp.set_pipeline(&self.bloom_draw);
                rp.set_bind_group(0, group, &[]);
                rp.draw_indirect(&self.bloom_args, 0);
            }
        }
        full(encoder, &bloom_layer, &self.upsample, &up_group);
        gpu.give_scratch(tail_layer);
    }

    fn encode_halation(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture) {
        let layer = Self::layer(gpu, &mut self.halation_layer, "halationLayer", [target.width(), target.height()], target.format());
        let Some(hs) = self.halation.as_ref() else { return };
        let v = view(&layer);
        // The splats draw in parts of INSTANCES_PER_PART instances, each submitted on its own (Gpu::part); the first part clears the layer.
        for (i, range) in crate::gpu::instance_parts(0..hs.count).into_iter().enumerate() {
            {
                let mut rp = pass(encoder, &v, if i == 0 { Some([0.0; 4]) } else { None });
                if hs.count > 0 {
                    rp.set_pipeline(&self.splat);
                    rp.set_bind_group(0, &hs.group, &[]);
                    rp.draw(0..6, range);
                }
            }
            if hs.count > 0 {
                let _ = gpu.part(encoder);
            }
        }
    }

    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx, helpers: &Helpers) {
        let traced = (ctx.mode == Mode::Frame || ctx.mode == Mode::Export) && ctx.post_frame();
        if !traced && ctx.mode != Mode::Present {
            return;
        }
        let e = &ctx.scene.enabled;
        if !(e.bloom || e.halation) {
            return;
        }
        let primary_hidden = !ctx.scene.render.primary && ctx.draws_primary;
        let target = &ctx.layers.primary;
        if ctx.plate_loaded {
            helpers.merge_plate(gpu, encoder, ctx.layers, true);
        }
        if e.bloom && self.bloom.is_some() {
            let source = self.encode_bloom_source(gpu, encoder, ctx);
            self.encode_bloom(gpu, encoder, &source, target);
            gpu.give_scratch(source);
        }
        if e.halation {
            self.encode_halation(gpu, encoder, target);
        }
        if primary_hidden {
            crate::gpu::clear(encoder, target);
        }
        for (on, layer) in [(e.bloom, &self.bloom_layer), (e.halation, &self.halation_layer)] {
            if !on {
                continue;
            }
            if let Some(l) = layer {
                let group = gpu.bind_group("sensorMerge", &self.merge_layout, &[bind::view(2, &view(l))]);
                full(encoder, target, &self.merge, &group);
            }
        }
        if ctx.plate_loaded && !primary_hidden {
            helpers.merge_plate(gpu, encoder, ctx.layers, false);
        }
    }
}
