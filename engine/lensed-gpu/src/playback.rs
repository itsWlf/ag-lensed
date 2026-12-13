// The playback cache of the browser host (docs/RENDERING.md, Sequence playback).
// The host owns the textures of a cache entry (host/web/play/frameCache.js); the engine copies its layers into them and rebuilds its layers from them with the copy pass of kernels/playback.wgsl.

use crate::gpu::{bind, entry, f32s, pass, view, Gpu, RenderDesc, SLOT_BYTES};
use crate::Error;
use std::collections::HashMap;
use wgpu::ShaderStages as S;

// Largest finite float16 value; a copy into an rgba16float target is clamped to it over the copy's gain.
const HALF_MAX: f64 = 65504.0;

// The cached layers a post stage draws, in the order present adds them to the pattern layer (the registry's layers with cache "post").
pub const POST_LAYERS: [&str; 4] = ["starburst", "glare", "contamination", "edgeScatter"];

// One layer of a cache entry: the texture holds the layer times `scale`, in the units of the engine's own layers.
#[derive(Clone, Debug)]
pub struct CacheSlot {
    pub texture: wgpu::Texture,
    pub scale: f64,
}

// The layers of a cache entry by stage name; an entry holds any subset.
#[derive(Clone, Debug, Default)]
pub struct CacheSlots {
    pub primary: Option<CacheSlot>,
    pub ghosts: Option<CacheSlot>,
    pub plate: Option<CacheSlot>,
    pub starburst: Option<CacheSlot>,
    pub glare: Option<CacheSlot>,
    pub contamination: Option<CacheSlot>,
    pub edge_scatter: Option<CacheSlot>,
}

impl CacheSlots {
    pub fn get(&self, name: &str) -> Option<&CacheSlot> {
        match name {
            "primary" => self.primary.as_ref(),
            "ghosts" => self.ghosts.as_ref(),
            "plate" => self.plate.as_ref(),
            "starburst" => self.starburst.as_ref(),
            "glare" => self.glare.as_ref(),
            "contamination" => self.contamination.as_ref(),
            "edgeScatter" => self.edge_scatter.as_ref(),
            _ => None,
        }
    }

    pub fn set(&mut self, name: &str, slot: CacheSlot) {
        let place = match name {
            "primary" => &mut self.primary,
            "ghosts" => &mut self.ghosts,
            "plate" => &mut self.plate,
            "starburst" => &mut self.starburst,
            "glare" => &mut self.glare,
            "contamination" => &mut self.contamination,
            "edgeScatter" => &mut self.edge_scatter,
            _ => return,
        };
        *place = Some(slot);
    }
}

// What a capture reports: whether a plate layer was drawn, and render.exposure of the scene, which the ghost layer was culled at before the host's cull headroom.
#[derive(Clone, Copy, Debug)]
pub struct Captured {
    pub plate: bool,
    pub exposure: f64,
}

// The cache entry a present composites.
#[derive(Clone, Copy, Debug)]
pub struct PresentFrame<'a> {
    // True when the entry holds a plate layer.
    pub plate: bool,
    // The entry's frame number, for the sensor noise and grain.
    pub number: u32,
    // The gain of each of POST_LAYERS in the pattern layer: its section's gain in the rig, 0 while the section is off.
    pub gains: [f64; 4],
    // The sensor stage tables of the scene's rig with the entry's emitters (lensed_pack::pack::present_stages), or None when the scene's own emitters are the entry's.
    pub sensor: Option<&'a lensed_pack::scene::SensorStage>,
}

// Returns an error unless a copy's source and target sizes, [columns, rows], are equal.
pub fn same_size(src: [u32; 2], dst: [u32; 2]) -> Result<(), Error> {
    if src == dst {
        return Ok(());
    }
    Err(Error::new(format!("playback cache: a {}x{} layer cannot be copied into a {}x{} layer", src[0], src[1], dst[0], dst[1])))
}

