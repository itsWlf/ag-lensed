// The artifact stages, one module each, mirroring host/web/gpu/artifacts/ and the GPU modules they drive.
// The engine encodes them in registry::STAGE_ORDER with a FrameCtx, the ctx of docs/ENGINE.md.

pub mod depth_of_field;
pub mod dust;
pub mod edge_scatter;
pub mod glare;
pub mod lens_blur;
pub mod plate;
pub mod resample;
pub mod response;
pub mod sensor_dust;
pub mod sensor_stage;
pub mod starburst;
pub mod wave;

use crate::gpu::{additive, bind, entry, full, subtractive, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::scene::PackedScene;
use wgpu::ShaderStages as S;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    // A drawn frame (render, readback).
    Frame,
    // An export (read_layers).
    Export,
    // The traced stages of a playback cache capture (Engine::capture): the plate, lens blur, primary, and ghost stages alone.
    Capture,
    // A playback cache entry composited from its layers (Engine::present): the sensor stage, the sensor dust, and the sensor response alone.
    Present,
}

// The layers a capture draws.
#[derive(Clone, Copy, Debug)]
pub struct Capture {
    pub primary: bool,
    pub ghost: bool,
    pub plate: bool,
}

// The export textures of read_layers: one per ghost asked for on its own, and the snapshots of the primary, ghost, barrel, plate, starburst, glare, contamination, and edge scatter layers.
// The ghost and pattern textures are at the sizes the flare layers are drawn at; at render.flareOutput below 1 each is upsampled into the output size texture `upsample` pairs it with, which is read back.
#[derive(Default)]
pub struct Exports {
    // (drawn, output) pairs of export textures drawn at a reduced size: the engine upsamples each after the flare stages.
    pub upsample: Vec<(wgpu::Texture, wgpu::Texture)>,
    pub per_ghost: Vec<(String, wgpu::Texture)>,
    // Only the per ghost textures are drawn (a further export pass).
    pub only: bool,
    pub primary: Option<wgpu::Texture>,
    pub ghosts: Option<wgpu::Texture>,
    // The wall paths draw here instead of into the ghost layer, which then takes them after its snapshot, so the ghosts export holds the reflection ghosts alone.
    pub barrel: Option<wgpu::Texture>,
    pub plate: Option<wgpu::Texture>,
    pub starburst: Option<wgpu::Texture>,
    pub glare: Option<wgpu::Texture>,
    pub contamination: Option<wgpu::Texture>,
    pub edge_scatter: Option<wgpu::Texture>,
}

impl Exports {
    // The snapshot textures the export draws, one bit each in the order of the fields, which key the layer cache of an export.
    pub fn snapshots(&self) -> u16 {
        let held = [&self.primary, &self.ghosts, &self.barrel, &self.plate, &self.starburst, &self.glare, &self.contamination, &self.edge_scatter];
        held.iter().enumerate().fold(0, |k, (i, t)| k | ((t.is_some() as u16) << i))
    }
}

// The engine's own layers: primary and plate at the sensor size, ghosts (the reflection ghosts and the wall paths) at the ghost layer size, and patterns (the starburst, glare, lens contamination, and edge scatter patterns) at the pattern layer size.
// The stages that draw at a reduced size (render.flareOutput, render.plateEffectsOutput) see a Layers whose textures for those layers are the reduced ones (FrameCtx::layers).
#[derive(Clone)]
pub struct Layers {
    pub primary: wgpu::Texture,
    pub ghosts: wgpu::Texture,
    pub plate: wgpu::Texture,
    pub patterns: wgpu::Texture,
}

// Layer gains of the sensor response sum.
#[derive(Clone, Copy, Debug)]
pub struct Gains {
    pub plate: f32,
    pub primary: f32,
    pub ghost: f32,
}

impl Gains {
    pub const UNIT: Gains = Gains { plate: 1.0, primary: 1.0, ghost: 1.0 };
}

