// Lens contamination stage (kernels/contamination.wgsl).
// encode_iris multiplies the iris mask by the screen transmission, so dust, scratches, smudges, and haze show in the direct path and every ghost.
// encode draws the dust diffraction halos, the scratch streaks, and the smudge and haze scatter, at contamination.gain, into the pattern layer and the contamination export texture, whether or not the starburst and the glare are on.
// A halo fragment takes its sensor point from its pixel center and the target's size (one small uniform buffer per target size), so its value does not depend on the size of its quad.
// A new scene uploads only the tables of its section that differ from those of the section the stage holds (changed_tables): into the buffer or texture it has when the size is the same, else into a new one.
// The defocused disks of the drops and dust of the front element and the pane are drawn after the halos and patterns: the sources' drop cones into a light texture of the target's size with a layer per cone class (fsDropSource), then the disks of every particle at each pixel (fsDisks).

use super::{FrameCtx, Mode};
use crate::gpu::{additive, bind, entry, multiply, pass, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::pack;
use crate::scene::{DustLens, DustScreen, PackedScene};
use crate::trace::IRIS_FORMAT;
use lensed_pack::scene::DustDisks;
use std::collections::HashMap;
use std::sync::Mutex;
use wgpu::ShaderStages as S;

// The tables of a lens contamination section whose bytes differ between the section `before` and `next`, by name: "screen.params", "screen.discs", "screen.segs", "screen.cells", "screen.composed", and "lens.haloParams", "lens.halos", "lens.kernel", "lens.scatterParams", "lens.scatter", "lens.waves", "lens.fractions", "lens.disks".
// Every table of a part (the screen, the lens patterns) that `before` lacks is listed; a part `next` lacks lists nothing.
pub fn changed_tables(before: Option<&lensed_pack::scene::Dust>, next: &lensed_pack::scene::Dust) -> Vec<&'static str> {
    let mut out = vec![];
    if let Some(n) = &next.screen {
        let b = before.and_then(|d| d.screen.as_ref());
        let differs = |same: fn(&DustScreen, &DustScreen) -> bool| b.is_none_or(|b| !same(b, n));
        if differs(|a, b| a.params == b.params) {
            out.push("screen.params");
        }
        if differs(|a, b| a.discs == b.discs) {
            out.push("screen.discs");
        }
        if differs(|a, b| a.segs == b.segs) {
            out.push("screen.segs");
        }
        if differs(|a, b| a.cells == b.cells) {
            out.push("screen.cells");
        }
        if differs(|a, b| a.composed == b.composed) {
            out.push("screen.composed");
        }
    }
    if let Some(n) = &next.lens {
        let b = before.and_then(|d| d.lens.as_ref());
        let differs = |same: fn(&DustLens, &DustLens) -> bool| b.is_none_or(|b| !same(b, n));
        if differs(|a, b| a.halo_params == b.halo_params) {
            out.push("lens.haloParams");
        }
        if differs(|a, b| a.halos == b.halos) {
            out.push("lens.halos");
        }
        if differs(|a, b| a.kernel == b.kernel) {
            out.push("lens.kernel");
        }
        if differs(|a, b| a.scatter_params == b.scatter_params) {
            out.push("lens.scatterParams");
        }
        if differs(|a, b| a.scatter == b.scatter) {
            out.push("lens.scatter");
        }
        if differs(|a, b| a.waves == b.waves) {
            out.push("lens.waves");
        }
        if differs(|a, b| a.fractions == b.fractions) {
            out.push("lens.fractions");
        }
        // The disk tables are listed when either section has them.
        if (n.disks.is_some() || b.is_some_and(|b| b.disks.is_some())) && differs(|a, b| a.disks == b.disks) {
            out.push("lens.disks");
        }
    }
    out
}

// Writes `bytes` into the buffer of `slot` when its size is that of a buffer made from them, else replaces it with one made from them and releases the old one; true when replaced.
fn refresh_buffer(gpu: &Gpu, slot: &mut wgpu::Buffer, label: &str, bytes: &[u8], usage: wgpu::BufferUsages) -> bool {
    let size = bytes.len().div_ceil(16).max(1) * 16;
    if slot.size() == size as u64 {
        let mut padded = bytes.to_vec();
        padded.resize(size, 0);
        gpu.write(slot, 0, &padded);
        return false;
    }
    let old = std::mem::replace(slot, gpu.buffer_with(label, bytes, usage));
    gpu.release(&old);
    true
}

