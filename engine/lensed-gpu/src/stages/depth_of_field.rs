// Depth of field stage: renders the scene's layered plate through the lens (crate::dof) when the scene is set, and adds the frame into the layer the plate stage would draw the plate into.
// While the scene carries a layered plate with depthOfField on, the plate stage does not draw the plate and the lens blur does not run, since the frame already holds the lens's blur, distortion, and lateral color.
// The renderer waits on the GPU between its passes, so the browser build refuses such a scene.

#[cfg(not(target_family = "wasm"))]
use std::sync::Arc;

use super::{FrameCtx, Helpers, Mode, Relensed};
#[cfg(not(target_family = "wasm"))]
use crate::dof::{DofPlate, DofRenderer};
use crate::gpu::Gpu;
use crate::kernels::Kernels;
use crate::scene::PackedScene;
use crate::Error;
use lensed_core::progress::Progress;

// A plate converted for the renderer, with the RGBA and inverse depth bytes it was converted from.
#[cfg(not(target_family = "wasm"))]
type HeldPlate = (DofPlate, Arc<Vec<u8>>, Arc<Vec<u8>>);

pub struct DepthOfField {
    // The kernel sources, kept until the first scene that needs the renderer compiles them.
    #[cfg(not(target_family = "wasm"))]
    sources: Option<Kernels>,
    #[cfg(not(target_family = "wasm"))]
    renderer: Option<DofRenderer>,
    // The plate converted for the renderer, and the bytes it was converted from.
    #[cfg(not(target_family = "wasm"))]
    plate: Option<HeldPlate>,
    #[cfg(not(target_family = "wasm"))]
    next_id: u64,
    // The frame of the scene, rgba32float at the size the plate effects are drawn at, and the section and output size it was rendered for.
    // The texture is made from `rgba`, the frame's values in system memory, when a frame draws it, and an idle trim releases it (trim).
    frame: Option<wgpu::Texture>,
    #[cfg(not(target_family = "wasm"))]
    rgba: Option<(std::sync::Arc<Vec<f32>>, [u32; 2])>,
    // Whether the renderer keeps its buffers between renders (budget::Cuts::cache).
    #[cfg(not(target_family = "wasm"))]
    keep_buffers: bool,
    // Kernels per batch of the band passes (budget::Cuts::kernel_batch).
    #[cfg(not(target_family = "wasm"))]
    kernel_batch: u32,
    #[cfg(not(target_family = "wasm"))]
    rendered: Option<(lensed_pack::scene::DepthOfField, [u32; 2])>,
    // True when the last frame drew it.
    pub drawn: bool,
}

// Whether a scene's frame comes from this stage.
pub fn active(s: &PackedScene) -> bool {
    s.enabled.depth_of_field && s.depth_plate.is_some() && s.stages.depth_of_field.is_some()
}

#[cfg(not(target_family = "wasm"))]
fn f32s(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
}

impl DepthOfField {
    #[cfg(not(target_family = "wasm"))]
    pub fn new(k: &Kernels) -> DepthOfField {
        let sources = k.find("dof.wgsl").map(|_| k.clone());
        DepthOfField { sources, renderer: None, plate: None, next_id: 1, frame: None, rgba: None, keep_buffers: true, kernel_batch: crate::budget::DOF_KERNEL_BATCH, rendered: None, drawn: false }
    }

    #[cfg(target_family = "wasm")]
    pub fn new(_k: &Kernels) -> DepthOfField {
        DepthOfField { frame: None, drawn: false }
    }

    // The browser build renders no depth of field.
    #[cfg(target_family = "wasm")]
    pub fn set_scene(&mut self, _gpu: &Gpu, s: &PackedScene, _progress: &Progress) -> Result<(), Error> {
        if active(s) {
            return Err(Error::new("depthOfField: the browser engine does not render the depth of field stage; render it with the native engine"));
        }
        Ok(())
    }

