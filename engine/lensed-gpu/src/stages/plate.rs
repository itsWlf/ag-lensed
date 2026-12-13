// Plate stage: draws the plate into the plate layer, stretched over the sensor, with kernels/plate.wgsl.
// In relensed mode it also draws the plate warped through the chromatic distort maps: into the plate layer for a drawn frame, into the primary layer for an export.
// The maps are computed with kernels/stmap.wgsl (host/web/gpu/stmap.js) when a scene is set whose map inputs differ from those of the maps held, read back, and uploaded as the rg and b map textures, as the JavaScript stage does.

use super::{FrameCtx, Mode, Relensed};
use crate::export::map_read_async;
use crate::gpu::{additive, bind, entry, full, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::scene::{PackedScene, PlateMaps};
use crate::Error;
use std::collections::HashMap;
use std::sync::Arc;
use wgpu::ShaderStages as S;

// The stmap pipeline of kernels/stmap.wgsl with the trace kernel's source, and its two bind group layouts.
fn stmap_pipeline(gpu: &Gpu, code: &str) -> Box<(wgpu::ComputePipeline, wgpu::BindGroupLayout, wgpu::BindGroupLayout)> {
    let module = gpu.module("trace.wgsl + stmap.wgsl", code);
    let c = S::COMPUTE;
    let g0 = gpu.layout("stmap trace", &[entry::ro(0, c), entry::ro(1, c), entry::ro(2, c), entry::ro(3, c), entry::uniform(4, c, false)]);
    let g1 = gpu.layout("stmap io", &[entry::uniform(0, c, false), entry::storage(1, c, false, false)]);
    let pipeline = gpu.compute("stmap", Some(&gpu.pipeline_layout("stmap", &[&g0, &g1])), &module, "stmapMain");
    Box::new((pipeline, g0, g1))
}

// Largest number of footprint samples per axis of a sensor pixel (PLATE_MAX_TAPS).
const MAX_TAPS: u32 = 4;

const PARAMS_BYTES: u64 = 48;

// Workgroup size of stmapMain per axis (STMAP_WORKGROUP).
const STMAP_WORKGROUP: u32 = 8;

struct Maps {
    rg: wgpu::Texture,
    b: wgpu::Texture,
    cols: u32,
    rows: u32,
}

pub struct PlateStage {
    module: wgpu::ShaderModule,
    stmap_code: String,
    // The stmap pipeline and its two bind group layouts, made when the maps are first computed.
    stmap: Option<Box<(wgpu::ComputePipeline, wgpu::BindGroupLayout, wgpu::BindGroupLayout)>>,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    // One parameter buffer per mode, so a plate pass and a relensed pass encoded for the same submit keep their own parameters.
    params: [wgpu::Buffer; 2],
    blank_map: wgpu::Texture,
    maps: Option<Maps>,
    // The inputs the maps held were computed from.
    maps_for: Option<PlateMaps>,
    // The number of times the maps were computed, for the checks.
    pub maps_computed: u64,
    // The plate texture and its size, or the 1 by 1 blank the footprint kernels bind when no plate is set.
    pub texture: wgpu::Texture,
    pub size: Option<[u32; 2]>,
    invalid_below: f32,
    // The bytes the plate texture holds, kept so a scene sharing them is not uploaded again.
    uploaded: Option<Arc<Vec<u8>>>,
    // Plate textures replaced by set_scene, which the trace's bind groups may still read until the engine sets the scene on the trace (release_replaced).
    replaced: Vec<wgpu::Texture>,
}

impl PlateStage {
    pub fn new(gpu: &Gpu, k: &Kernels) -> PlateStage {
        let module = gpu.module("plate.wgsl", k.get("plate.wgsl"));
        let f = S::FRAGMENT;
        let layout = gpu.layout("plate", &[entry::uniform(0, f, false), entry::layer(1, f), entry::layer(2, f), entry::layer(3, f)]);
        let pipeline_layout = gpu.pipeline_layout("plate", &[&layout]);
        let blank = |label| gpu.texture(label, [1, 1], wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let stmap_code = format!("{}\n{}", k.get("trace.wgsl"), k.get("stmap.wgsl"));
        PlateStage {
            module,
            stmap_code,
            stmap: None,
            layout,
            pipeline_layout,
            pipelines: HashMap::new(),
            params: [gpu.uniform("plateParams", PARAMS_BYTES), gpu.uniform("plateParamsRelensed", PARAMS_BYTES)],
            blank_map: blank("plateBlankMap"),
            maps: None,
            maps_for: None,
            maps_computed: 0,
            texture: blank("plateBlank"),
            size: None,
            invalid_below: 0.0,
            uploaded: None,
            replaced: Vec::new(),
        }
    }

    // Releases the plate textures set_scene replaced, once nothing binds them.
    pub fn release_replaced(&mut self, gpu: &Gpu) {
        gpu.release(&std::mem::take(&mut self.replaced));
    }

    // Uploads the scene's plate unless the texture holds its bytes already, or clears it, and in relensed mode computes the distort maps, awaiting their read back.
    // Maps whose inputs are those of the scene's are kept.
    pub async fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) -> Result<(), Error> {
        let wanted = s.plate.as_ref().filter(|_| s.relensed()).and_then(|p| p.maps.as_ref());
        let keep = self.maps.is_some() && wanted.is_some() && self.maps_for.as_ref() == wanted;
        if !keep {
            if let Some(old) = self.maps.take() {
                gpu.release(&[old.rg, old.b][..]);
            }
            self.maps_for = None;
        }
        match &s.plate {
            Some(p) => {
                // A plate whose bytes are the ones the texture holds keeps the texture; the kept Arc keeps those bytes alive and unchanged.
                let same = self.size == Some([p.width, p.height]) && self.uploaded.as_ref().is_some_and(|u| Arc::ptr_eq(u, &p.rgba.0));
                if !same {
                    // The plate held is released before the new one is uploaded, so the two are never held together; Engine::set_scene_async binds the new one to the trace next.
                    gpu.release(&self.texture);
                    self.texture = gpu.texture_with("plate", [p.width, p.height], wgpu::TextureFormat::Rgba32Float, 16, &p.rgba);
                    self.uploaded = Some(p.rgba.0.clone());
                    // The plate copy is submitted on its own and waited for, so wgpu frees its staging memory before any later submission is made.
                    let copy = gpu.submit([]);
                    gpu.device
                        .poll(wgpu::PollType::Wait { submission_index: Some(copy), timeout: None })
                        .map_err(|e| Error::new(format!("GPU wait failed: {e}")))?;
                }
                self.size = Some([p.width, p.height]);
                self.invalid_below = p.invalid_uv + 0.5;
                if s.relensed() && !keep {
                    let maps = p.maps.as_ref().ok_or_else(|| Error::new("packed scene: relensed mode without its distort maps"))?;
                    self.maps = Some(self.compute_maps(gpu, maps).await?);
                    self.maps_for = Some(maps.clone());
                    self.maps_computed += 1;
                }
            }
            None => {
                let old = std::mem::replace(
                    &mut self.texture,
                    gpu.texture("plateBlank", [1, 1], wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST),
                );
                self.replaced.push(old);
                self.size = None;
                self.uploaded = None;
            }
        }
        Ok(())
    }

    // Runs kernels/stmap.wgsl once per channel and packs the red and green maps into rg (u red, v red, u green, v green) and the blue map into b (u blue, v blue, 0, 0).
    // The pipeline is made at the first call and kept.
    async fn compute_maps(&mut self, gpu: &Gpu, m: &PlateMaps) -> Result<Maps, Error> {
        let code = &self.stmap_code;
        let (pipeline, g0, g1) = &**self.stmap.get_or_insert_with(|| stmap_pipeline(gpu, code));
        let (cols, rows) = (m.cols, m.rows);
        let n = (cols * rows) as usize;
        let mut rg = vec![0f32; n * 4];
        let mut b = vec![0f32; n * 4];
        let storage = wgpu::BufferUsages::STORAGE;
        for (k, run) in m.runs.iter().enumerate().take(3) {
            let lens = [
                gpu.buffer_with("stmap surfaces", &run.surfaces, storage),
                gpu.buffer_with("stmap media", &run.media, storage),
                gpu.buffer_with("stmap encounters", &run.encounters, storage),
                gpu.buffer_with("stmap waves", &run.waves, storage),
                gpu.buffer_with("stmap lensInfo", &run.lens_info, wgpu::BufferUsages::UNIFORM),
            ];
            let trace = gpu.bind_group(
                "stmap trace",
                g0,
                &[bind::buffer(0, &lens[0]), bind::buffer(1, &lens[1]), bind::buffer(2, &lens[2]), bind::buffer(3, &lens[3]), bind::buffer(4, &lens[4])],
            );
            // The JavaScript run dispatches every row at once when the storage limit allows, which the packed parameters record.
            let params = gpu.buffer_with("stmap params", &run.params, wgpu::BufferUsages::UNIFORM);
            let bytes = (n * 16) as u64;
            let out = gpu.buffer("stmap out", bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
            let staging = gpu.buffer("stmap staging", bytes, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
            let io = gpu.bind_group("stmap io", g1, &[bind::buffer(0, &params), bind::buffer(1, &out)]);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            {
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("stmap"), timestamp_writes: None });
                cp.set_pipeline(pipeline);
                cp.set_bind_group(0, &trace, &[]);
                cp.set_bind_group(1, &io, &[]);
                cp.dispatch_workgroups(cols.div_ceil(STMAP_WORKGROUP), rows.div_ceil(STMAP_WORKGROUP), 1);
            }
            encoder.copy_buffer_to_buffer(&out, 0, &staging, 0, bytes);
            gpu.submit([encoder.finish()]);
            let read = map_read_async(gpu, &staging, bytes).await;
            gpu.release(&[lens.to_vec(), vec![params, out, staging]].concat());
            let raw = read?;
            let src: &[f32] = bytemuck::cast_slice(&raw);
            for i in 0..n {
                let (u, v) = (src[i * 4], src[i * 4 + 1]);
                match k {
                    0 => {
                        rg[i * 4] = u;
                        rg[i * 4 + 1] = v;
                    }
                    1 => {
                        rg[i * 4 + 2] = u;
                        rg[i * 4 + 3] = v;
                    }
                    _ => {
                        b[i * 4] = u;
                        b[i * 4 + 1] = v;
                    }
                }
            }
        }
        let fmt = wgpu::TextureFormat::Rgba32Float;
        Ok(Maps {
            rg: gpu.texture_with("plateMapRG", [cols, rows], fmt, 16, bytemuck::cast_slice(&rg)),
            b: gpu.texture_with("plateMapB", [cols, rows], fmt, 16, bytemuck::cast_slice(&b)),
            cols,
            rows,
        })
    }

    pub fn loaded(&self) -> bool {
        self.size.is_some()
    }

    // Draws the plate into `target` additively, scaled to the sensor or relensed; returns whether it drew.
    pub fn draw(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture, relensed: bool) -> bool {
        let Some([pw, ph]) = self.size else { return false };
        if relensed && self.maps.is_none() {
            return false;
        }
        let format = target.format();
        let pipeline = self
            .pipelines
            .entry(format)
            .or_insert_with(|| gpu.render(RenderDesc::new("plate", &self.pipeline_layout, &self.module, "vsPlate", "fsPlate", format).blend(additive())));
        let (tw, th) = (target.width(), target.height());
        let footprint = (pw as f64 / tw as f64).max(ph as f64 / th as f64);
        let (map_rg, map_b, mc, mr) = match &self.maps {
            Some(m) => (view(&m.rg), view(&m.b), m.cols, m.rows),
            None => (view(&self.blank_map), view(&self.blank_map), 1, 1),
        };
        let mut w = [0u32; 12];
        for (i, v) in [tw as f32, th as f32, pw as f32, ph as f32, mc as f32, mr as f32].iter().enumerate() {
            w[i] = v.to_bits();
        }
        w[6] = relensed as u32;
        w[7] = MAX_TAPS.min((footprint.ceil() as u32).max(1));
        w[8] = self.invalid_below.to_bits();
        // Plate texels per sensor pixel on each axis (PlateParams.footprint), exactly 1 for a plate of the target's size.
        w[10] = ((pw as f64 / tw as f64) as f32).to_bits();
        w[11] = ((ph as f64 / th as f64) as f32).to_bits();
        let params = &self.params[relensed as usize];
        gpu.write(params, 0, bytemuck::cast_slice(&w));
        let group = gpu.bind_group(
            "plate",
            &self.layout,
            &[bind::buffer(0, params), bind::view(1, &view(&self.texture)), bind::view(2, &map_rg), bind::view(3, &map_b)],
        );
        full(encoder, target, pipeline, &group);
        true
    }

    // The plate stage of one frame: the plate layer (relensed for a drawn frame in relensed mode), and for an export in relensed mode the relensed plate in the primary layer; nothing when the frame is isolated or a per ghost export pass.
    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &mut FrameCtx) {
        if ctx.mode != Mode::Frame && ctx.mode != Mode::Export && ctx.mode != Mode::Capture {
            return;
        }
        if ctx.isolate.is_some() || ctx.exports.is_some_and(|e| e.only) || !ctx.plate_loaded {
            return;
        }
        // The depth of field stage draws the plate through the lens in its place.
        if super::depth_of_field::active(ctx.scene) {
            return;
        }
        // A capture draws the layers it was asked for.
        let cap = ctx.capture;
        if cap.is_none_or(|c| c.plate) {
            ctx.plate_drawn.plate = self.draw(gpu, encoder, &ctx.layers.plate, ctx.relensed == Some(Relensed::Plate));
        }
        if ctx.relensed == Some(Relensed::Primary) && ctx.draws_primary && cap.is_none_or(|c| c.primary) {
            ctx.plate_drawn.primary = self.draw(gpu, encoder, &ctx.layers.primary, true);
        }
    }
}