// Writes `bytes` into the texture of `slot` when it has the size given, else replaces it with one made from them and releases the old one; true when replaced.
fn refresh_texture(gpu: &Gpu, slot: &mut wgpu::Texture, label: &str, size: [u32; 2], format: wgpu::TextureFormat, bytes_per_texel: u32, bytes: &[u8]) -> bool {
    if slot.width() == size[0] && slot.height() == size[1] {
        gpu.queue.write_texture(
            slot.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size[0] * bytes_per_texel), rows_per_image: Some(size[1]) },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        return false;
    }
    let old = std::mem::replace(slot, gpu.texture_with(label, size, format, bytes_per_texel, bytes));
    gpu.release(&old);
    true
}

// The composed texture screen of a section, or the 1 by 1 transmission of 1 without texture images: its size and bytes.
fn composed_of(sc: &DustScreen) -> ([u32; 2], Vec<u8>) {
    match &sc.composed {
        Some(c) => ([c.width, c.height], c.data.0.clone()),
        None => ([1, 1], 1.0f32.to_le_bytes().to_vec()),
    }
}

struct Screen {
    group: wgpu::BindGroup,
    params: wgpu::Buffer,
    discs: wgpu::Buffer,
    segs: wgpu::Buffer,
    cells: wgpu::Buffer,
    composed: wgpu::Texture,
}

impl Screen {
    fn new(gpu: &Gpu, layout: &wgpu::BindGroupLayout, sc: &DustScreen) -> Screen {
        let storage = wgpu::BufferUsages::STORAGE;
        let (size, bytes) = composed_of(sc);
        let composed = gpu.texture_with("contaminationComposed", size, wgpu::TextureFormat::R32Float, 4, &bytes);
        let params = gpu.buffer_with("contaminationScreen", &sc.params, wgpu::BufferUsages::UNIFORM);
        let discs = gpu.buffer_with("contaminationDiscs", &sc.discs, storage);
        let segs = gpu.buffer_with("contaminationSegs", &sc.segs, storage);
        let cells = gpu.buffer_with("contaminationCells", &sc.cells, storage);
        let group = Screen::group(gpu, layout, &params, &discs, &segs, &cells, &composed);
        Screen { group, params, discs, segs, cells, composed }
    }

    fn group(
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
        discs: &wgpu::Buffer,
        segs: &wgpu::Buffer,
        cells: &wgpu::Buffer,
        composed: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        gpu.bind_group(
            "contaminationScreen",
            layout,
            &[bind::buffer(0, params), bind::buffer(1, discs), bind::buffer(2, segs), bind::buffer(3, cells), bind::view(4, &view(composed))],
        )
    }

    // Uploads the tables of `changed` (changed_tables) from `sc`.
    fn update(&mut self, gpu: &Gpu, layout: &wgpu::BindGroupLayout, sc: &DustScreen, changed: &[&str]) {
        let storage = wgpu::BufferUsages::STORAGE;
        let mut rebind = false;
        if changed.contains(&"screen.params") {
            rebind |= refresh_buffer(gpu, &mut self.params, "contaminationScreen", &sc.params, wgpu::BufferUsages::UNIFORM);
        }
        if changed.contains(&"screen.discs") {
            rebind |= refresh_buffer(gpu, &mut self.discs, "contaminationDiscs", &sc.discs, storage);
        }
        if changed.contains(&"screen.segs") {
            rebind |= refresh_buffer(gpu, &mut self.segs, "contaminationSegs", &sc.segs, storage);
        }
        if changed.contains(&"screen.cells") {
            rebind |= refresh_buffer(gpu, &mut self.cells, "contaminationCells", &sc.cells, storage);
        }
        if changed.contains(&"screen.composed") {
            let (size, bytes) = composed_of(sc);
            rebind |= refresh_texture(gpu, &mut self.composed, "contaminationComposed", size, wgpu::TextureFormat::R32Float, 4, &bytes);
        }
        if rebind {
            self.group = Screen::group(gpu, layout, &self.params, &self.discs, &self.segs, &self.cells, &self.composed);
        }
    }