// The copies one encoder can draw: each takes a slot of the parameter buffer, which a capture or a present fills before it submits.
const COPY_SLOTS: u64 = 16;

// The copy pass: dst = (clear ? 0 : dst) + gain * src.
pub struct Playback {
    module: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    // One pipeline per target format; the gain is the blend constant and the clamp limit is a value of the parameter buffer.
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    // The clamp limit of each copy of the encoder being filled, one SLOT_BYTES slot each, read with a dynamic offset.
    params: wgpu::Buffer,
    // The next free slot of `params`.
    next: u64,
}

impl Playback {
    pub fn new(gpu: &Gpu, code: &str) -> Playback {
        let module = gpu.module("playback.wgsl", code);
        let layout = gpu.layout("playbackCopy", &[entry::layer(0, S::FRAGMENT), entry::uniform(1, S::FRAGMENT, true)]);
        let pipeline_layout = gpu.pipeline_layout("playbackCopy", &[&layout]);
        let params = gpu.uniform("playbackCopyParams", COPY_SLOTS * SLOT_BYTES);
        Playback { module, layout, pipeline_layout, pipelines: HashMap::new(), params, next: 0 }
    }

    // Starts the copies of a new encoder: the slots of the parameter buffer are free again, since the encoder before was submitted with the values written for it.
    pub fn begin(&mut self) {
        self.next = 0;
    }

    // The number of pipelines made so far, one per target format.
    pub fn pipeline_count(&self) -> usize {
        self.pipelines.len()
    }

    // Encodes dst = (clear ? 0 : dst) + gain * src; `src` None only clears.
    // Values are clamped before the gain so a float16 target stays finite.
    // The copy reads the source texel at each target texel, so a source of another size than the target is an error (same_size).
    pub fn blit(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        src: Option<&wgpu::Texture>,
        dst: &wgpu::Texture,
        gain: f64,
        clear: bool,
    ) -> Result<(), Error> {
        if let Some(s) = src {
            same_size([s.width(), s.height()], [dst.width(), dst.height()])?;
        }
        let format = dst.format();
        let limit = if format == wgpu::TextureFormat::Rgba16Float { HALF_MAX / gain.max(1e-30) } else { 3e38 };
        if !self.pipelines.contains_key(&format) {
            let constant =
                wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Constant, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            let desc = RenderDesc::new("playbackCopy", &self.pipeline_layout, &self.module, "vsFull", "fsCopy", format)
                .blend(wgpu::BlendState { color: constant, alpha: constant });
            self.pipelines.insert(format, gpu.render(desc));
        }
        let target = view(dst);
        let mut rp = pass(encoder, &target, clear.then_some([0.0; 4]));
        if let Some(s) = src.filter(|_| gain != 0.0) {
            if self.next >= COPY_SLOTS {
                return Err(Error::new(format!("playback cache: more than {COPY_SLOTS} copies in one encoder")));
            }
            let offset = self.next * SLOT_BYTES;
            self.next += 1;
            gpu.write(&self.params, offset, &f32s(&[limit as f32, 0.0, 0.0, 0.0]));
            let group = gpu.bind_group("playbackCopy", &self.layout, &[bind::view(0, &view(s)), bind::sized(1, &self.params, 16)]);
            rp.set_pipeline(&self.pipelines[&format]);
            rp.set_blend_constant(wgpu::Color { r: gain, g: gain, b: gain, a: gain });
            rp.set_bind_group(0, &group, &[offset as u32]);
            rp.draw(0..3, 0..1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::same_size;

    // A post layer drawn at draft size (render.patternScale 0.25) is not copied into a full size pattern layer.
    #[test]
    fn a_copy_between_sizes_is_an_error() {
        assert!(same_size([480, 270], [480, 270]).is_ok());
        let err = same_size([480, 270], [1920, 1080]).expect_err("sizes differ");
        assert!(err.to_string().contains("480x270") && err.to_string().contains("1920x1080"), "{err}");
        assert!(same_size([1920, 1080], [1920, 1079]).is_err());
    }
}
