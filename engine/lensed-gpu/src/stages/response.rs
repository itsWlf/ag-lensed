// Sensor response stage (kernels/response.wgsl): photosite noise, mosaic, clip, grain, and shoulder from the summed plate, primary, ghost, and pattern layers.
// It writes four rgba32float textures at the primary layer size: image, and the difference layers response, noise, and grain.
// With the AHD demosaic (FLAG_AHD) it runs two more passes into three more textures of that size, the candidates of the clean and the noisy mosaic and their homogeneity, made the first time a scene selects AHD.
// When the stage runs, its image replaces the composite: readback returns it and an export's beauty frame is it.
// ResponseParams come from the packed scene; the engine patches the frame, the plate flag, the ghost unscale, and the layer gains of each draw.

use super::{FrameCtx, Mode, Relensed};
use crate::gpu::{bind, view, Gpu};
use crate::kernels::Kernels;
use crate::pack;
use crate::scene::PackedScene;

// Workgroup size per axis of the compute passes (RESPONSE_WORKGROUP).
const WORKGROUP: u32 = 8;

const PARAMS_BYTES: u64 = 128;

// Word of ResponseParams with the FLAG_* bits, and the bit of the AHD demosaic (lensed_pack::stages::response::FLAG_AHD).
const WORD_FLAGS: usize = 2;
const FLAG_AHD: u32 = lensed_pack::stages::response::FLAG_AHD;

// True when a response section selects the AHD demosaic.
pub fn wants_ahd(r: &lensed_pack::scene::Response) -> bool {
    r.params.0.get(WORD_FLAGS * 4..WORD_FLAGS * 4 + 4).is_some_and(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & FLAG_AHD != 0)
}

// Words of ResponseParams the engine sets per draw.
const WORD_FRAME: usize = 6;
const WORD_HAS_PLATE: usize = 7;
const WORD_GHOST_UNSCALE: usize = 25;
const WORD_GAINS: usize = 26;

pub struct Outputs {
    pub source: wgpu::Texture,
    pub clean: wgpu::Texture,
    pub noisy: wgpu::Texture,
    pub image: wgpu::Texture,
    pub response: wgpu::Texture,
    pub noise: wgpu::Texture,
    pub grain: wgpu::Texture,
}

struct SceneState {
    params: Vec<u8>,
    table: wgpu::Buffer,
}

struct Pipelines {
    sum: wgpu::ComputePipeline,
    mosaic: wgpu::ComputePipeline,
    candidates: wgpu::ComputePipeline,
    homogeneity: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
}

// The AHD textures: the candidates of the clean and the noisy mosaic, and their homogeneity.
struct Ahd {
    clean: wgpu::Texture,
    noisy: wgpu::Texture,
    homogeneity: wgpu::Texture,
}

pub struct Response {
    // Kernel source; the pipelines are compiled the first time a scene turns the stage on.
    code: String,
    pipelines: Option<Pipelines>,
    params: wgpu::Buffer,
    blank: wgpu::Texture,
    scene: Option<SceneState>,
    targets: Option<Outputs>,
    ahd: Option<Ahd>,
    // True when the last frame ran the stage, so its image replaces the composite.
    pub active: bool,
}