// Where the relensed plate is drawn: the plate layer for a drawn frame, so the exposure never scales the picture, and the primary layer for an export, whose plate layer stays the unlensed reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relensed {
    Plate,
    Primary,
}

// Where the plate stage drew the plate this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlateDrawn {
    pub plate: bool,
    pub primary: bool,
}

// The context every stage's encode reads.
pub struct FrameCtx<'a> {
    pub mode: Mode,
    pub scene: &'a PackedScene,
    pub exports: Option<&'a Exports>,
    pub capture: Option<Capture>,
    pub isolate: Option<&'a str>,
    // The stages after the trace run (a drawn frame and a full export).
    pub post: bool,
    pub plate_loaded: bool,
    pub plate_drawn: PlateDrawn,
    pub relensed: Option<Relensed>,
    pub draws_primary: bool,
    pub frame: u32,
    pub gains: Gains,
    // The layers the stage draws into: the plate and lens blur stages see the plate effects at their drawn size, the trace and the flare stages the ghost and pattern layers at theirs, and the sensor stages every layer at its output size.
    pub layers: &'a Layers,
    pub layer_size: [u32; 2],
    pub ghost_layer_size: [u32; 2],
    // The factor values in the ghost and pattern layers carry.
    pub ghost_pre_scale: f32,
}

impl FrameCtx<'_> {
    // A full frame or export with the post stages, not isolated.
    pub fn post_frame(&self) -> bool {
        self.post && self.isolate.is_none()
    }
}

// Texture helpers the stages share: add one texture into another (kernels/export.wgsl fsAccumulate), and add or remove the plate layer from the primary layer (kernels/composite.wgsl fsMerge).
pub struct Helpers {
    accumulate_layout: wgpu::BindGroupLayout,
    accumulate: wgpu::RenderPipeline,
    merge_layout: wgpu::BindGroupLayout,
    merge_add: wgpu::RenderPipeline,
    merge_subtract: wgpu::RenderPipeline,
}

impl Helpers {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Helpers {
        let export = gpu.module("export.wgsl", k.get("export.wgsl"));
        let composite = gpu.module("composite.wgsl", k.get("composite.wgsl"));
        let accumulate_layout = gpu.layout("exportAccumulate", &[entry::layer(0, S::FRAGMENT)]);
        let merge_layout = gpu.layout("plateMerge", &[entry::layer(0, S::FRAGMENT)]);
        let apl = gpu.pipeline_layout("exportAccumulate", &[&accumulate_layout]);
        let mpl = gpu.pipeline_layout("plateMerge", &[&merge_layout]);
        let fmt = gpu.layer_format;
        Helpers {
            accumulate: gpu.render(RenderDesc::new("exportAccumulate", &apl, &export, "vsFull", "fsAccumulate", fmt).blend(additive())),
            merge_add: gpu.render(RenderDesc::new("plateMergeAdd", &mpl, &composite, "vsMerge", "fsMerge", fmt).blend(additive())),
            merge_subtract: gpu.render(RenderDesc::new("plateMergeSubtract", &mpl, &composite, "vsMerge", "fsMerge", fmt).blend(subtractive())),
            accumulate_layout,
            merge_layout,
        }
    }

    // Adds texture `src` to `dst`, a texture of the same size and format.
    pub fn accumulate(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, src: &wgpu::Texture, dst: &wgpu::Texture) {
        let group = gpu.bind_group("exportAccumulate", &self.accumulate_layout, &[bind::view(0, &view(src))]);
        full(encoder, dst, &self.accumulate, &group);
    }

    // Adds (add true) or removes the plate layer from the primary layer.
    pub fn merge_plate(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, layers: &Layers, add: bool) {
        let group = gpu.bind_group("plateMerge", &self.merge_layout, &[bind::view(0, &view(&layers.plate))]);
        full(encoder, &layers.primary, if add { &self.merge_add } else { &self.merge_subtract }, &group);
    }
}