    fn release(self, gpu: &Gpu) {
        gpu.release(&[self.params, self.discs, self.segs, self.cells][..]);
        gpu.release(&self.composed);
    }
}

// The disk tables of a section on the GPU (lensed-pack DustDisks).
struct Disks {
    params: wgpu::Buffer,
    tables: wgpu::Buffer,
    particles: wgpu::Buffer,
    sources: wgpu::Buffer,
    cone: wgpu::Buffer,
    table: wgpu::Texture,
    source_group: wgpu::BindGroup,
    source_count: u32,
}

impl Disks {
    fn buffers(&self) -> [wgpu::Buffer; 5] {
        [self.params.clone(), self.particles.clone(), self.sources.clone(), self.cone.clone(), self.tables.clone()]
    }
}

pub struct Lens {
    disks: Option<Disks>,
    halo_group: wgpu::BindGroup,
    scatter_group: wgpu::BindGroup,
    halos: u32,
    glare_scatter: u32,
    streaks: u32,
    halo_params: wgpu::Buffer,
    halo_table: wgpu::Buffer,
    kernel: wgpu::Texture,
    scatter_params: wgpu::Buffer,
    scatter_table: wgpu::Buffer,
    waves: wgpu::Buffer,
    fractions: wgpu::Buffer,
}

impl Lens {
    // Releases the textures and buffers of the state.
    pub fn release(self, gpu: &Gpu) {
        gpu.release(&[self.halo_params, self.halo_table, self.scatter_params, self.scatter_table, self.waves, self.fractions][..]);
        gpu.release(&self.kernel);
        if let Some(d) = self.disks {
            gpu.release(&d.buffers()[..]);
            gpu.release(&d.table);
        }
    }

    // Retires the textures and buffers of the state until the next submit.
    pub fn retire(self, gpu: &Gpu) {
        gpu.retire(&[self.halo_params, self.halo_table, self.scatter_params, self.scatter_table, self.waves, self.fractions][..]);
        gpu.retire(&self.kernel);
        if let Some(d) = self.disks {
            gpu.retire(&d.buffers()[..]);
            gpu.retire(&d.table);
        }
    }
}

// The size of a section's halo kernel texture: count texels by one row per halo (lensed-pack dust_halo_rows).
fn kernel_size(l: &DustLens) -> [u32; 2] {
    [l.kernel.count, (l.kernel.data.0.len() / (l.kernel.count as usize * 16)).max(1) as u32]
}

pub struct Dust {
    screen_layout: wgpu::BindGroupLayout,
    halo_layout: wgpu::BindGroupLayout,
    // Group 1 of the halo pipeline: the target's columns and rows, from which a fragment takes its sensor point.
    target_layout: wgpu::BindGroupLayout,
    targets: Mutex<HashMap<[u32; 2], (wgpu::Buffer, wgpu::BindGroup)>>,
    scatter_layout: wgpu::BindGroupLayout,
    screen_pipeline: wgpu::RenderPipeline,
    halo_pipeline: wgpu::RenderPipeline,
    scatter_pipeline: wgpu::RenderPipeline,
    // The disk passes: the sources' drop cones into the light texture, and the disks into the target.
    source_layout: wgpu::BindGroupLayout,
    glow_layout: wgpu::BindGroupLayout,
    source_pipeline: wgpu::RenderPipeline,
    glow_pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    // The drop light texture of each target size, a layer per cone class.
    lights: Mutex<HashMap<[u32; 2], wgpu::Texture>>,
    screen: Option<Screen>,
    lens: Option<Lens>,
}