impl Response {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Response {
        Response {
            code: k.get("response.wgsl").to_string(),
            pipelines: None,
            params: gpu.uniform("responseParams", PARAMS_BYTES),
            blank: gpu.texture("responseBlank", [1, 1], wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::TEXTURE_BINDING),
            scene: None,
            targets: None,
            ahd: None,
            active: false,
        }
    }

    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene) {
        if let Some(old) = self.scene.take() {
            gpu.release(&old.table);
        }
        self.active = false;
        let Some(r) = s.stages.response.as_ref() else {
            // The stage is off: its targets go too.
            self.release_targets(gpu);
            return;
        };
        if self.pipelines.is_none() {
            let module = gpu.module("response.wgsl", &self.code);
            self.pipelines = Some(Pipelines {
                sum: gpu.compute("response csSum", None, &module, "csSum"),
                mosaic: gpu.compute("response csMosaic", None, &module, "csMosaic"),
                candidates: gpu.compute("response csAhdCandidates", None, &module, "csAhdCandidates"),
                homogeneity: gpu.compute("response csAhdHomogeneity", None, &module, "csAhdHomogeneity"),
                finish: gpu.compute("response csFinal", None, &module, "csFinal"),
            });
        }
        let table = gpu.buffer_with("responseGrainTable", &r.grain_table, wgpu::BufferUsages::STORAGE);
        self.scene = Some(SceneState { params: r.params.0.clone(), table });
        let [w, h] = s.layer_size();
        let fits = self.targets.as_ref().is_some_and(|t| t.image.width() == w && t.image.height() == h);
        let make = |label: &str| {
            gpu.texture(
                &format!("response {label}"),
                [w, h],
                wgpu::TextureFormat::Rgba32Float,
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            )
        };
        let wants_ahd = wants_ahd(r);
        let ahd_fits = self.ahd.as_ref().is_some_and(|a| a.clean.width() == w && a.clean.height() == h);
        if wants_ahd && !ahd_fits {
            if let Some(a) = self.ahd.take() {
                gpu.release(&[a.clean, a.noisy, a.homogeneity][..]);
            }
            self.ahd = Some(Ahd { clean: make("ahdClean"), noisy: make("ahdNoisy"), homogeneity: make("ahdHomogeneity") });
        }
        if !fits {
            if let Some(t) = self.targets.take() {
                gpu.release(&[t.source, t.clean, t.noisy, t.image, t.response, t.noise, t.grain][..]);
            }
            self.targets = Some(Outputs {
                source: make("source"),
                clean: make("clean"),
                noisy: make("noisy"),
                image: make("image"),
                response: make("response"),
                noise: make("noise"),
                grain: make("grain"),
            });
        }
    }

    // Releases the targets and the demosaic textures; the next scene with a response section makes them again.
    pub fn release_targets(&mut self, gpu: &Gpu) {
        if let Some(t) = self.targets.take() {
            gpu.retire(&[t.source, t.clean, t.noisy, t.image, t.response, t.noise, t.grain][..]);
        }
        if let Some(a) = self.ahd.take() {
            gpu.retire(&[a.clean, a.noisy, a.homogeneity][..]);
        }
        self.active = false;
    }

    pub fn outputs(&self) -> Option<&Outputs> {
        if self.active {
            self.targets.as_ref()
        } else {
            None
        }
    }

    pub fn encode(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ctx: &FrameCtx) {
        if ctx.mode == Mode::Frame || ctx.mode == Mode::Export {
            if !ctx.post {
                return;
            }
            self.active = false;
            if ctx.isolate.is_some() {
                return;
            }
        } else if ctx.mode != Mode::Present {
            return;
        }
        self.active = false;
        let (Some(st), Some(t), Some(pl)) = (self.scene.as_ref(), self.targets.as_ref(), self.pipelines.as_ref()) else { return };
        let l = ctx.layers;
        // In an export in relensed mode the primary layer holds the relensed plate, so the plate layer is left out.
        let has_plate = ctx.plate_loaded && ctx.relensed != Some(Relensed::Primary);
        let g = ctx.gains;
        let params = pack::patch(
            &st.params,
            &[
                (WORD_FRAME, ctx.frame),
                (WORD_HAS_PLATE, has_plate as u32),
                (WORD_GHOST_UNSCALE, (1.0 / ctx.ghost_pre_scale).to_bits()),
                (WORD_GAINS, g.plate.to_bits()),
                (WORD_GAINS + 1, g.primary.to_bits()),
                (WORD_GAINS + 2, g.ghost.to_bits()),
            ],
        );
        gpu.write(&self.params, 0, &params);
        let p = &self.params;
        let plate = if has_plate { &l.plate } else { &self.blank };
        let sum = gpu.bind_group(
            "responseSum",
            &pl.sum.get_bind_group_layout(0),
            &[
                bind::buffer(0, p),
                bind::view(1, &view(plate)),
                bind::view(2, &view(&l.primary)),
                bind::view(3, &view(&l.ghosts)),
                bind::view(4, &view(&t.source)),
                bind::view(17, &view(&l.patterns)),
            ],
        );
        let mosaic = gpu.bind_group(
            "responseMosaic",
            &pl.mosaic.get_bind_group_layout(0),
            &[bind::buffer(0, p), bind::view(5, &view(&t.source)), bind::view(6, &view(&t.clean)), bind::view(7, &view(&t.noisy))],
        );
        // Without AHD the final pass reads the blank texture in place of the AHD textures, which it does not sample.
        let ahd = self.ahd.as_ref().filter(|_| u32::from_le_bytes([params[WORD_FLAGS * 4], params[WORD_FLAGS * 4 + 1], params[WORD_FLAGS * 4 + 2], params[WORD_FLAGS * 4 + 3]]) & FLAG_AHD != 0);
        let (ahd_clean, ahd_noisy, ahd_homo) = match ahd {
            Some(a) => (&a.clean, &a.noisy, &a.homogeneity),
            None => (&self.blank, &self.blank, &self.blank),
        };
        let finish = gpu.bind_group(
            "responseFinal",
            &pl.finish.get_bind_group_layout(0),
            &[
                bind::buffer(0, p),
                bind::view(5, &view(&t.source)),
                bind::view(8, &view(&t.clean)),
                bind::view(9, &view(&t.noisy)),
                bind::buffer(10, &st.table),
                bind::view(11, &view(&t.image)),
                bind::view(12, &view(&t.response)),
                bind::view(13, &view(&t.noise)),
                bind::view(14, &view(&t.grain)),
                bind::view(20, &view(ahd_clean)),
                bind::view(21, &view(ahd_noisy)),
                bind::view(23, &view(ahd_homo)),
            ],
        );
        let ahd_passes = ahd.map(|a| {
            let candidates = gpu.bind_group(
                "responseAhdCandidates",
                &pl.candidates.get_bind_group_layout(0),
                &[bind::buffer(0, p), bind::view(8, &view(&t.clean)), bind::view(9, &view(&t.noisy)), bind::view(18, &view(&a.clean)), bind::view(19, &view(&a.noisy))],
            );
            let homogeneity = gpu.bind_group(
                "responseAhdHomogeneity",
                &pl.homogeneity.get_bind_group_layout(0),
                &[bind::buffer(0, p), bind::view(8, &view(&t.clean)), bind::view(9, &view(&t.noisy)), bind::view(20, &view(&a.clean)), bind::view(21, &view(&a.noisy)), bind::view(22, &view(&a.homogeneity))],
            );
            (candidates, homogeneity)
        });
        let (wx, wy) = (t.image.width().div_ceil(WORKGROUP), t.image.height().div_ceil(WORKGROUP));
        let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("response"), timestamp_writes: None });
        let mut passes = vec![(&pl.sum, &sum), (&pl.mosaic, &mosaic)];
        if let Some((candidates, homogeneity)) = &ahd_passes {
            passes.push((&pl.candidates, candidates));
            passes.push((&pl.homogeneity, homogeneity));
        }
        passes.push((&pl.finish, &finish));
        for (pipeline, group) in passes {
            cp.set_pipeline(pipeline);
            cp.set_bind_group(0, group, &[]);
            cp.dispatch_workgroups(wx, wy, 1);
        }
        self.active = true;
    }
}
