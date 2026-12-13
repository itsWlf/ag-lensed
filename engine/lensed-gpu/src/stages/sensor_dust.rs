// Sensor dust stage (kernels/sensordust.wgsl): the gain map of sensor.dust multiplied into the primary, ghost, pattern, and plate layers before the sensor stage, or with display "map" written into the primary layer after it (encode_map).
// The gain map is drawn at the primary layer's size once per scene and exports as the layer "dust".

use super::{FrameCtx, Mode};
use crate::gpu::{bind, entry, full, multiply, pass, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::scene::PackedScene;
use wgpu::ShaderStages as S;

struct SceneState {
    group: wgpu::BindGroup,
    held: crate::gpu::Held,
    count: u32,
    image: bool,
    map: bool,
    drawn: bool,
}

pub struct SensorDust {
    layout: wgpu::BindGroupLayout,
    apply_layout: wgpu::BindGroupLayout,
    blob: wgpu::RenderPipeline,
    texture: wgpu::RenderPipeline,
    apply: wgpu::RenderPipeline,
    map: wgpu::RenderPipeline,
    scene: Option<SceneState>,
    // The gain map of the last frame, at the primary layer size.
    pub gain: Option<wgpu::Texture>,
}

impl SensorDust {
    pub fn new(gpu: &Gpu, k: &Kernels) -> SensorDust {
        let module = gpu.module("sensordust.wgsl", k.get("sensordust.wgsl"));
        let vf = S::VERTEX | S::FRAGMENT;
        let layout = gpu.layout("sensorDust", &[entry::uniform(0, vf, false), entry::ro(1, vf), entry::layer(2, S::FRAGMENT)]);
        let apply_layout = gpu.layout("sensorDustApply", &[entry::layer(3, S::FRAGMENT)]);
        let pipeline_layout = gpu.pipeline_layout("sensorDust", &[&layout]);
        let apply_pipeline_layout = gpu.pipeline_layout("sensorDustApply", &[&apply_layout]);
        let fmt = gpu.layer_format;
        SensorDust {
            blob: gpu.render(RenderDesc::new("blob", &pipeline_layout, &module, "vsBlob", "fsBlob", fmt).blend(multiply())),
            texture: gpu.render(RenderDesc::new("texture", &pipeline_layout, &module, "vsFull", "fsTexture", fmt).blend(multiply())),
            apply: gpu.render(RenderDesc::new("apply", &apply_pipeline_layout, &module, "vsFull", "fsApply", fmt).blend(multiply())),
            map: gpu.render(RenderDesc::new("map", &apply_pipeline_layout, &module, "vsFull", "fsMap", fmt)),
            layout,
            apply_layout,
            scene: None,
            gain: None,
        }
    }

    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) {
        if let Some(old) = self.scene.take() {
            gpu.release(&old.held);
        }
        let Some(d) = s.stages.sensor_dust.as_ref() else {
            // The stage is off: its gain map goes too.
            gpu.retire(&self.gain.take());
            return;
        };
        let mut held = crate::gpu::Held::default();
        let params = held.buffer(gpu.buffer_with("sensorDust", &d.params, wgpu::BufferUsages::UNIFORM));
        let particles = held.buffer(gpu.buffer_with("sensorDustParticles", &d.particles, wgpu::BufferUsages::STORAGE));
        let image = held.texture(match &d.image {
            Some(i) => gpu.texture_with("sensorDustImage", [i.width, i.height], wgpu::TextureFormat::R32Float, 4, &i.data),
            None => gpu.texture_with("dustBlank", [1, 1], wgpu::TextureFormat::R32Float, 4, &1.0f32.to_le_bytes()),
        });
        let group = gpu.bind_group("sensorDust", &self.layout, &[bind::buffer(0, &params), bind::buffer(1, &particles), bind::view(2, &view(&image))]);
        self.scene = Some(SceneState { group, held, count: d.count, image: d.image.is_some(), map: s.sensor_dust_display == "map", drawn: false });
    }

    // Draws the gain map at the primary layer's size and format, once per scene.
    fn update_gain(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, primary: &wgpu::Texture) {
        let Some(st) = self.scene.as_mut() else { return };
        let fits = self.gain.as_ref().is_some_and(|g| g.size() == primary.size() && g.format() == primary.format());
        if fits && st.drawn {
            return;
        }
        if !fits {
            gpu.retire(&self.gain.take());
            self.gain = Some(gpu.texture(
                "sensorDustGain",
                [primary.width(), primary.height()],
                primary.format(),
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            ));
        }
        let v = view(self.gain.as_ref().unwrap());
        let mut rp = pass(encoder, &v, Some([1.0; 4]));
        if st.count > 0 {
            rp.set_pipeline(&self.blob);
            rp.set_bind_group(0, &st.group, &[]);
            rp.draw(0..6, 0..st.count);
        }
        if st.image {
            rp.set_pipeline(&self.texture);
            rp.set_bind_group(0, &st.group, &[]);
            rp.draw(0..3, 0..1);
        }
        st.drawn = true;
    }

    // Multiplies the primary, ghost, pattern, and plate layers by the gain map, before the sensor stage reads them; nothing with display "map".
    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) {
        self.encode_display(gpu, encoder, ctx, false);
    }

    // Writes the gain map into the primary layer with display "map", after the sensor stage; nothing with display "apply".
    pub fn encode_map(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) {
        self.encode_display(gpu, encoder, ctx, true);
    }

    fn encode_display(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx, map: bool) {
        let traced = (ctx.mode == Mode::Frame || ctx.mode == Mode::Export) && ctx.post_frame();
        if !(traced || ctx.mode == Mode::Present) || self.scene.as_ref().is_none_or(|s| s.map != map) {
            return;
        }
        let l = ctx.layers;
        self.update_gain(gpu, encoder, &l.primary);
        let gain = self.gain.as_ref().unwrap();
        let group = gpu.bind_group("sensorDustApply", &self.apply_layout, &[bind::view(3, &view(gain))]);
        let targets: Vec<&wgpu::Texture> = if map {
            vec![&l.primary]
        } else {
            let mut t = vec![&l.primary, &l.ghosts, &l.patterns];
            if ctx.plate_loaded {
                t.push(&l.plate);
            }
            t
        };
        for t in targets {
            full(encoder, t, if map { &self.map } else { &self.apply }, &group);
        }
    }
}