    // Renders the scene's frame, or drops the frame held when the stage is off for it.
    // While it renders, `progress` reports the stage and its steps (DofRenderer::progress), then goes back to the phase it was in.
    #[cfg(not(target_family = "wasm"))]
    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene, progress: &Progress) -> Result<(), Error> {
        if !active(s) {
            // The stage is off: its frame, the renderer's buffers, and the converted plate go.
            gpu.retire(&self.frame.take());
            self.rgba = None;
            self.rendered = None;
            self.plate = None;
            if let Some(r) = self.renderer.as_mut() {
                r.release(gpu);
            }
            return Ok(());
        }
        let p = s.depth_plate.as_ref().unwrap();
        let section = s.stages.depth_of_field.as_ref().unwrap();
        if self.renderer.is_none() {
            // The renderer compiles its pipelines, reported as the stage's step "compile".
            let k = self.sources.as_ref().ok_or_else(|| Error::new("depthOfField: kernels/dof.wgsl is missing"))?;
            let phase = progress.report().phase;
            progress.stage("depthOfField", 0);
            let made = DofRenderer::with_progress(gpu, k, progress.clone());
            progress.phase(phase, "");
            self.renderer = Some(made?);
        }
        self.renderer.as_mut().unwrap().kernel_batch = self.kernel_batch as usize;
        let same = self.plate.as_ref().is_some_and(|(_, a, b)| Arc::ptr_eq(a, &p.rgba.0) && Arc::ptr_eq(b, &p.inv_z.0));
        if !same {
            let plate = DofPlate { id: self.next_id, width: p.width, height: p.height, layers: p.layers, rgba: f32s(&p.rgba.0), inv_z: f32s(&p.inv_z.0) };
            self.next_id += 1;
            self.plate = Some((plate, p.rgba.0.clone(), p.inv_z.0.clone()));
        }
        // The frame is rendered at the size the plate effects are drawn at (render.plateEffectsOutput), which the engine upsamples to the sensor size.
        let out = s.plate_effects_size();
        if same && self.rgba.is_some() && self.rendered.as_ref().is_some_and(|(r, o)| r == section && *o == out) {
            return Ok(());
        }
        let phase = progress.report().phase;
        progress.stage("depthOfField", 0);
        let renderer = self.renderer.as_mut().unwrap();
        renderer.progress = progress.clone();
        // The old frame is released before the render takes its working set.
        gpu.retire(&self.frame.take());
        self.rgba = None;
        let rendered = renderer.render(gpu, section, &self.plate.as_ref().unwrap().0, out);
        if !self.keep_buffers {
            renderer.release(gpu);
        }
        progress.phase(phase, "");
        let rgb = rendered?;
        let mut rgba = vec![0.0f32; rgb.len() / 3 * 4];
        for (i, c) in rgb.as_chunks::<3>().0.iter().enumerate() {
            rgba[4 * i..4 * i + 3].copy_from_slice(c);
            rgba[4 * i + 3] = 1.0;
        }
        self.rgba = Some((std::sync::Arc::new(rgba), out));
        self.rendered = Some((section.clone(), out));
        Ok(())
    }

    // Sets the kernels per batch of the band passes and whether the renderer keeps its buffers between renders (budget::Cuts).
    #[cfg(not(target_family = "wasm"))]
    pub fn set_cuts(&mut self, gpu: &Gpu, kernel_batch: u32, keep_buffers: bool) {
        self.keep_buffers = keep_buffers;
        if let Some(r) = self.renderer.as_mut() {
            r.kernel_batch = kernel_batch as usize;
            if !keep_buffers {
                r.release(gpu);
            }
        }
        self.kernel_batch = kernel_batch;
    }

    #[cfg(target_family = "wasm")]
    pub fn set_cuts(&mut self, _gpu: &Gpu, _kernel_batch: u32, _keep_buffers: bool) {}

    // Releases the renderer's buffers and the frame's texture, keeping the frame's values in system memory, so the next frame uploads the texture again and the next render makes its buffers again.
    pub fn trim(&mut self, gpu: &Gpu) {
        gpu.retire(&self.frame.take());
        #[cfg(not(target_family = "wasm"))]
        if let Some(r) = self.renderer.as_mut() {
            r.release(gpu);
        }
    }

    // The bytes the stage holds on the GPU: the frame's texture and the renderer's buffers.
    pub fn gpu_bytes(&self) -> u64 {
        let frame = self.frame.as_ref().map_or(0, crate::gpu::texture_bytes);
        #[cfg(not(target_family = "wasm"))]
        let held = self.renderer.as_ref().map_or(0, |r| r.held_bytes());
        #[cfg(target_family = "wasm")]
        let held = 0;
        frame + held
    }

    // Adds the frame into the plate layer, or into the primary layer for an export in relensed mode, and marks it drawn there.
    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &mut FrameCtx, helpers: &Helpers) {
        self.drawn = false;
        if ctx.mode != Mode::Frame && ctx.mode != Mode::Export && ctx.mode != Mode::Capture {
            return;
        }
        if ctx.isolate.is_some() || ctx.exports.is_some_and(|e| e.only) || !active(ctx.scene) {
            return;
        }
        // The frame's texture is made from its values when an idle trim or a new render released it.
        #[cfg(not(target_family = "wasm"))]
        if self.frame.is_none() {
            if let Some((rgba, out)) = self.rgba.as_ref() {
                self.frame = Some(gpu.texture_with("dofFrame", *out, wgpu::TextureFormat::Rgba32Float, 16, bytemuck::cast_slice(rgba.as_slice())));
            }
        }
        let Some(frame) = self.frame.as_ref() else { return };
        let cap = ctx.capture;
        if ctx.relensed == Some(Relensed::Primary) {
            if ctx.draws_primary && cap.is_none_or(|c| c.primary) {
                helpers.accumulate(gpu, encoder, frame, &ctx.layers.primary);
                ctx.plate_drawn.primary = true;
            }
        } else if cap.is_none_or(|c| c.plate) {
            helpers.accumulate(gpu, encoder, frame, &ctx.layers.plate);
            ctx.plate_drawn.plate = true;
        }
        self.drawn = true;
    }
}