impl Dust {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Dust {
        let module = gpu.module("contamination.wgsl", k.get("contamination.wgsl"));
        let f = S::FRAGMENT;
        let vf = S::VERTEX | S::FRAGMENT;
        let screen_layout =
            gpu.layout("contaminationScreen", &[entry::uniform(0, f, false), entry::ro(1, f), entry::ro(2, f), entry::ro(3, f), entry::layer(4, f)]);
        let halo_layout = gpu.layout("contaminationHalo", &[entry::uniform(5, vf, false), entry::ro(6, vf), entry::layer(7, f)]);
        let scatter_layout = gpu.layout("contaminationScatter", &[entry::uniform(8, vf, false), entry::ro(9, vf), entry::ro(10, f), entry::ro(11, f)]);
        let target_layout = gpu.layout("contaminationTarget", &[entry::uniform(0, f, false)]);
        let source_layout = gpu.layout("contaminationDiskSources", &[entry::uniform(12, vf, false), entry::ro(14, vf), entry::ro(15, f)]);
        let glow_layout = gpu.layout(
            "contaminationDisks",
            &[
                entry::uniform(12, f, false),
                entry::ro(13, f),
                entry::ro(14, f),
                entry::texture(16, f, true, wgpu::TextureViewDimension::D2Array),
                entry::sampler(17, f),
                entry::texture(18, f, false, wgpu::TextureViewDimension::D2Array),
                entry::ro(19, f),
            ],
        );
        let dpl = gpu.pipeline_layout("diskSources", &[&source_layout, &target_layout]);
        let gpl = gpu.pipeline_layout("disks", &[&glow_layout, &target_layout]);
        let spl = gpu.pipeline_layout("screen", &[&screen_layout]);
        let hpl = gpu.pipeline_layout("halo", &[&halo_layout, &target_layout]);
        let cpl = gpu.pipeline_layout("scatter", &[&scatter_layout]);
        let fmt = gpu.layer_format;
        Dust {
            screen_pipeline: gpu.render(RenderDesc::new("screen", &spl, &module, "vsFull", "fsIrisScreen", IRIS_FORMAT).blend(multiply())),
            halo_pipeline: gpu.render(RenderDesc::new("halo", &hpl, &module, "vsHalo", "fsHalo", fmt).blend(additive())),
            scatter_pipeline: gpu.render(RenderDesc::new("scatter", &cpl, &module, "vsScatter", "fsScatter", fmt).blend(additive())),
            source_pipeline: gpu.render(RenderDesc::new("diskSources", &dpl, &module, "vsDropSource", "fsDropSource", fmt).blend(additive())),
            glow_pipeline: gpu.render(RenderDesc::new("disks", &gpl, &module, "vsFull", "fsDisks", fmt).blend(additive())),
            sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                ..Default::default()
            }),
            lights: Mutex::new(HashMap::new()),
            source_layout,
            glow_layout,
            screen_layout,
            halo_layout,
            scatter_layout,
            target_layout,
            targets: Mutex::new(HashMap::new()),
            screen: None,
            lens: None,
        }
    }

    // Sets the section of the scene; `before` is the section of the scene before, whose tables the stage holds, so only the tables that differ are uploaded.
    // Releases the drop light textures; the next frame with disks makes its size again.
    pub fn release_lights(&self, gpu: &Gpu) {
        let mut lights = self.lights.lock().expect("contamination lights");
        for (_, t) in lights.drain() {
            gpu.retire(&t);
        }
    }

    pub fn set_scene(&mut self, gpu: &Gpu, before: Option<&lensed_pack::scene::Dust>, s: &PackedScene) {
        // Without drop and dust disks the drop light textures go.
        if s.stages.dust.as_ref().and_then(|d| d.lens.as_ref()).is_none_or(|l| l.disks.is_none()) {
            self.release_lights(gpu);
        }
        let Some(d) = s.stages.dust.as_ref() else {
            if let Some(sc) = self.screen.take() {
                sc.release(gpu);
            }
            if let Some(l) = self.lens.take() {
                l.release(gpu);
            }
            return;
        };
        let changed = changed_tables(before, d);
        match (&d.screen, self.screen.as_mut()) {
            (Some(sc), Some(held)) if before.is_some_and(|b| b.screen.is_some()) => held.update(gpu, &self.screen_layout, sc, &changed),
            (next, _) => {
                if let Some(old) = self.screen.take() {
                    old.release(gpu);
                }
                self.screen = next.as_ref().map(|sc| Screen::new(gpu, &self.screen_layout, sc));
            }
        }
        let keep = self.lens.is_some() && before.is_some_and(|b| b.lens.is_some());
        match (&d.lens, keep) {
            (Some(l), true) => {
                let mut held = self.lens.take().expect("a held lens state");
                self.update_lens(gpu, &mut held, l, &changed);
                self.lens = Some(held);
            }
            (next, _) => {
                if let Some(old) = self.lens.take() {
                    old.release(gpu);
                }
                self.lens = next.as_ref().map(|l| self.lens_tables(gpu, l));
            }
        }
    }

    // The halo and scatter tables of a lens contamination section.
    pub fn lens_state(&self, gpu: &Gpu, section: Option<&lensed_pack::scene::Dust>) -> Option<Lens> {
        Some(self.lens_tables(gpu, section?.lens.as_ref()?))
    }

    fn lens_tables(&self, gpu: &Gpu, l: &DustLens) -> Lens {
        let storage = wgpu::BufferUsages::STORAGE;
        let kernel = gpu.texture_with("dustHaloKernel", kernel_size(l), wgpu::TextureFormat::Rgba32Float, 16, &l.kernel.data);
        // Halo and scatter colors carry the pre-scale of the ghost and pattern layers.
        let k = gpu.ghost_pre_scale;
        let halo_params = gpu.buffer_with("contaminationHalo", &l.halo_params, wgpu::BufferUsages::UNIFORM);
        let halo_table = gpu.buffer_with("contaminationHalos", &pack::scaled(&l.halos, 8, &[4, 5, 6, 7], k), storage);
        let scatter_params = gpu.buffer_with("contaminationScatterParams", &l.scatter_params, wgpu::BufferUsages::UNIFORM);
        let scatter_table = gpu.buffer_with("contaminationScatter", &pack::scaled(&l.scatter, 20, &[16, 17, 18, 19], k), storage);
        let waves = gpu.buffer_with("contaminationWaves", &l.waves, storage);
        let fractions = gpu.buffer_with("contaminationFractions", &l.fractions, storage);
        let halo_group = self.halo_group(gpu, &halo_params, &halo_table, &kernel);
        let scatter_group = self.scatter_group(gpu, &scatter_params, &scatter_table, &waves, &fractions);
        Lens {
            disks: l.disks.as_ref().map(|d| self.disk_tables(gpu, d)),
            halo_group,
            scatter_group,
            halos: l.halo_count,
            glare_scatter: l.glare_scatter,
            streaks: l.streaks,
            halo_params,
            halo_table,
            kernel,
            scatter_params,
            scatter_table,
            waves,
            fractions,
        }
    }

    // The disk tables of a section, with the irradiances carrying the pre-scale of the pattern layer.
    fn disk_tables(&self, gpu: &Gpu, d: &DustDisks) -> Disks {
        let storage = wgpu::BufferUsages::STORAGE;
        let k = gpu.ghost_pre_scale;
        let params = gpu.buffer_with(
            "contaminationDiskParams",
            &pack::scaled(&d.params, lensed_pack::stages::disks::DISK_PARAMS_BYTES / 4, &[16, 17, 18], k),
            wgpu::BufferUsages::UNIFORM,
        );
        let particles = gpu.buffer_with("contaminationDiskParticles", &d.particles, storage);
        let sources = gpu.buffer_with("contaminationDiskSources", &pack::scaled(&d.sources, 8, &[4, 5, 6], k), storage);
        let cone = gpu.buffer_with("contaminationDiskCone", &d.cone, storage);
        let tables = gpu.buffer_with("contaminationDiskTables", &d.tables, storage);
        let n = d.table_nodes.max(1);
        let layers = d.table_layers.max(1);
        let table = gpu.create_texture(&wgpu::TextureDescriptor {
            label: Some("contaminationDiskTable"),
            size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: layers },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            table.as_image_copy(),
            &d.table,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(n * 8), rows_per_image: Some(n) },
            wgpu::Extent3d { width: n, height: n, depth_or_array_layers: layers },
        );
        let source_group =
            gpu.bind_group("contaminationDiskSources", &self.source_layout, &[bind::buffer(12, &params), bind::buffer(14, &sources), bind::buffer(15, &cone)]);
        Disks { params, tables, particles, sources, cone, table, source_group, source_count: d.source_count }
    }

    fn halo_group(&self, gpu: &Gpu, params: &wgpu::Buffer, halos: &wgpu::Buffer, kernel: &wgpu::Texture) -> wgpu::BindGroup {
        gpu.bind_group("contaminationHalo", &self.halo_layout, &[bind::buffer(5, params), bind::buffer(6, halos), bind::view(7, &view(kernel))])
    }

    fn scatter_group(&self, gpu: &Gpu, params: &wgpu::Buffer, scatter: &wgpu::Buffer, waves: &wgpu::Buffer, fractions: &wgpu::Buffer) -> wgpu::BindGroup {
        gpu.bind_group(
            "contaminationScatter",
            &self.scatter_layout,
            &[bind::buffer(8, params), bind::buffer(9, scatter), bind::buffer(10, waves), bind::buffer(11, fractions)],
        )
    }

    // Uploads the lens tables of `changed` (changed_tables) from `l` into `held`.
    fn update_lens(&self, gpu: &Gpu, held: &mut Lens, l: &DustLens, changed: &[&str]) {
        let storage = wgpu::BufferUsages::STORAGE;
        let k = gpu.ghost_pre_scale;
        let (mut halo, mut scatter) = (false, false);
        if changed.contains(&"lens.haloParams") {
            halo |= refresh_buffer(gpu, &mut held.halo_params, "contaminationHalo", &l.halo_params, wgpu::BufferUsages::UNIFORM);
        }
        if changed.contains(&"lens.halos") {
            halo |= refresh_buffer(gpu, &mut held.halo_table, "contaminationHalos", &pack::scaled(&l.halos, 8, &[4, 5, 6, 7], k), storage);
        }
        if changed.contains(&"lens.kernel") {
            halo |= refresh_texture(gpu, &mut held.kernel, "dustHaloKernel", kernel_size(l), wgpu::TextureFormat::Rgba32Float, 16, &l.kernel.data);
        }
        if changed.contains(&"lens.scatterParams") {
            scatter |= refresh_buffer(gpu, &mut held.scatter_params, "contaminationScatterParams", &l.scatter_params, wgpu::BufferUsages::UNIFORM);
        }
        if changed.contains(&"lens.scatter") {
            scatter |= refresh_buffer(gpu, &mut held.scatter_table, "contaminationScatter", &pack::scaled(&l.scatter, 20, &[16, 17, 18, 19], k), storage);
        }
        if changed.contains(&"lens.waves") {
            scatter |= refresh_buffer(gpu, &mut held.waves, "contaminationWaves", &l.waves, storage);
        }
        if changed.contains(&"lens.fractions") {
            scatter |= refresh_buffer(gpu, &mut held.fractions, "contaminationFractions", &l.fractions, storage);
        }
        if changed.contains(&"lens.disks") {
            if let Some(old) = held.disks.take() {
                gpu.release(&old.buffers()[..]);
                gpu.release(&old.table);
            }
            held.disks = l.disks.as_ref().map(|d| self.disk_tables(gpu, d));
        }
        if halo {
            held.halo_group = self.halo_group(gpu, &held.halo_params, &held.halo_table, &held.kernel);
        }
        if scatter {
            held.scatter_group = self.scatter_group(gpu, &held.scatter_params, &held.scatter_table, &held.waves, &held.fractions);
        }
        held.halos = l.halo_count;
        held.glare_scatter = l.glare_scatter;
        held.streaks = l.streaks;
    }

    // Multiplies the iris mask, already drawn in this encoder, by the screen transmission.
    pub fn encode_iris(&self, encoder: &mut wgpu::CommandEncoder, iris: &wgpu::Texture) {
        let Some(sc) = self.screen.as_ref() else { return };
        // The mask's first level; the engine rebuilds the mip levels after this.
        let v = crate::trace::iris_level(iris, 0);
        let mut rp = pass(encoder, &v, None);
        rp.set_pipeline(&self.screen_pipeline);
        rp.set_bind_group(0, &sc.group, &[]);
        rp.draw(0..3, 0..1);
    }

    pub fn encode(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) {
        if (ctx.mode != Mode::Frame && ctx.mode != Mode::Export) || !ctx.post_frame() {
            return;
        }
        let targets = [Some(&ctx.layers.patterns), ctx.exports.and_then(|x| x.contamination.as_ref())];
        self.draw_lens(gpu, encoder, &targets, None);
    }

    // The bind group holding a target's columns and rows, made once per size.
    fn target_group(&self, gpu: &Gpu, size: [u32; 2]) -> wgpu::BindGroup {
        let mut targets = self.targets.lock().expect("contamination targets");
        let (_, group) = targets.entry(size).or_insert_with(|| {
            let buffer = gpu.uniform("contaminationTarget", 16);
            gpu.write(&buffer, 0, bytemuck::cast_slice(&[size[0] as f32, size[1] as f32, 0.0, 0.0]));
            let group = gpu.bind_group("contaminationTarget", &self.target_layout, &[bind::buffer(0, &buffer)]);
            (buffer, group)
        });
        group.clone()
    }

    // Draws the patterns of `state`, or of the scene's own section when it is None, into every target given.
    pub fn draw_lens(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, targets: &[Option<&wgpu::Texture>], state: Option<&Lens>) {
        let Some(l) = state.or(self.lens.as_ref()) else { return };
        let scatter = l.glare_scatter + l.streaks;
        if l.halos == 0 && scatter == 0 && l.disks.is_none() {
            return;
        }
        for t in targets.iter().copied().flatten() {
            let target = self.target_group(gpu, [t.width(), t.height()]);
            let v = view(t);
            // The halos and the scatter entries draw in parts of INSTANCES_PER_PART instances, each submitted on its own (Gpu::part), adding to the target in the same order.
            let draws = [(l.halos, &self.halo_pipeline, &l.halo_group), (scatter, &self.scatter_pipeline, &l.scatter_group)];
            for (count, pipeline, group) in draws {
                if count == 0 {
                    continue;
                }
                for range in crate::gpu::instance_parts(0..count) {
                    {
                        let mut rp = pass(encoder, &v, None);
                        rp.set_bind_group(1, &target, &[]);
                        rp.set_pipeline(pipeline);
                        rp.set_bind_group(0, group, &[]);
                        rp.draw(0..6, range);
                    }
                    let _ = gpu.part(encoder);
                }
            }
            if let Some(d) = &l.disks {
                self.draw_disks(gpu, encoder, t, &target, d);
            }
        }
    }

    // Draws the sources' drop cones into the light texture of the target's size, a layer per cone class (instances class * sources to (class + 1) * sources), then the disks into the target.
    fn draw_disks(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, t: &wgpu::Texture, target: &wgpu::BindGroup, d: &Disks) {
        let size = [t.width(), t.height()];
        let classes = lensed_pack::stages::disks::DISK_CONE_CLASSES as u32;
        let light = {
            let mut lights = self.lights.lock().expect("contamination lights");
            // A light texture of another size (an earlier draft or output size) is released before one of this size is made.
            let other: Vec<[u32; 2]> = lights.keys().filter(|k| **k != size).copied().collect();
            for k in other {
                if let Some(t) = lights.remove(&k) {
                    gpu.retire(&t);
                }
            }
            lights
                .entry(size)
                .or_insert_with(|| {
                    gpu.create_texture(&wgpu::TextureDescriptor {
                        label: Some("contaminationDropLight"),
                        size: wgpu::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: classes },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: gpu.layer_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                })
                .clone()
        };
        for class in 0..classes {
            let layer = light.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: class,
                array_layer_count: Some(1),
                ..Default::default()
            });
            let mut rp = pass(encoder, &layer, Some([0.0, 0.0, 0.0, 0.0]));
            if d.source_count > 0 {
                rp.set_pipeline(&self.source_pipeline);
                rp.set_bind_group(0, &d.source_group, &[]);
                rp.set_bind_group(1, target, &[]);
                rp.draw(0..6, class * d.source_count..(class + 1) * d.source_count);
            }
        }
        let lv = light.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let tv = d.table.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        let group = gpu.bind_group(
            "contaminationDisks",
            &self.glow_layout,
            &[
                bind::buffer(12, &d.params),
                bind::buffer(13, &d.particles),
                bind::buffer(14, &d.sources),
                bind::view(16, &tv),
                bind::sampler(17, &self.sampler),
                bind::view(18, &lv),
                bind::buffer(19, &d.tables),
            ],
        );
        let v = view(t);
        let mut rp = pass(encoder, &v, None);
        rp.set_pipeline(&self.glow_pipeline);
        rp.set_bind_group(0, &group, &[]);
        rp.set_bind_group(1, target, &[]);
        rp.draw(0..3, 0..1);
    }
}
