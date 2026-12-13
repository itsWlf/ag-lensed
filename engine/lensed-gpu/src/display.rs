// Display frames on the GPU (docs/APP.md, Native viewport): the layers composited at the view's exposure and gains and encoded for display, at a display size, read back as RGBA8.
// The composite is fsDisplay of kernels/composite.wgsl, the entry point the browser engine draws its canvas with; when the sensor response replaces the composite, its image is drawn with fsDisplay of kernels/response.wgsl, as the browser's response stage draws it.
// Both write sRGB encoded values (IEC 61966-2-1), dithered by one code value (dither8), to an rgba8unorm target, which the GPU rounds to 8 bits as it rounds the browser's 8 bit canvas, so only width times height times 4 bytes are read back.
// The image is fit inside the display with its aspect ratio kept and a black border, as the browser fits it to its canvas.

use crate::gpu::{bind, entry, pass, view, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::Error;
use std::collections::HashMap;
use wgpu::ShaderStages as S;

pub const DISPLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

// Byte size of DisplayParams in kernels/response.wgsl.
const RESPONSE_DISPLAY_BYTES: u64 = 16;

// One display frame: RGBA8 rows top first, width times 4 bytes each.
#[derive(Clone, Debug)]
pub struct DisplayFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

// The fraction of a display of `size` covered by an image of `image` pixels on each axis, fit inside it with its aspect ratio kept.
pub fn display_fit(image: [u32; 2], size: [u32; 2]) -> [f32; 2] {
    let image_aspect = image[0] as f64 / image[1] as f64;
    let target_aspect = size[0] as f64 / size[1] as f64;
    if target_aspect > image_aspect {
        [(image_aspect / target_aspect) as f32, 1.0]
    } else {
        [1.0, (target_aspect / image_aspect) as f32]
    }
}

// A host's display transform (setHostView of docs/ENGINE.md): a 3D LUT with its shaper and the matrix from the working space to the space the LUT takes.
#[derive(Clone, Debug)]
pub struct HostLut {
    // Points per axis.
    pub size: u32,
    // size^3 RGB triplets, red fastest, display encoded.
    pub data: Vec<f32>,
    pub shaper_min_stops: f32,
    pub shaper_range_stops: f32,
    // Row major.
    pub to_lut: [[f32; 3]; 3],
}

// The uploaded host display transform: group 1 of fsDisplayLut in kernels/composite.wgsl.
struct HostView {
    group: wgpu::BindGroup,
    texture: wgpu::Texture,
    params: wgpu::Buffer,
}

// The response stage's display pipelines by target format, each compiled the first time the response replaces the composite on a target of that format.
struct ResponseDisplay {
    module: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
}

pub struct Display {
    composite: wgpu::RenderPipeline,
    // The composite pipelines of targets in another format than DISPLAY_FORMAT (a canvas surface), compiled on first use.
    composite_module: wgpu::ShaderModule,
    composite_layout: wgpu::PipelineLayout,
    composite_others: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    // The host display transform and its pipelines (fsDisplayLut) by target format, compiled on first use.
    composite_bind_layout: wgpu::BindGroupLayout,
    host_layout: Option<wgpu::BindGroupLayout>,
    host: Option<HostView>,
    host_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    // True when the composite draws through the host display transform while one is set.
    pub use_host: bool,
    response_code: String,
    response: Option<ResponseDisplay>,
    params: wgpu::Buffer,
    response_params: wgpu::Buffer,
    target: Option<wgpu::Texture>,
    staging: Option<(wgpu::Buffer, u64)>,
}

impl Display {
    // `module` is kernels/composite.wgsl and `layout` the composite bind group layout (params, primary, ghost, plate, and pattern layers).
    pub fn new(gpu: &Gpu, kernels: &Kernels, module: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout) -> Display {
        let pl = gpu.pipeline_layout("compositeDisplay", &[layout]);
        Display {
            composite: gpu.render(RenderDesc::new("compositeDisplay", &pl, module, "vsComposite", "fsDisplay", DISPLAY_FORMAT)),
            composite_module: module.clone(),
            composite_layout: pl,
            composite_others: HashMap::new(),
            composite_bind_layout: layout.clone(),
            host_layout: None,
            host: None,
            host_pipelines: HashMap::new(),
            use_host: false,
            response_code: kernels.get("response.wgsl").to_string(),
            response: None,
            params: gpu.uniform("displayParams", crate::engine::COMPOSITE_PARAMS_BYTES),
            response_params: gpu.uniform("responseDisplayParams", RESPONSE_DISPLAY_BYTES),
            target: None,
            staging: None,
        }
    }

    // Sets the host display transform, or clears it with None; the composite draws through it while use_host is true.
    // The LUT is uploaded as an rgba16float 3D texture sampled trilinearly.
    pub fn set_host(&mut self, gpu: &Gpu, lut: Option<&HostLut>) -> Result<(), Error> {
        if let Some(old) = self.host.take() {
            gpu.retire(&old.texture);
            gpu.retire(&old.params);
        }
        let Some(lut) = lut else { return Ok(()) };
        let n = lut.size;
        let count = (n as usize).pow(3);
        if n < 2 || lut.data.len() != count * 3 {
            return Err(Error::new(format!("host view: {} values for a LUT of {n} points per axis", lut.data.len())));
        }
        let f = S::FRAGMENT;
        let layout = self.host_layout.get_or_insert_with(|| {
            gpu.layout("hostView", &[entry::uniform(0, f, false), entry::texture(1, f, true, wgpu::TextureViewDimension::D3), entry::sampler(2, f)])
        });
        let mut half = Vec::with_capacity(count * 8);
        for i in 0..count {
            for v in [lut.data[i * 3], lut.data[i * 3 + 1], lut.data[i * 3 + 2], 1.0] {
                half.extend_from_slice(&half::f16::from_f32(v).to_le_bytes());
            }
        }
        let size = wgpu::Extent3d { width: n, height: n, depth_or_array_layers: n };
        let texture = gpu.create_texture(&wgpu::TextureDescriptor {
            label: Some("hostViewLut"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &half,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(n * 8), rows_per_image: Some(n) },
            size,
        );
        let m = lut.to_lut;
        let words = [
            m[0][0],
            m[0][1],
            m[0][2],
            0.0,
            m[1][0],
            m[1][1],
            m[1][2],
            0.0,
            m[2][0],
            m[2][1],
            m[2][2],
            0.0,
            lut.shaper_min_stops,
            lut.shaper_range_stops,
            n as f32,
            0.0,
        ];
        let params = gpu.buffer_with("hostViewParams", bytemuck::cast_slice(&words), wgpu::BufferUsages::UNIFORM);
        let clamp = wgpu::AddressMode::ClampToEdge;
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hostView"),
            address_mode_u: clamp,
            address_mode_v: clamp,
            address_mode_w: clamp,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D3), ..Default::default() });
        let group = gpu.bind_group("hostView", layout, &[bind::buffer(0, &params), bind::view(1, &view), bind::sampler(2, &sampler)]);
        self.host = Some(HostView { group, texture, params });
        Ok(())
    }

    // True when the composite draws through the host display transform.
    pub fn draws_host(&self) -> bool {
        self.use_host && self.host.is_some()
    }

    // The rgba8unorm target at `size` that read copies out, made again when the size changes.
    pub fn target(&mut self, gpu: &Gpu, size: [u32; 2]) -> wgpu::Texture {
        if let Some(t) = &self.target {
            if t.width() == size[0] && t.height() == size[1] {
                return t.clone();
            }
        }
        let t = gpu.texture("display", size, DISPLAY_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        if let Some(old) = self.target.replace(t.clone()) {
            gpu.retire(&old);
        }
        t
    }

    // Encodes the composite of `layers` (primary, ghost, plate, pattern) into `target`; `params` is CompositeParams of composite.wgsl.
    pub fn encode_composite(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        layout: &wgpu::BindGroupLayout,
        layers: [&wgpu::Texture; 4],
        params: [f32; 12],
        target: &wgpu::Texture,
    ) {
        gpu.write(&self.params, 0, bytemuck::cast_slice(&params));
        let group = gpu.bind_group(
            "compositeDisplay",
            layout,
            &[
                bind::buffer(0, &self.params),
                bind::view(1, &view(layers[0])),
                bind::view(2, &view(layers[1])),
                bind::view(3, &view(layers[2])),
                bind::view(4, &view(layers[3])),
            ],
        );
        let format = target.format();
        let v = view(target);
        if self.draws_host() {
            // fsDisplayLut of composite.wgsl, with the host display transform as group 1.
            if !self.host_pipelines.contains_key(&format) {
                let pl = gpu.pipeline_layout("compositeDisplayLut", &[&self.composite_bind_layout, self.host_layout.as_ref().expect("host layout")]);
                let pipeline = gpu.render(RenderDesc::new("compositeDisplayLut", &pl, &self.composite_module, "vsComposite", "fsDisplayLut", format));
                self.host_pipelines.insert(format, pipeline);
            }
            let mut rp = pass(encoder, &v, Some([0.0, 0.0, 0.0, 1.0]));
            rp.set_pipeline(&self.host_pipelines[&format]);
            rp.set_bind_group(0, &group, &[]);
            rp.set_bind_group(1, &self.host.as_ref().expect("host view").group, &[]);
            rp.draw(0..3, 0..1);
            return;
        }
        if format != DISPLAY_FORMAT && !self.composite_others.contains_key(&format) {
            let pipeline = gpu.render(RenderDesc::new("compositeDisplay", &self.composite_layout, &self.composite_module, "vsComposite", "fsDisplay", format));
            self.composite_others.insert(format, pipeline);
        }
        let pipeline = if format == DISPLAY_FORMAT { &self.composite } else { &self.composite_others[&format] };
        let mut rp = pass(encoder, &v, Some([0.0, 0.0, 0.0, 1.0]));
        rp.set_pipeline(pipeline);
        rp.set_bind_group(0, &group, &[]);
        rp.draw(0..3, 0..1);
    }

    // Encodes the sensor response image into `target` with `gain` and `fit` (DisplayParams of response.wgsl).
    // Each argument is an input of the pass.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_response(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        image: &wgpu::Texture,
        gain: f32,
        rolloff: bool,
        fit: [f32; 2],
        target: &wgpu::Texture,
    ) {
        let code = &self.response_code;
        let r = self.response.get_or_insert_with(|| {
            let module = gpu.module("response.wgsl display", code);
            let f = S::FRAGMENT;
            let layout = gpu.layout("responseDisplay", &[entry::layer(15, f), entry::uniform(16, f, false)]);
            let pipeline_layout = gpu.pipeline_layout("responseDisplay", &[&layout]);
            ResponseDisplay { module, layout, pipeline_layout, pipelines: HashMap::new() }
        });
        let format = target.format();
        if !r.pipelines.contains_key(&format) {
            let pipeline = gpu.render(RenderDesc::new("responseDisplay", &r.pipeline_layout, &r.module, "vsDisplay", "fsDisplay", format));
            r.pipelines.insert(format, pipeline);
        }
        gpu.write(&self.response_params, 0, bytemuck::cast_slice(&[gain, if rolloff { 1.0 } else { 0.0 }, fit[0], fit[1]]));
        let group = gpu.bind_group("responseDisplay", &r.layout, &[bind::view(15, &view(image)), bind::buffer(16, &self.response_params)]);
        let v = view(target);
        let mut rp = pass(encoder, &v, Some([0.0, 0.0, 0.0, 1.0]));
        rp.set_pipeline(&r.pipelines[&format]);
        rp.set_bind_group(0, &group, &[]);
        rp.draw(0..3, 0..1);
    }

    // Copies the target into a reused staging buffer, submits `encoder`, and returns the RGBA8 rows without their row padding.
    pub async fn read(&mut self, gpu: &Gpu, mut encoder: wgpu::CommandEncoder) -> Result<DisplayFrame, Error> {
        let target = self.target.clone().ok_or_else(|| Error::new("display: nothing encoded"))?;
        let (w, h) = (target.width(), target.height());
        let row = w * 4;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let size = padded as u64 * h as u64;
        if !self.staging.as_ref().is_some_and(|(_, s)| *s == size) {
            if let Some((old, _)) = self.staging.take() {
                gpu.release(&old);
            }
            self.staging = Some((gpu.buffer("displayReadback", size, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST), size));
        }
        let staging = &self.staging.as_ref().expect("staging buffer").0;
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: staging,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
            },
            target.size(),
        );
        gpu.submit([encoder.finish()]);
        // The rows are copied out of the mapped buffer once, without their padding.
        gpu.map_wait(staging, size).await?;
        let rgba = {
            let mapped = staging.get_mapped_range(0..size).map_err(|e| Error::new(format!("map failed: {e:?}")))?;
            let mut out = Vec::with_capacity((row * h) as usize);
            for y in 0..h as usize {
                out.extend_from_slice(&mapped[y * padded as usize..y * padded as usize + row as usize]);
            }
            out
        };
        staging.unmap();
        Ok(DisplayFrame { width: w, height: h, rgba })
    }
}
