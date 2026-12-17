// The engine of docs/ENGINE.md on wgpu: set_scene(packed), render(view), readback(exposure), and read_layers(request), with display(view, size) for an interactive viewport.
// It encodes one frame: the trace setup (ranges, chunk slots, layer clears) and then every stage in registry::STAGE_ORDER.
// display draws what the browser engine draws to its canvas (display.rs); draft quality is a rig the packer makes (lensed_pack::draft).
// capture and present are the playback cache calls of the browser host (docs/ENGINE.md, Browser host extensions): the host owns the cache textures, and the engine draws into them and composites from them.

use crate::budget::{self, Budget, BudgetSetting, Cuts, Footprint, Prediction};
use crate::display::{display_fit, Display, DisplayFrame, HostLut};
use crate::export::{read_rgba32, PackJob, Packer};
use crate::gpu::{bind, clear, copy, entry, full, DeviceOptions, Gpu, RenderDesc};
use crate::kernels::Kernels;
use crate::playback::{CacheSlot, CacheSlots, Captured, Playback, PresentFrame, POST_LAYERS};
use crate::registry::{self, Resolution, Role, Stage, BEAUTY, STAGE_ORDER};
use crate::scene::PackedScene;
use crate::stages::{
    depth_of_field::DepthOfField, dust::Dust, edge_scatter::EdgeScatter, glare::Glare, lens_blur::LensBlur, plate::PlateStage, resample::Resampler,
    response::Response, sensor_dust::SensorDust, sensor_stage::SensorStage, starburst::Starburst, wave::Wave, Capture, Exports, FrameCtx, Gains, Helpers,
    Layers, Mode, PlateDrawn, Relensed,
};
use crate::timing::GpuTimer;
use crate::trace::{Range, Trace, TraceStage};
use crate::Error;
use lensed_core::profile;
use lensed_core::progress::{self, Progress};
use std::collections::HashMap;
use std::path::PathBuf;
use web_time::Instant;
use wgpu::ShaderStages as S;


const READBACK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

// Byte size of CompositeParams in kernels/composite.wgsl.
pub const COMPOSITE_PARAMS_BYTES: u64 = 48;

#[derive(Clone, Debug, Default)]
pub struct EngineOptions {
    // The kernels/ folder; see kernels.rs for the default.
    pub kernels: Option<PathBuf>,
    pub device: DeviceOptions,
    // The GPU memory budget's setting (budget.rs); LENSED_GPU_BUDGET overrides it.
    pub budget: BudgetSetting,
}

// View only multipliers of the composite on top of the exposure; the plate gain never carries the exposure.
#[derive(Clone, Copy, Debug)]
pub struct LayerGains {
    pub primary: f32,
    pub ghost: f32,
    pub plate_on: bool,
    pub plate_gain: f32,
}

impl Default for LayerGains {
    fn default() -> Self {
        LayerGains { primary: 1.0, ghost: 1.0, plate_on: true, plate_gain: 1.0 }
    }
}

// The settings that change the composite but not the scene (docs/ENGINE.md, View).
#[derive(Clone, Debug)]
pub struct View {
    // Stops on the primary and ghost layers; render.exposure when None.
    pub exposure: Option<f64>,
    pub layer_gains: LayerGains,
    // A ghost id: draw only that ghost, with no plate, primary layer, or later stage.
    pub isolate: Option<String>,
    // False adds each path's scratch sum uncapped, for checks.
    pub radiance_cap: bool,
    // The view transform of display: false clips each channel, true rolls highlights off to white (rolloff in kernels/composite.wgsl).
    pub rolloff: bool,
}

impl Default for View {
    fn default() -> Self {
        View { exposure: None, layer_gains: LayerGains::default(), isolate: None, radiance_cap: true, rolloff: false }
    }
}

// Ghosts to break out in read_layers.
#[derive(Clone, Debug, Default)]
pub enum PerGhost {
    #[default]
    None,
    All,
    Ids(Vec<String>),
}

// The request of read_layers: a flag per request key, the beauty frame, the ghosts to break out, float16 output, the frame number of the noise and grain, and the layer gains of the sensor response sum.
#[derive(Clone, Debug, Default)]
pub struct LayerRequest {
    pub beauty: bool,
    pub flags: Vec<String>,
    pub per_ghost: PerGhost,
    pub half: bool,
    pub frame: Option<u32>,
    // Gains of the plate, primary, and ghost layers in the sum the sensor response reads (Gains::UNIT when None), as the composite the layers are summed into applies them.
    pub response_gains: Option<Gains>,
}

impl LayerRequest {
    // Every layer and every ghost, as the layered EXR export asks.
    pub fn all() -> LayerRequest {
        let flags = ["primary", "plate", "ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation", "dust", "response"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        LayerRequest { beauty: true, flags, per_ghost: PerGhost::All, half: false, frame: None, response_gains: None }
    }

    // Only the layers named, from the request keys and "beauty"; "ghost" or "perGhost" breaks out every ghost, "ghost:<id>" one ghost.
    pub fn only(names: &[String], half: bool) -> LayerRequest {
        let mut r = LayerRequest { half, ..Default::default() };
        for n in names {
            match n.as_str() {
                "beauty" => r.beauty = true,
                "ghost" | "perGhost" => r.per_ghost = PerGhost::All,
                other => match other.strip_prefix("ghost:") {
                    Some(id) => match &mut r.per_ghost {
                        PerGhost::All => {}
                        PerGhost::Ids(ids) => ids.push(id.to_string()),
                        PerGhost::None => r.per_ghost = PerGhost::Ids(vec![id.to_string()]),
                    },
                    None => r.flags.push(other.to_string()),
                },
            }
        }
        r
    }

    fn wants(&self, key: &str) -> bool {
        self.flags.iter().any(|f| f == key)
    }
}

// One read back layer: `key` is beauty, primary, plate, ghosts, barrel, starburst, glare, contamination, edgeScatter, bloom, halation, dust, response, noise, grain, or ghost (with `id`).
// data holds width times height RGB values as float32, rows top first, read back as float16 and widened when half; it is None for a ghost that drew nothing.
#[derive(Clone, Debug)]
pub struct Layer {
    pub key: String,
    pub id: Option<String>,
    pub width: u32,
    pub height: u32,
    pub data: Option<Vec<f32>>,
    pub empty: bool,
    pub half: bool,
}

impl Layer {
    // The layer's values as float32, RGB interleaved.
    pub fn floats(&self) -> Vec<f32> {
        match &self.data {
            None => vec![0.0; (self.width * self.height * 3) as usize],
            Some(d) => d.clone(),
        }
    }

    // The layer's values as float32, RGB interleaved, without a copy.
    pub fn into_floats(self) -> Vec<f32> {
        let len = (self.width * self.height * 3) as usize;
        self.data.unwrap_or_else(|| vec![0.0; len])
    }

    // The EXR layer name: "" for the beauty frame, ghost_<id> for a ghost, the key otherwise.
    pub fn exr_name(&self) -> String {
        match (self.key.as_str(), &self.id) {
            (BEAUTY, _) => String::new(),
            ("ghost", Some(id)) => ghost_layer_name(id),
            (k, _) => k.to_string(),
        }
    }
}

// Layer name of a ghost: ghost_ plus the ghost id with every character other than a letter, digit, or underscore replaced, as ghostLayerName in host/web/export/jobs.js.
pub fn ghost_layer_name(id: &str) -> String {
    // A groove order's sign is kept as p or m, so "w-2:+1" and "w-2:-1" name different layers.
    let body: String = id.replace(":+", "_p").replace(":-", "_m").chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    format!("ghost_{body}")
}

#[derive(Clone, Debug)]
pub struct LayerSet {
    pub width: u32,
    pub height: u32,
    pub ghost_width: u32,
    pub ghost_height: u32,
    pub half: bool,
    pub layers: Vec<Layer>,
    pub passes: u32,
    pub encode_ms: f64,
    pub gpu_ms: f64,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub primary_meshes: u32,
    pub ghost_meshes: u32,
    pub chunks: u32,
    pub chunk_meshes: u32,
    // Meshes the last frame's plan skipped (the mesh skip of trace.rs).
    pub skipped_meshes: u32,
    pub layer_format: String,
    pub ghost_pre_scale: f32,
    pub float32_blendable: bool,
    pub adapter: String,
    pub backend: String,
}

// Options of one encoded frame.
struct Encode<'a> {
    mode: Mode,
    exports: Option<&'a Exports>,
    // The layers a playback cache capture draws: only they are cleared and traced, and the stages after the trace are left out.
    capture: Option<Capture>,
    isolate: Option<&'a str>,
    frame: u32,
    gains: Gains,
    radiance_cap: bool,
}

struct Composite {
    layout: wgpu::BindGroupLayout,
    linear: wgpu::RenderPipeline,
    params: wgpu::Buffer,
}

// The textures the engine draws at a reduced size and then upsamples into its layers: the ghost and pattern layers at render.flareOutput, and the plate effects at render.plateEffectsOutput, in the plate layer or, for an export in relensed mode, in the primary layer.
// Each is None when that layer is drawn at its own size.
#[derive(Default)]
struct Reduced {
    ghosts: Option<wgpu::Texture>,
    patterns: Option<wgpu::Texture>,
    plate: Option<wgpu::Texture>,
    primary: Option<wgpu::Texture>,
}

pub struct Engine {
    // The device the engine draws with, with a ledger of the textures and buffers this engine made (Gpu::with_own_ledger).
    gpu: std::sync::Arc<Gpu>,
    // The Gpu the engine was made with, which other engines may share, held so a shared device stays while this engine lives.
    _shared: std::sync::Arc<Gpu>,
    kernels: Kernels,
    trace: Trace,
    helpers: Helpers,
    plate: PlateStage,
    lens_blur: LensBlur,
    depth_of_field: DepthOfField,
    starburst: Starburst,
    wave: Wave,
    glare: Glare,
    dust: Dust,
    edge_scatter: EdgeScatter,
    sensor_stage: SensorStage,
    sensor_dust: SensorDust,
    response: Response,
    resampler: Resampler,
    composite: Composite,
    display: Display,
    packer: Packer,
    scene: Option<PackedScene>,
    layers: Option<Layers>,
    reduced: Reduced,
    readback: Option<wgpu::Texture>,
    view: View,
    export_textures: HashMap<String, wgpu::Texture>,
    last_chunks: u32,
    // GPU stage times of read_layers, while profiling is on (timing.rs).
    timer: Option<GpuTimer>,
    // The copy pass of the playback cache, made by the first capture or present.
    playback: Option<Playback>,
    // The progress of the frame being drawn, which the host reads from another thread (set_progress, docs/ENGINE.md, Progress).
    progress: Progress,
    // The GPU memory budget, the cuts the scene set last takes under it, and the model's prediction for that scene (docs/RENDERING.md, GPU memory).
    budget: Budget,
    cuts: Cuts,
    prediction: Option<Prediction>,
    // The scene a Trim::Scene released, which the next draw sets again.
    trimmed: Option<PackedScene>,
    // The layers of the last drawn frame before the finishing stages (docs/RENDERING.md, Stage order and the layer cache).
    layer_cache: LayerCache,
    // The times each stage of STAGE_ORDER was encoded, in that order.
    stage_runs: [u64; STAGE_ORDER.len()],
}

// The groups of stages whose layers the layer cache keeps apart (docs/RENDERING.md, Stage order and the layer cache): the plate group draws the plate layer, the primary stage the primary layer, the ghost stage the ghost layer, and the lens stages after the trace (the starburst, the glare, the lens contamination, and the edge scatter) the pattern layer.
const PLATE_GROUP: usize = 0;
const PRIMARY_GROUP: usize = 1;
const GHOST_GROUP: usize = 2;
const PATTERN_GROUP: usize = 3;
const GROUPS: usize = 4;

// The group of a stage before the finishing stages, None for a finishing stage.
fn stage_group(stage: Stage) -> Option<usize> {
    match stage {
        Stage::Plate | Stage::DepthOfField | Stage::LensBlur => Some(PLATE_GROUP),
        Stage::Primary => Some(PRIMARY_GROUP),
        Stage::Ghosts => Some(GHOST_GROUP),
        Stage::Starburst | Stage::Glare | Stage::Dust | Stage::EdgeScatter => Some(PATTERN_GROUP),
        Stage::SensorDust | Stage::SensorStage | Stage::Response => None,
    }
}

// What the layer cache holds: for each group, whether its layers before the finishing stages (the sensor dust, the sensor stage, the sensor response) are those of the scene and view set now; the isolated ghost and radiance cap they were drawn with, and for an export the snapshot textures it drew (Exports::snapshots); and copies of them while a finishing stage changes the layers in place.
#[derive(Default)]
struct LayerCache {
    fresh: [bool; GROUPS],
    key: (Option<String>, bool, Option<u16>),
    copies: Option<Layers>,
    // True when a finishing stage has changed the layers in place since the copies were made or copied back.
    changed: bool,
    // True when the layers in place hold the cached layers with the sensor dust and the sensor stage of the scene set now applied, so a frame runs the response alone.
    finished: bool,
}

impl LayerCache {
    // True when every group's layers are those of the scene and view set now.
    fn valid(&self) -> bool {
        self.fresh.iter().all(|f| *f)
    }

    // Forgets what the layers hold; the next frame draws every stage.
    fn invalidate(&mut self) {
        self.fresh = [false; GROUPS];
        self.finished = false;
    }
}

// True when two scenes agree in what every group of the layer cache reads: the layer sizes and format, and the render section without the exposure, the flare tint, and the primary and ghost switches, and the switches of the bloom and the halation.
fn same_frame(a: &PackedScene, b: &PackedScene) -> bool {
    let render = {
        let mut r = a.render.clone();
        r.exposure = b.render.exposure;
        r.flare_tint = b.render.flare_tint;
        r.primary = b.render.primary;
        r.ghosts = b.render.ghosts;
        r == b.render
    };
    let enabled = {
        let mut e = a.enabled.clone();
        e.sensor_dust = b.enabled.sensor_dust;
        e.response = b.enabled.response;
        e.lens_blur = b.enabled.lens_blur;
        e.depth_of_field = b.enabled.depth_of_field;
        e.starburst = b.enabled.starburst;
        e.glare = b.enabled.glare;
        e.contamination = b.enabled.contamination;
        e.edge_scatter = b.enabled.edge_scatter;
        e == b.enabled
    };
    render
        && enabled
        && a.format == b.format
        && a.version == b.version
        && a.layer_format == b.layer_format
        && a.ghost_pre_scale == b.ghost_pre_scale
        && a.sensor == b.sensor
        && a.ghost_layer == b.ghost_layer
        && a.pattern_layer == b.pattern_layer
        && a.flare_drawn == b.flare_drawn
        && a.plate_drawn == b.plate_drawn
}

// True when two scenes agree in what the plate group reads besides same_frame: the plate, the layered plate, and the lens blur and depth of field sections and switches.
fn same_plate_group(a: &PackedScene, b: &PackedScene) -> bool {
    a.plate == b.plate
        && a.depth_plate == b.depth_plate
        && a.stages.lens_blur == b.stages.lens_blur
        && a.stages.depth_of_field == b.stages.depth_of_field
        && a.enabled.lens_blur == b.enabled.lens_blur
        && a.enabled.depth_of_field == b.enabled.depth_of_field
}

// True when two scenes agree in what both trace stages read besides same_frame and their meshes and paths: the lens tables, grid, emitters, and uniforms, the paraxial values, the iris and the lens contamination screen of the iris mask, the wavelengths, the plate the footprint kernels bind, and the number of meshes the trace's buffers are sized for.
fn same_trace(a: &PackedScene, b: &PackedScene) -> bool {
    let screen = |s: &PackedScene| s.stages.dust.as_ref().and_then(|d| d.screen.clone());
    a.paraxial == b.paraxial
        && a.iris == b.iris
        && a.wavelengths == b.wavelengths
        && a.trace == b.trace
        && a.grid == b.grid
        && a.emitters == b.emitters
        && a.uniforms == b.uniforms
        && a.plate == b.plate
        && a.meshes.expected == b.meshes.expected
        && screen(a) == screen(b)
}

// The direct path's meshes, the first meshes.primary of the mesh table.
fn primary_meshes(s: &PackedScene) -> &[u8] {
    let end = (s.meshes.primary as usize * lensed_pack::meshes::MESH_BYTES).min(s.meshes.table.0.len());
    &s.meshes.table.0[..end]
}

// True when two scenes agree in what the primary stage reads besides same_frame and same_trace: render.primary, the direct path's meshes and its entry of the path table, and the wave images.
fn same_primary_group(a: &PackedScene, b: &PackedScene) -> bool {
    let direct = |s: &PackedScene| s.paths.table.0.get(..lensed_pack::meshes::PATH_BYTES).map(<[u8]>::to_vec);
    same_trace(a, b)
        && a.render.primary == b.render.primary
        && a.meshes.primary == b.meshes.primary
        && primary_meshes(a) == primary_meshes(b)
        && direct(a) == direct(b)
        && a.stages.wave == b.stages.wave
}

// True when two scenes agree in what the ghost stage reads besides same_frame and same_trace: render.ghosts, the meshes after the direct path's with their ranges, and the paths.
fn same_ghost_group(a: &PackedScene, b: &PackedScene) -> bool {
    fn ghost_meshes(s: &PackedScene) -> &[u8] {
        &s.meshes.table.0[primary_meshes(s).len()..]
    }
    same_trace(a, b)
        && a.render.ghosts == b.render.ghosts
        && a.meshes.count == b.meshes.count
        && a.meshes.primary == b.meshes.primary
        && a.meshes.coarse == b.meshes.coarse
        && a.meshes.ranges == b.meshes.ranges
        && ghost_meshes(a) == ghost_meshes(b)
        && a.paths == b.paths
}

// True when two scenes agree in what the stages of the pattern layer read besides same_frame: their sections and switches.
fn same_pattern_group(a: &PackedScene, b: &PackedScene) -> bool {
    a.stages.starburst == b.stages.starburst
        && a.stages.glare == b.stages.glare
        && a.stages.dust == b.stages.dust
        && a.stages.edge_scatter == b.stages.edge_scatter
        && a.enabled.starburst == b.enabled.starburst
        && a.enabled.glare == b.enabled.glare
        && a.enabled.contamination == b.enabled.contamination
        && a.enabled.edge_scatter == b.enabled.edge_scatter
}

// True when two scenes agree in what the sensor dust and the sensor stage read from the layers' scene: their sections, the sensor dust display and switch, the flare tint, and render.primary.
fn same_sensor_finish(a: &PackedScene, b: &PackedScene) -> bool {
    a.stages.sensor_dust == b.stages.sensor_dust
        && a.stages.sensor_stage == b.stages.sensor_stage
        && a.sensor_dust_display == b.sensor_dust_display
        && a.enabled.sensor_dust == b.enabled.sensor_dust
        && a.render.flare_tint == b.render.flare_tint
        && a.render.primary == b.render.primary
}

// For the plate group, the primary stage, the ghost stage, and the stages of the pattern layer, whether a frame of scene `b` keeps the layers a frame of scene `a` drew for the group.
pub fn kept_groups(a: &PackedScene, b: &PackedScene) -> [bool; 4] {
    if !same_frame(a, b) {
        return [false; GROUPS];
    }
    [same_plate_group(a, b), same_primary_group(a, b), same_ghost_group(a, b), same_pattern_group(a, b)]
}

// True when two scenes differ only in what the finishing stages and the composite read: the frame number, the exposure, the flare tint, the sensor dust, the sensor response, the sensor stage, and the switches of the sensor dust and the response.
// The stages before them then draw the same layers.
pub fn same_upstream(a: &PackedScene, b: &PackedScene) -> bool {
    kept_groups(a, b).iter().all(|k| *k)
}

// True when a finishing stage of the scene changes the layers in place: the sensor dust multiplies them, and the sensor stage adds bloom and halation to the primary layer.
fn finishing_changes_layers(s: &PackedScene) -> bool {
    s.enabled.sensor_dust || s.enabled.bloom || s.enabled.halation
}

// What the engine holds on the GPU and what the model predicts for its scene (Engine::memory).
#[derive(Clone, Debug)]
pub struct MemoryReport {
    pub budget: Budget,
    pub cuts: Cuts,
    // The model's peak and held bytes for the scene set, 0 without one.
    pub predicted_peak: u64,
    pub predicted_held: u64,
    // The bytes per stage the model predicts, largest first.
    pub by_stage: Vec<(&'static str, u64)>,
    // The bytes the device's allocator holds for textures and buffers, and the bytes of its memory blocks, where the backend reports them.
    pub allocated: Option<u64>,
    pub reserved: Option<u64>,
    // The textures and buffers this engine has made, and their bytes, since it was made.
    pub made: (u64, u64),
    // The scratch pool's lent and free bytes, and the textures it has made.
    pub pool: (u64, u64, u64),
    // The depth of field stage's frame texture and buffers.
    pub depth_of_field: u64,
    // The device allocator's allocations by label, largest first (Gpu::allocations).
    pub allocations: Vec<(String, u64)>,
}

// How much an idle trim releases (Engine::trim).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trim {
    // Everything a frame makes again by itself: the scratch pool's free textures, the readback texture, the export textures and readback buffers, the trace's tables and buffers, and the depth of field stage's buffers and frame texture (its values stay in system memory); the layers and the layer cache stay.
    Scratch,
    // Also the layer cache and the scene's layers and tables: the next draw sets the scene again from the packed scene the engine keeps in system memory.
    Scene,
}

impl Engine {
    // Creates the device and compiles every kernel.
    // The backend is the first in wgpu's adapter order among those LENSED_BACKEND (or WGPU_BACKEND) allows.
    #[cfg(not(target_family = "wasm"))]
    pub fn new(options: EngineOptions) -> Result<Engine, Error> {
        Engine::on_backends(options, None)
    }

    // Creates the device, awaiting it, and compiles the kernels handed in; the entry of a host without blocking calls or a kernels folder (the browser build).
    pub async fn create(options: EngineOptions, kernels: Kernels) -> Result<Engine, Error> {
        // The browser build runs on one thread, where the device is not Send.
        #[allow(clippy::arc_with_non_send_sync)]
        let gpu = std::sync::Arc::new(Gpu::create(&options.device, None).await?);
        panic_on_gpu_errors(&gpu);
        Engine::build(gpu, kernels, options.budget)
    }

    // An engine on a device the host made and shares between engines, with the kernels handed in.
    // The host handles the device's errors: no handler is set here.
    pub fn with_gpu(gpu: std::sync::Arc<Gpu>, kernels: Kernels) -> Result<Engine, Error> {
        Engine::build(gpu, kernels, BudgetSetting::default())
    }

    // As new, on one of `backends` when given, which the tests use to run on every backend.
    #[cfg(not(target_family = "wasm"))]
    pub fn on_backends(options: EngineOptions, backends: Option<wgpu::Backends>) -> Result<Engine, Error> {
        let kernels = Kernels::load(options.kernels.as_deref())?;
        let gpu = Gpu::shared(&options.device, backends)?;
        panic_on_gpu_errors(&gpu);
        Engine::build(gpu, kernels, options.budget)
    }

    fn build(shared: std::sync::Arc<Gpu>, kernels: Kernels, setting: BudgetSetting) -> Result<Engine, Error> {
        #[allow(clippy::arc_with_non_send_sync)]
        let gpu = std::sync::Arc::new(shared.with_own_ledger());
        let module = gpu.module("composite.wgsl", kernels.get("composite.wgsl"));
        let f = S::FRAGMENT;
        let layout = gpu.layout("composite", &[entry::uniform(0, f, false), entry::layer(1, f), entry::layer(2, f), entry::layer(3, f), entry::layer(4, f)]);
        let pl = gpu.pipeline_layout("composite", &[&layout]);
        let display = Display::new(&gpu, &kernels, &module, &layout);
        let composite = Composite {
            linear: gpu.render(RenderDesc::new("compositeLinear", &pl, &module, "vsComposite", "fsLinear", READBACK_FORMAT)),
            layout,
            params: gpu.uniform("compositeParams", COMPOSITE_PARAMS_BYTES),
        };
        let timer = GpuTimer::new(&gpu);
        Ok(Engine {
            trace: Trace::new(&gpu, &kernels),
            helpers: Helpers::new(&gpu, &kernels),
            plate: PlateStage::new(&gpu, &kernels),
            lens_blur: LensBlur::new(&gpu, &kernels),
            depth_of_field: DepthOfField::new(&kernels),
            starburst: Starburst::new(&gpu, &kernels),
            wave: Wave::new(&gpu, &kernels),
            glare: Glare::new(&gpu, &kernels),
            dust: Dust::new(&gpu, &kernels),
            edge_scatter: EdgeScatter::new(&gpu, &kernels),
            sensor_stage: SensorStage::new(&gpu, &kernels),
            sensor_dust: SensorDust::new(&gpu, &kernels),
            response: Response::new(&gpu, &kernels),
            resampler: Resampler::new(&gpu, &kernels),
            packer: Packer::new(&gpu, &kernels),
            composite,
            display,
            gpu,
            _shared: shared,
            kernels,
            scene: None,
            layers: None,
            reduced: Reduced::default(),
            readback: None,
            view: View::default(),
            export_textures: HashMap::new(),
            last_chunks: 0,
            timer,
            playback: None,
            progress: Progress::default(),
            budget: Budget::fixed(u64::MAX),
            cuts: Cuts::NONE,
            prediction: None,
            trimmed: None,
            layer_cache: LayerCache::default(),
            stage_runs: [0; STAGE_ORDER.len()],
        }
        .with_budget(setting))
    }

    // Sets the budget from the adapter's memory and `setting` (LENSED_GPU_BUDGET over it), and the strict check of LENSED_GPU_BUDGET_STRICT.
    fn with_budget(mut self, setting: BudgetSetting) -> Engine {
        self.set_budget(setting);
        self
    }

    // Sets the GPU memory budget from the adapter's memory and `setting`, with LENSED_GPU_BUDGET over it.
    // The scene held is planned again under it: its cuts change where the plan's do, and nothing is drawn again (cuts never change the picture).
    // Returns false when the scene held no longer fits, which is then dropped, so the next scene set is refused or cut as any other.
    pub fn set_budget(&mut self, setting: BudgetSetting) -> bool {
        self.budget = Budget::choose(&self.gpu.adapter_memory(), self.gpu.limits.max_buffer_size, &setting.with_env());
        self.gpu.set_parts_in_flight(if self.budget.bytes < 3 * budget::GIB { 1 } else { crate::gpu::PARTS_IN_FLIGHT });
        let strict = std::env::var(budget::STRICT_VAR).is_ok_and(|v| !v.is_empty() && v != "0");
        self.gpu.set_strict_budget(if strict { self.budget.bytes } else { 0 });
        let Some(scene) = self.scene.as_ref() else { return true };
        match budget::plan(&self.footprint(scene), &self.budget) {
            Ok(prediction) => {
                if prediction.cuts != self.cuts {
                    self.apply_cuts(prediction.cuts);
                }
                self.prediction = Some(prediction);
                true
            }
            Err(_) => {
                self.scene = None;
                self.release_scene_resources();
                self.prediction = None;
                false
            }
        }
    }

    // The GPU memory budget.
    pub fn budget(&self) -> &Budget {
        &self.budget
    }

    // What the engine holds on the GPU and what the model predicts for its scene.
    pub fn memory(&self) -> MemoryReport {
        let p = self.prediction.as_ref();
        MemoryReport {
            budget: self.budget.clone(),
            cuts: self.cuts,
            predicted_peak: p.map_or(0, |p| p.peak()),
            predicted_held: p.map_or(0, |p| p.held()),
            by_stage: p.map_or_else(Vec::new, |p| p.by_stage()),
            allocated: self.gpu.allocated_bytes(),
            reserved: self.gpu.reserved_bytes(),
            made: self.gpu.made(),
            pool: self.gpu.scratch_bytes(),
            depth_of_field: self.depth_of_field.gpu_bytes(),
            allocations: self.gpu.allocations(),
        }
    }

    // The footprint of a scene at this engine's layer format and limits (budget::Footprint::of).
    pub fn footprint(&self, scene: &PackedScene) -> Footprint {
        let layer_bytes = if self.gpu.layer_format == wgpu::TextureFormat::Rgba32Float { 16 } else { 8 };
        Footprint::of(scene, layer_bytes, crate::trace::trace_limits(&self.gpu))
    }

    // Releases what an idle viewport does not need (Trim); the next frame makes again what it uses, with the same picture.
    pub fn trim(&mut self, level: Trim) {
        // The layer cache stays through Trim::Scratch: it is what the next view change draws from.
        if level == Trim::Scene {
            self.release_layer_cache();
        }
        // The trace's tables and chunk buffers are made again by the next frame that traces; a view change drawn from the layer cache needs none.
        self.trace.release_scene(&self.gpu);
        self.gpu.trim_scratch(0);
        self.gpu.release(&self.readback.take());
        self.release_exports();
        self.packer.release(&self.gpu);
        self.depth_of_field.trim(&self.gpu);
        if level == Trim::Scene && self.trimmed.is_none() {
            if let Some(scene) = self.scene.take() {
                self.release_scene_resources();
                self.trimmed = Some(scene);
            }
        }
        self.gpu.submit([]);
        // Natively the device frees what was released once it is polled after the GPU finished with it, so the trim waits for that here.
        #[cfg(not(target_family = "wasm"))]
        let _ = self.gpu.wait_own();
    }

    // Drops the scene's layers and every stage's tables and textures by making each stage again from its pipelines, which the device keeps (Gpu::with_own_ledger); the depth of field stage keeps its frame's values in system memory.
    fn release_scene_resources(&mut self) {
        self.layer_cache.invalidate();
        let gpu = self.gpu.clone();
        let k = &self.kernels;
        if let Some(l) = self.layers.take() {
            gpu.release(&[l.primary, l.ghosts, l.plate, l.patterns][..]);
        }
        let r = std::mem::take(&mut self.reduced);
        gpu.release(&[r.ghosts, r.patterns, r.plate, r.primary][..]);
        self.trace = Trace::new(&gpu, k);
        self.trace.grid_bytes = self.cuts.grid_bytes;
        self.plate = PlateStage::new(&gpu, k);
        self.lens_blur = LensBlur::new(&gpu, k);
        self.starburst = Starburst::new(&gpu, k);
        self.wave = Wave::new(&gpu, k);
        self.glare = Glare::new(&gpu, k);
        self.dust = Dust::new(&gpu, k);
        self.edge_scatter = EdgeScatter::new(&gpu, k);
        self.sensor_stage = SensorStage::new(&gpu, k);
        self.sensor_dust = SensorDust::new(&gpu, k);
        self.response = Response::new(&gpu, k);
        self.playback = None;
    }

    // The scene set before a Trim::Scene, set again here before the next draw.
    fn restore(&mut self) -> Result<(), Error> {
        if let Some(scene) = self.trimmed.take() {
            #[cfg(not(target_family = "wasm"))]
            return self.set_scene(scene);
            #[cfg(target_family = "wasm")]
            {
                self.scene = Some(scene);
                return Err(Error::new("trim: the browser engine sets its scene again through set_scene_async"));
            }
        }
        Ok(())
    }

    // Releases the export textures read_layers and capture keep for their next call.
    // Layers an export kept go with them, since its snapshot textures are among them.
    fn release_exports(&mut self) {
        let textures: Vec<wgpu::Texture> = self.export_textures.drain().map(|(_, t)| t).collect();
        self.gpu.retire(&textures);
        self.forget_export_layers();
    }

    // Forgets the layers of an export, whose snapshot textures were released or made again.
    fn forget_export_layers(&mut self) {
        if self.layer_cache.key.2.is_some() {
            self.layer_cache.invalidate();
        }
    }

    // The bytes of the trace's grid, density, and Jacobian buffers after the last frame (Trace::read_grid).
    #[cfg(not(target_family = "wasm"))]
    pub fn read_grid(&self) -> Vec<Vec<u8>> {
        self.trace.read_grid(&self.gpu)
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    // Sets the progress handle the engine reports each frame's stages to: each stage as it is encoded, the parts the trace stages and the depth of field stage submit, and the wait for the GPU at the end.
    pub fn set_progress(&mut self, progress: Progress) {
        self.progress = progress;
    }

    // The progress handle the engine reports to.
    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    // The engine's Gpu, for a caller that wraps work on the engine in error scopes (Gpu::catch_errors) without holding the engine.
    pub fn gpu_handle(&self) -> std::sync::Arc<Gpu> {
        self.gpu.clone()
    }

    // The number of times the plate stage computed the distort maps of a relensed plate.
    pub fn plate_maps_computed(&self) -> u64 {
        self.plate.maps_computed
    }

    pub fn kernels_dir(&self) -> &std::path::Path {
        &self.kernels.dir
    }

    // Sets the scene: uploads every table, sizes the layers, and draws the iris mask.
    #[cfg(not(target_family = "wasm"))]
    pub fn set_scene(&mut self, scene: PackedScene) -> Result<(), Error> {
        pollster::block_on(self.set_scene_async(scene))
    }

    // As set_scene, awaiting the read back of the distort maps of a relensed plate.
    // A stage whose section of the scene is the one of the scene before keeps what it uploaded for it: the lens blur atlas, the glare kernel, the lens contamination tables, the sensor dust tables, the starburst textures, and the iris mask.
    // The lens contamination and lens blur stages upload only the tables of a changed section that differ from those of the section before, and the iris mask is drawn again only when the iris or the contamination screen changed.
    pub async fn set_scene_async(&mut self, scene: PackedScene) -> Result<(), Error> {
        scene.output_filter()?;
        // A scene trimmed away is replaced: its stages were made again empty.
        if self.trimmed.take().is_some() {
            self.scene = None;
        }
        // The scene is cut to the budget before anything is uploaded, or refused with a message that names the stage and the settings that lower it.
        let span = profile::span("upload.plan");
        let footprint = self.footprint(&scene);
        let prediction = budget::plan(&footprint, &self.budget).map_err(|(_, message)| Error::new(message))?;
        self.apply_cuts(prediction.cuts);
        self.prediction = Some(prediction);
        span.end();
        let gpu = &self.gpu;
        // The scene before, while every stage still holds its tables.
        let before = self.scene.take();
        // A group whose inputs differ from the scene before's draws its layers again; the layers of the other groups stay in the layer cache.
        let span = profile::span("upload.compare");
        match before.as_ref() {
            Some(b) => {
                let c = &mut self.layer_cache;
                for (fresh, kept) in c.fresh.iter_mut().zip(kept_groups(b, &scene)) {
                    *fresh &= kept;
                }
                c.finished &= c.valid() && same_sensor_finish(b, &scene);
            }
            None => self.layer_cache.invalidate(),
        }
        span.end();
        let span = profile::span("upload.plate");
        if let Err(e) = self.plate.set_scene(gpu, &scene).await {
            // The plate stage may have released the plate the scene before bound, so no scene is kept.
            drop(before);
            return Err(e);
        }
        span.end();
        let b = before.as_ref();
        let same_lens_blur = b.is_some_and(|b| b.stages.lens_blur == scene.stages.lens_blur);
        let same_glare = b.is_some_and(|b| b.stages.glare == scene.stages.glare);
        let same_dust = b.is_some_and(|b| b.stages.dust == scene.stages.dust);
        let same_sensor_dust = b.is_some_and(|b| b.stages.sensor_dust == scene.stages.sensor_dust && b.sensor_dust_display == scene.sensor_dust_display);
        // The iris mask is drawn from the iris parameters and the lens contamination screen; the lens patterns of the section do not change it.
        let same_screen =
            b.is_some_and(|b| b.stages.dust.as_ref().and_then(|d| d.screen.as_ref()) == scene.stages.dust.as_ref().and_then(|d| d.screen.as_ref()));
        let same_iris = same_screen && b.is_some_and(|b| crate::pack::iris_params(b) == crate::pack::iris_params(&scene));
        let span = profile::span("upload.trace");
        self.trace.set_scene(gpu, &scene, &self.plate.texture);
        self.plate.release_replaced(gpu);
        span.end();
        let span = profile::span("upload.lensBlur");
        if !same_lens_blur {
            self.lens_blur.set_scene(gpu, b.and_then(|b| b.stages.lens_blur.as_ref()), &scene);
        }
        span.end();
        let span = profile::span("upload.depthOfField");
        // The depth of field stage renders its frame here, reporting its steps to the progress handle.
        if let Err(e) = self.depth_of_field.set_scene(gpu, &scene, &self.progress) {
            self.scene = before;
            return Err(e);
        }
        span.end();
        let span = profile::span("upload.starburst");
        self.starburst.set_scene(gpu, &scene);
        self.wave.set_scene(gpu, &scene);
        span.end();
        let span = profile::span("upload.glare");
        if !same_glare {
            self.glare.set_scene(gpu, &scene);
        }
        span.end();
        let span = profile::span("upload.dust");
        if !same_dust {
            self.dust.set_scene(gpu, b.and_then(|b| b.stages.dust.as_ref()), &scene);
        }
        span.end();
        let span = profile::span("upload.edgeScatter");
        self.edge_scatter.set_scene(gpu, &scene);
        span.end();
        let span = profile::span("upload.sensorStage");
        self.sensor_stage.set_scene(gpu, &scene);
        span.end();
        let span = profile::span("upload.sensorDust");
        if !same_sensor_dust {
            self.sensor_dust.set_scene(gpu, &scene);
        }
        span.end();
        let span = profile::span("upload.response");
        self.response.set_scene(gpu, &scene);
        span.end();
        let span = profile::span("upload.layers");
        let usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        let size = scene.layer_size();
        let ghost = scene.ghost_layer_size();
        let pattern = scene.pattern_layer_size();
        let fits = self.layers.as_ref().is_some_and(|l| {
            l.primary.width() == size[0]
                && l.primary.height() == size[1]
                && l.ghosts.width() == ghost[0]
                && l.ghosts.height() == ghost[1]
                && l.patterns.width() == pattern[0]
                && l.patterns.height() == pattern[1]
        });
        if !fits {
            let fmt = gpu.layer_format;
            if let Some(old) = self.layers.take() {
                gpu.release(&[old.primary, old.ghosts, old.plate, old.patterns][..]);
            }
            gpu.release(&self.readback.take());
            self.layers = Some(Layers {
                primary: gpu.texture("primaryLayer", size, fmt, usage),
                ghosts: gpu.texture("ghostLayer", ghost, fmt, usage),
                plate: gpu.texture("plateLayer", size, fmt, usage),
                patterns: gpu.texture("patternLayer", pattern, fmt, usage),
            });
        }
        // The textures of the layers drawn at a reduced size: kept while their size holds, made at the drawn size, or released when the layer is drawn at its own size.
        let plate_size = scene.plate_effects_size();
        let wanted = [
            (scene.ghost_drawn_size(), ghost, true, "ghostLayerDrawn"),
            (scene.pattern_drawn_size(), pattern, true, "patternLayerDrawn"),
            (plate_size, size, true, "plateEffectsDrawn"),
            // An export in relensed mode draws the plate effects into the primary layer.
            (plate_size, size, scene.render.primary_source == "relensed", "primaryPlateEffectsDrawn"),
        ];
        let held = [&mut self.reduced.ghosts, &mut self.reduced.patterns, &mut self.reduced.plate, &mut self.reduced.primary];
        for ((drawn, own, used, label), slot) in wanted.into_iter().zip(held) {
            let need = used && drawn != own;
            if slot.as_ref().is_some_and(|t| !need || t.width() != drawn[0] || t.height() != drawn[1]) {
                gpu.release(&slot.take());
            }
            if need && slot.is_none() {
                *slot = Some(gpu.texture(label, drawn, gpu.layer_format, usage));
            }
        }
        span.end();
        let span = profile::span("upload.iris");
        if !same_iris {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            self.trace.encode_iris(gpu, &mut encoder);
            // Stages that act on the pupil (lens contamination) multiply into the iris mask.
            self.dust.encode_iris(&mut encoder, &self.trace.iris_texture);
            self.trace.encode_iris_mips(gpu, &mut encoder);
            gpu.submit([encoder.finish()]);
        }
        span.end();
        self.scene = Some(scene);
        Ok(())
    }

    // Applies the cuts of a scene's plan: the trace's chunk budget, the depth of field kernel batches and whether its buffers stay, the readback texture and export textures when nothing is cached, and the pool's cap.
    fn apply_cuts(&mut self, cuts: Cuts) {
        self.cuts = cuts;
        self.trace.grid_bytes = cuts.grid_bytes;
        self.depth_of_field.set_cuts(&self.gpu, cuts.kernel_batch, cuts.cache);
        if !cuts.cache {
            self.release_layer_cache();
            self.gpu.release(&self.readback.take());
            self.release_exports();
            self.packer.release(&self.gpu);
        }
        self.gpu.trim_scratch(cuts.pool_bytes);
    }

    pub fn scene(&self) -> Option<&PackedScene> {
        self.scene.as_ref().or(self.trimmed.as_ref())
    }

    // Sets the host's display transform for display and render_to, or clears it with None.
    pub fn set_host_view(&mut self, lut: Option<&HostLut>) -> Result<(), Error> {
        self.display.set_host(&self.gpu, lut)
    }

    // Chooses whether display and render_to draw the composite through the host's display transform while one is set.
    // The sensor response image then rolls highlights off as View::rolloff does, and the composite without a host transform draws as the view says.
    pub fn set_display_host(&mut self, on: bool) {
        self.display.use_host = on;
    }

    // Sets the frame number of the sensor noise and grain of the scene the engine holds, without a new scene.
    // The flicker gains of the scene stay those of the frame it was packed for.
    pub fn set_frame(&mut self, frame: u32) {
        if let Some(scene) = self.scene.as_mut().or(self.trimmed.as_mut()) {
            scene.frame = frame;
        }
    }

    fn view_exposure(&self, view: &View) -> f64 {
        view.exposure.unwrap_or_else(|| self.scene.as_ref().map_or(0.0, |s| s.render.exposure))
    }

    fn plate_view_gain(&self) -> f32 {
        if self.view.layer_gains.plate_on {
            self.view.layer_gains.plate_gain
        } else {
            0.0
        }
    }

    // Layer gains of the sensor response for the display and readback: the plate at its view gain, the primary and ghost layers at their view gains times 2^exposure.
    fn response_gains(&self, exposure: f64) -> Gains {
        let e = 2f64.powf(exposure) as f32;
        let g = self.view.layer_gains;
        Gains { plate: self.plate_view_gain(), primary: g.primary * e, ghost: g.ghost * e }
    }

    // Encodes one frame: the trace ranges, the layer clears, and every stage in STAGE_ORDER; returns the number of trace chunks.
    // Each stage is submitted as a part of the frame once it is encoded (Gpu::part), and a canceled frame (Progress::canceled) stops at the end of the stage or trace part it is in with the CANCELED error.
    // The plate effects and the flare stages draw into the reduced textures where the scene has them (render.plateEffectsOutput, render.flareOutput), which are upsampled into the layers after the lens blur and after the edge scatter.
    fn encode_layers(&mut self, encoder: &mut wgpu::CommandEncoder, o: &Encode) -> Result<u32, Error> {
        // A drawn frame and an export without per ghost textures keep their layers for the next frame; an export also keeps its snapshot textures, which stay in the export textures until they are released (release_exports) or made again (export_texture).
        let snapshots = o.exports.filter(|e| o.mode == Mode::Export && !e.only && e.per_ghost.is_empty()).map(Exports::snapshots);
        let cacheable = o.capture.is_none()
            && match o.mode {
                Mode::Frame => o.exports.is_none(),
                Mode::Export => snapshots.is_some(),
                _ => false,
            };
        let key = (o.isolate.map(str::to_string), o.radiance_cap, snapshots);
        // The layers the cache holds serve this frame when they were drawn with its view and its snapshots, and when the copies hold them where a finishing stage changed them in place.
        let c = &self.layer_cache;
        let reusable = cacheable && c.key == key && (!c.changed || c.copies.is_some());
        if reusable && c.valid() {
            return self.encode_finishing(encoder, o);
        }
        // The groups whose layers are kept; every other group draws its layers again.
        let mut fresh = if reusable { c.fresh } else { [false; GROUPS] };
        // An export in relensed mode draws the plate effects into the primary layer, so the plate group and the primary stage are kept or drawn together.
        if o.mode == Mode::Export && self.scene.as_ref().is_some_and(|s| s.relensed()) {
            let both = fresh[PLATE_GROUP] && fresh[PRIMARY_GROUP];
            fresh[PLATE_GROUP] = both;
            fresh[PRIMARY_GROUP] = both;
        }
        let partial = fresh.iter().any(|f| *f);
        // A kept group's layers go back from the copies where a finishing stage changed them in place.
        if partial && c.changed {
            let (copies, layers) = (c.copies.as_ref().expect("reusable"), self.layers.as_ref().expect("layers sized"));
            let kept = [
                (fresh[PLATE_GROUP], &copies.plate, &layers.plate),
                (fresh[PRIMARY_GROUP], &copies.primary, &layers.primary),
                (fresh[GHOST_GROUP], &copies.ghosts, &layers.ghosts),
                (fresh[PATTERN_GROUP], &copies.patterns, &layers.patterns),
            ];
            for (_, src, dst) in kept.iter().filter(|(on, _, _)| *on) {
                copy(encoder, src, dst);
            }
        }
        // The layers are drawn again from here; until the flare group is encoded they hold no frame the cache could serve, even if this frame is canceled.
        self.layer_cache.invalidate();
        self.layer_cache.changed = false;
        let scene = self.scene.as_ref().expect("scene set");
        let layers = self.layers.as_ref().expect("layers sized");
        let gpu = &self.gpu;
        let filter = scene.output_filter().expect("set_scene checks the filter");
        let only = o.exports.is_some_and(|e| e.only);
        let cap = o.capture;
        let own = |id: &str| o.exports.and_then(|e| e.per_ghost.iter().find(|(g, _)| g == id).map(|(_, t)| t.clone()));
        let relensed = match (scene.relensed(), o.mode) {
            (false, _) => None,
            (true, Mode::Export) => Some(Relensed::Primary),
            (true, _) => Some(Relensed::Plate),
        };
        // The layers as the trace and the flare stages draw them: the ghost and pattern layers at their drawn size.
        let flare = Layers {
            primary: layers.primary.clone(),
            ghosts: self.reduced.ghosts.clone().unwrap_or_else(|| layers.ghosts.clone()),
            plate: layers.plate.clone(),
            patterns: self.reduced.patterns.clone().unwrap_or_else(|| layers.patterns.clone()),
        };
        // The layers as the plate effects draw them: the layer that takes the plate effects (the primary layer for an export in relensed mode, else the plate layer) at their drawn size.
        let effects_in_primary = relensed == Some(Relensed::Primary);
        let reduced_plate = self.reduced.plate.clone().filter(|_| !effects_in_primary);
        let reduced_primary = self.reduced.primary.clone().filter(|_| effects_in_primary);
        let effects = Layers {
            primary: reduced_primary.clone().unwrap_or_else(|| layers.primary.clone()),
            ghosts: flare.ghosts.clone(),
            plate: reduced_plate.clone().unwrap_or_else(|| layers.plate.clone()),
            patterns: flare.patterns.clone(),
        };
        let reduced_ghosts = self.reduced.ghosts.is_some();
        let reduced_patterns = self.reduced.patterns.is_some();

        // The radiance cap is resolved per path, so a path's ranges clear the scratch before the first and resolve after the last; a ghost with its own export texture resolves into it.
        // A path's kept meshes are one range per grid size span, its culled meshes one at the coarse grid size.
        let mut ranges = Vec::new();
        let g = scene.grid.grid_size;
        let cg = scene.grid.culled_grid_size;
        if scene.meshes.primary > 0 && o.isolate.is_none() && !only && cap.is_none_or(|c| c.primary) {
            ranges.push(Range {
                stage: TraceStage::Primary,
                target: layers.primary.clone(),
                start: 0,
                end: scene.meshes.primary,
                grid_size: g,
                clears: true,
                resolves: true,
            });
        }
        let ghost = |target: wgpu::Texture, start: u32, end: u32, grid_size: u32, clears: bool, resolves: bool| Range {
            stage: TraceStage::Ghosts,
            target,
            start,
            end,
            grid_size,
            clears,
            resolves,
        };
        let kept = |r: &lensed_pack::scene::MeshRange, target: wgpu::Texture| -> Vec<Range> {
            // A dump from before the spans has one run at the rig grid size.
            let spans = if r.spans.is_empty() && r.end > r.start { vec![[r.start, r.end, g]] } else { r.spans.clone() };
            let n = spans.len();
            spans.iter().enumerate().map(|(i, q)| ghost(target.clone(), q[0], q[1], q[2], i == 0, i + 1 == n)).collect()
        };
        let culled = |r: &lensed_pack::scene::MeshRange, target: wgpu::Texture| ghost(target, r.coarse_start, r.coarse_end, cg, true, true);
        // In an export with a barrel texture the wall paths draw into it, so the ghost layer's snapshot holds the reflection ghosts alone.
        let barrel = o.exports.and_then(|e| e.barrel.as_ref()).filter(|_| !only);
        let layer_of = |id: &str| match barrel {
            Some(t) if crate::scene::is_wall_ghost_id(id) => t.clone(),
            _ => flare.ghosts.clone(),
        };
        if cap.is_some_and(|c| !c.ghost) {
            // A capture without the ghost stage draws no ghost path.
        } else if let Some(id) = o.isolate {
            if let Some(r) = scene.meshes.ranges.iter().find(|r| r.id == id) {
                ranges.extend(kept(r, flare.ghosts.clone()));
                if r.coarse_end > r.coarse_start {
                    ranges.push(culled(r, flare.ghosts.clone()));
                }
            }
        } else {
            let per_ghost = o.exports.is_some_and(|e| !e.per_ghost.is_empty());
            for r in &scene.meshes.ranges {
                let t = own(&r.id);
                if t.is_none() && only {
                    continue;
                }
                ranges.extend(kept(r, t.clone().unwrap_or_else(|| layer_of(&r.id))));
                // A ghost with its own texture takes its coarse meshes with it; the others share one coarse range below.
                if let Some(t) = t {
                    if r.coarse_end > r.coarse_start {
                        ranges.push(culled(r, t));
                    }
                }
            }
            let coarse = scene.meshes.coarse;
            if !only && coarse[1] > coarse[0] {
                if !per_ghost && barrel.is_none() {
                    ranges.push(ghost(flare.ghosts.clone(), coarse[0], coarse[1], cg, true, true));
                } else {
                    for r in scene.meshes.ranges.iter().filter(|r| own(&r.id).is_none() && r.coarse_end > r.coarse_start) {
                        ranges.push(culled(r, layer_of(&r.id)));
                    }
                }
            }
        }
        // A trace whose tables and chunk buffers an idle trim released takes the scene again.
        if self.trace.stale() {
            self.trace.set_scene(gpu, scene, &self.plate.texture);
        }
        let span = profile::span("readLayers.encode.prepare");
        // A kept trace prepares no chunks, so the record of the meshes the last trace drew stays as that trace left it.
        let last_chunks = self.last_chunks;
        // The ranges of a kept trace stage are not drawn.
        ranges.retain(|r| match r.stage {
            TraceStage::Primary => !fresh[PRIMARY_GROUP],
            TraceStage::Ghosts => !fresh[GHOST_GROUP],
        });
        let chunks = (!(fresh[PRIMARY_GROUP] && fresh[GHOST_GROUP])).then(|| self.trace.prepare(gpu, &ranges));
        span.end();
        let timer = self.timer.as_ref();
        let mark = |encoder: &mut wgpu::CommandEncoder, name: &'static str| {
            if let Some(t) = timer {
                t.mark(encoder, name);
            }
        };

        // The layers differ in size, so each is cleared in its own pass.
        // A reduced texture is cleared with the layer it is upsampled into.
        let mut cleared: Vec<&wgpu::Texture> = Vec::new();
        if only {
            cleared.extend(o.exports.unwrap().per_ghost.iter().map(|(_, t)| t));
        } else if let Some(c) = cap {
            cleared.extend(
                [
                    (c.primary, Some(&layers.primary)),
                    (c.plate, Some(&layers.plate)),
                    (c.ghost, Some(&layers.ghosts)),
                    (c.primary, reduced_primary.as_ref()),
                    (c.plate, reduced_plate.as_ref()),
                    (c.ghost && reduced_ghosts, Some(&flare.ghosts)),
                ]
                .into_iter()
                .filter(|(on, _)| *on)
                .filter_map(|(_, t)| t),
            );
        } else if partial {
            // A drawn frame clears the layers of the groups it draws again.
            if !fresh[PLATE_GROUP] {
                cleared.push(&layers.plate);
                cleared.extend([reduced_primary.as_ref(), reduced_plate.as_ref()].into_iter().flatten());
            }
            if !fresh[PRIMARY_GROUP] {
                cleared.push(&layers.primary);
            }
            if !fresh[GHOST_GROUP] {
                cleared.push(&layers.ghosts);
                cleared.extend([(reduced_ghosts, &flare.ghosts)].into_iter().filter(|(on, _)| *on).map(|(_, t)| t));
            }
            if !fresh[PATTERN_GROUP] {
                cleared.push(&layers.patterns);
                cleared.extend([(reduced_patterns, &flare.patterns)].into_iter().filter(|(on, _)| *on).map(|(_, t)| t));
            }
            // An export clears the snapshot textures of the groups it draws again; those of a kept group hold what the export before drew.
            if let Some(ex) = o.exports {
                let snapshots = [
                    (PLATE_GROUP, ex.plate.as_ref()),
                    (PRIMARY_GROUP, ex.primary.as_ref()),
                    (GHOST_GROUP, ex.ghosts.as_ref()),
                    (GHOST_GROUP, ex.barrel.as_ref()),
                    (PATTERN_GROUP, ex.starburst.as_ref()),
                    (PATTERN_GROUP, ex.glare.as_ref()),
                    (PATTERN_GROUP, ex.contamination.as_ref()),
                    (PATTERN_GROUP, ex.edge_scatter.as_ref()),
                ];
                cleared.extend(snapshots.into_iter().filter(|(g, _)| !fresh[*g]).filter_map(|(_, t)| t));
            }
        } else {
            cleared.extend([&layers.primary, &layers.plate, &layers.ghosts, &layers.patterns]);
            cleared.extend([reduced_primary.as_ref(), reduced_plate.as_ref()].into_iter().flatten());
            cleared.extend([(reduced_ghosts, &flare.ghosts), (reduced_patterns, &flare.patterns)].into_iter().filter(|(on, _)| *on).map(|(_, t)| t));
            if let Some(ex) = o.exports {
                cleared.extend(ex.per_ghost.iter().map(|(_, t)| t));
                cleared.extend(
                    [ex.barrel.as_ref(), ex.starburst.as_ref(), ex.glare.as_ref(), ex.contamination.as_ref(), ex.edge_scatter.as_ref()].into_iter().flatten(),
                );
            }
        }
        for t in cleared {
            clear(encoder, t);
        }
        mark(encoder, "clear");

        let mut ctx = FrameCtx {
            mode: o.mode,
            scene,
            exports: o.exports,
            capture: cap,
            isolate: o.isolate,
            // The stages after the trace run for a drawn frame and a full export, not for a capture or a per ghost export pass.
            post: !only && cap.is_none(),
            plate_loaded: self.plate.loaded(),
            plate_drawn: PlateDrawn::default(),
            relensed,
            draws_primary: scene.draws_primary(),
            frame: o.frame,
            gains: o.gains,
            layers: &effects,
            layer_size: scene.layer_size(),
            ghost_layer_size: scene.ghost_layer_size(),
            ghost_pre_scale: gpu.ghost_pre_scale,
        };
        let progress = &self.progress;
        let stage_runs = &mut self.stage_runs;
        let layer_cache = &mut self.layer_cache;
        let cache_on = self.cuts.cache;
        for (index, stage) in STAGE_ORDER.into_iter().enumerate() {
            // A stage of a kept group draws nothing; the lens blur's place still hands the flare layers to the stages after it, and the edge scatter's the layers to the finishing stages.
            if stage_group(stage).is_some_and(|g| fresh[g]) {
                match stage {
                    Stage::LensBlur => ctx.layers = &flare,
                    Stage::EdgeScatter => {}
                    _ => continue,
                }
            }
            let kept = stage_group(stage).is_some_and(|g| fresh[g]);
            if !kept {
                stage_runs[index] += 1;
            }
            // A trace stage plans one part per submission it makes; the other stages plan none.
            let planned = match stage {
                Stage::Primary => chunks.as_ref().map_or(0, |c| c.parts(TraceStage::Primary)),
                Stage::Ghosts => chunks.as_ref().map_or(0, |c| c.parts(TraceStage::Ghosts)),
                _ => 0,
            };
            if !kept {
                progress.stage(stage.id(), planned);
            }
            match stage {
                Stage::LensBlur if kept => {}
                Stage::Plate => self.plate.encode(gpu, encoder, &mut ctx),
                Stage::DepthOfField => self.depth_of_field.encode(gpu, encoder, &mut ctx, &self.helpers),
                Stage::LensBlur => {
                    self.lens_blur.encode(gpu, encoder, &ctx);
                    // The plate effects drawn at a reduced size are upsampled into their layer, before any direct path disk is added to it.
                    if let Some(t) = reduced_plate.as_ref().filter(|_| ctx.plate_drawn.plate) {
                        self.resampler.encode(gpu, encoder, t, &layers.plate, filter);
                    }
                    if let Some(t) = reduced_primary.as_ref().filter(|_| ctx.plate_drawn.primary) {
                        self.resampler.encode(gpu, encoder, t, &layers.primary, filter);
                    }
                    // For an export the plate layer is final here, so the export's plate layer is copied.
                    if let Some(t) = ctx.exports.and_then(|e| e.plate.as_ref()) {
                        if ctx.plate_loaded || (crate::stages::depth_of_field::active(scene) && relensed != Some(Relensed::Primary)) {
                            copy(encoder, &layers.plate, t);
                        }
                    }
                    ctx.layers = &flare;
                }
                Stage::Primary => {
                    self.trace.encode(gpu, encoder, &ranges, chunks.as_ref().expect("a drawn trace prepares its chunks"), TraceStage::Primary, o.radiance_cap, timer, progress)?;
                    // The wave images take the place of the direct path's meshes (lensed_pack::stages::wave).
                    self.wave.encode(encoder, &ctx);
                    if let Some(t) = ctx.exports.and_then(|e| e.primary.as_ref()) {
                        copy(encoder, &layers.primary, t);
                    }
                }
                Stage::Ghosts => {
                    self.trace.encode(gpu, encoder, &ranges, chunks.as_ref().expect("a drawn trace prepares its chunks"), TraceStage::Ghosts, o.radiance_cap, timer, progress)?;
                    if let Some(ex) = ctx.exports.filter(|e| !e.only) {
                        // A wall path asked for on its own joins the barrel texture, every other ghost the ghost layer.
                        for (id, t) in &ex.per_ghost {
                            let dst = ex.barrel.as_ref().filter(|_| crate::scene::is_wall_ghost_id(id)).unwrap_or(&flare.ghosts);
                            self.helpers.accumulate(gpu, encoder, t, dst);
                        }
                        if let Some(t) = ex.ghosts.as_ref() {
                            copy(encoder, &flare.ghosts, t);
                        }
                        // The ghost layer then takes the wall paths, so the beauty frame and the later stages see every path.
                        if let Some(t) = ex.barrel.as_ref() {
                            self.helpers.accumulate(gpu, encoder, t, &flare.ghosts);
                        }
                    }
                }
                Stage::Starburst => self.starburst.encode(gpu, encoder, &ctx, &self.helpers),
                Stage::Glare => self.glare.encode(gpu, encoder, &ctx, &self.helpers),
                Stage::Dust => self.dust.encode(gpu, encoder, &ctx),
                Stage::EdgeScatter => {
                    if !kept {
                        self.edge_scatter.encode(gpu, encoder, &ctx);
                    }
                    // The flare layers drawn at a reduced size are upsampled into the layers the composite and the sensor stages read, and each export texture into its output size twin; a kept group's layer holds its upsampled layer already.
                    if reduced_ghosts && !only && cap.is_none_or(|c| c.ghost) && !fresh[GHOST_GROUP] {
                        self.resampler.encode(gpu, encoder, &flare.ghosts, &layers.ghosts, filter);
                    }
                    if reduced_patterns && !only && cap.is_none() && !kept {
                        self.resampler.encode(gpu, encoder, &flare.patterns, &layers.patterns, filter);
                    }
                    for (drawn, out) in o.exports.map_or(&[][..], |e| &e.upsample[..]) {
                        self.resampler.encode(gpu, encoder, drawn, out, filter);
                    }
                    ctx.layers = layers;
                    // The layers are final up to the finishing stages: a drawn frame keeps them for the next frame of the same scene and view, copied when a finishing stage changes them in place and the cuts keep the cache.
                    if cacheable {
                        let copy_needed = finishing_changes_layers(scene);
                        layer_cache.fresh = [!copy_needed || cache_on; GROUPS];
                        layer_cache.key = key.clone();
                        if copy_needed && cache_on {
                            let fits = layer_cache.copies.as_ref().is_some_and(|c| c.primary.size() == layers.primary.size() && c.ghosts.size() == layers.ghosts.size() && c.patterns.size() == layers.patterns.size());
                            if !fits {
                                if let Some(old) = layer_cache.copies.take() {
                                    gpu.retire(&[old.primary, old.ghosts, old.plate, old.patterns][..]);
                                }
                                let usage = wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
                                let t = |label: &str, src: &wgpu::Texture| gpu.texture(label, [src.width(), src.height()], src.format(), usage);
                                layer_cache.copies = Some(Layers {
                                    primary: t("cachedPrimary", &layers.primary),
                                    ghosts: t("cachedGhosts", &layers.ghosts),
                                    plate: t("cachedPlate", &layers.plate),
                                    patterns: t("cachedPatterns", &layers.patterns),
                                });
                            }
                            let c = layer_cache.copies.as_ref().expect("copies made above");
                            for (src, dst) in [(&layers.primary, &c.primary), (&layers.ghosts, &c.ghosts), (&layers.plate, &c.plate), (&layers.patterns, &c.patterns)] {
                                copy(encoder, src, dst);
                            }
                        }
                    }
                }
                Stage::SensorStage => {
                    layer_cache.changed |= cacheable && finishing_changes_layers(scene);
                    self.sensor_stage.encode(gpu, encoder, &ctx, &self.helpers);
                    // Display "map" writes the gain map over the primary layer after the sensor stage.
                    self.sensor_dust.encode_map(gpu, encoder, &ctx);
                }
                Stage::SensorDust => {
                    layer_cache.changed |= cacheable && finishing_changes_layers(scene);
                    self.sensor_dust.encode(gpu, encoder, &ctx);
                }
                Stage::Response => self.response.encode(gpu, encoder, &ctx),
            }
            if kept && stage != Stage::EdgeScatter {
                continue;
            }
            mark(encoder, stage.id());
            // A stage's work is a part of its own; the timer's queries stay in one encoder, so a profiled frame is not cut.
            if timer.is_none() {
                gpu.part(encoder)?;
            }
            if progress.canceled() {
                return Err(Error::new(progress::CANCELED));
            }
            // The layers in place now hold the sensor dust and the sensor stage of this scene on the layers the cache holds.
            if stage == Stage::SensorStage && cacheable {
                layer_cache.finished = layer_cache.valid();
            }
        }
        // Every stage is encoded; what is left is the frame's last submission and the GPU finishing the work submitted.
        progress.phase(progress::FINISHING, "");
        // Every scratch texture is back in the pool, which keeps its free textures up to the cap of the cuts.
        gpu.trim_scratch(self.cuts.pool_bytes);
        Ok(chunks.map_or(last_chunks, |c| c.len() as u32))
    }

    // Encodes a frame whose layers before the finishing stages are in the layer cache: the copies (when a finishing stage changed the layers in place) go back into the layers, and only the sensor dust, the sensor stage, and the sensor response run.
    // When the layers in place hold the sensor dust and the sensor stage of the scene set now already (LayerCache::finished), the response runs alone.
    fn encode_finishing(&mut self, encoder: &mut wgpu::CommandEncoder, o: &Encode) -> Result<u32, Error> {
        let scene = self.scene.as_ref().expect("scene set");
        let layers = self.layers.as_ref().expect("layers sized");
        let gpu = &self.gpu;
        let finished = self.layer_cache.finished;
        if !finished {
            if let Some(c) = self.layer_cache.copies.as_ref().filter(|_| self.layer_cache.changed) {
                for (src, dst) in [(&c.primary, &layers.primary), (&c.ghosts, &layers.ghosts), (&c.plate, &layers.plate), (&c.patterns, &layers.patterns)] {
                    copy(encoder, src, dst);
                }
            }
            self.layer_cache.changed = false;
        }
        // As in encode_layers: an export in relensed mode holds the relensed plate in the primary layer.
        let relensed = scene.relensed().then_some(if o.mode == Mode::Export { Relensed::Primary } else { Relensed::Plate });
        let ctx = FrameCtx {
            mode: o.mode,
            scene,
            exports: None,
            capture: None,
            isolate: o.isolate,
            post: true,
            plate_loaded: self.plate.loaded(),
            plate_drawn: PlateDrawn::default(),
            relensed,
            draws_primary: scene.draws_primary(),
            frame: o.frame,
            gains: o.gains,
            layers,
            layer_size: scene.layer_size(),
            ghost_layer_size: scene.ghost_layer_size(),
            ghost_pre_scale: gpu.ghost_pre_scale,
        };
        let progress = &self.progress;
        for (index, stage) in STAGE_ORDER.into_iter().enumerate() {
            match stage {
                Stage::SensorStage | Stage::SensorDust if finished => continue,
                Stage::SensorStage => {
                    progress.stage(stage.id(), 0);
                    self.layer_cache.changed |= finishing_changes_layers(scene);
                    self.sensor_stage.encode(gpu, encoder, &ctx, &self.helpers);
                    self.sensor_dust.encode_map(gpu, encoder, &ctx);
                }
                Stage::SensorDust => {
                    progress.stage(stage.id(), 0);
                    self.layer_cache.changed |= finishing_changes_layers(scene);
                    self.sensor_dust.encode(gpu, encoder, &ctx);
                }
                Stage::Response => {
                    progress.stage(stage.id(), 0);
                    self.response.encode(gpu, encoder, &ctx);
                }
                _ => continue,
            }
            self.stage_runs[index] += 1;
            if let Some(t) = &self.timer {
                t.mark(encoder, stage.id());
            }
            gpu.part(encoder)?;
            if progress.canceled() {
                return Err(Error::new(progress::CANCELED));
            }
            if stage == Stage::SensorStage {
                self.layer_cache.finished = true;
            }
        }
        progress.phase(progress::FINISHING, "");
        gpu.trim_scratch(self.cuts.pool_bytes);
        Ok(self.last_chunks)
    }

    // The times each stage was encoded since the engine was made, in STAGE_ORDER, by stage id.
    pub fn stage_runs(&self) -> Vec<(&'static str, u64)> {
        STAGE_ORDER.iter().zip(self.stage_runs).map(|(s, n)| (s.id(), n)).collect()
    }

    // True when the next drawn frame of the scene and view set now takes its layers before the finishing stages from the layer cache.
    pub fn layers_cached(&self) -> bool {
        self.layer_cache.valid()
    }

    // Releases the layer cache's copies; a frame then draws every stage again when a finishing stage changes the layers in place.
    fn release_layer_cache(&mut self) {
        if let Some(c) = self.layer_cache.copies.take() {
            self.gpu.retire(&[c.primary, c.ghosts, c.plate, c.patterns][..]);
            // Without the copies, layers a finishing stage changed in place hold no frame the cache could serve.
            if self.layer_cache.changed {
                self.layer_cache.invalidate();
            }
        }
    }

    // The flare tint of the scene (render.flareTint), the last words of CompositeParams in kernels/composite.wgsl.
    fn flare_tint(&self) -> [f32; 3] {
        self.scene.as_ref().map_or([1.0; 3], |s| s.render.flare_tint.map(|c| c as f32))
    }

    // Composites the primary, ghost, pattern, and plate layers into the readback texture as linear RGB (kernels/composite.wgsl fsLinear); the ghost gain also scales the pattern layer, and the flare tint the ghost and pattern layers.
    // The readback texture is made by the first composite that needs it, at the sensor size, and released by an idle trim (Trim).
    fn encode_composite(&mut self, encoder: &mut wgpu::CommandEncoder, primary_gain: f32, ghost_gain: f32, plate_gain: f32) {
        if self.readback.is_none() {
            let size = self.scene.as_ref().expect("scene set").layer_size();
            self.readback = Some(self.gpu.texture(
                "readback",
                size,
                READBACK_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
            ));
        }
        let layers = self.layers.as_ref().unwrap();
        let t = self.flare_tint();
        let params = [primary_gain, plate_gain, 1.0, 1.0, 1.0, 1.0 / self.gpu.ghost_pre_scale, ghost_gain, 0.0, t[0], t[1], t[2], 0.0];
        self.gpu.write(&self.composite.params, 0, bytemuck::cast_slice(&params));
        let v = crate::gpu::view;
        let group = self.gpu.bind_group(
            "composite",
            &self.composite.layout,
            &[
                bind::buffer(0, &self.composite.params),
                bind::view(1, &v(&layers.primary)),
                bind::view(2, &v(&layers.ghosts)),
                bind::view(3, &v(&layers.plate)),
                bind::view(4, &v(&layers.patterns)),
            ],
        );
        let target = self.readback.as_ref().unwrap();
        clear(encoder, target);
        full(encoder, target, &self.composite.linear, &group);
    }

    // Draws the layers of the scene with the view's settings; the view's gains are kept for readback.
    pub fn render(&mut self, view: &View) -> Result<(), Error> {
        self.restore()?;
        if self.scene.is_none() {
            return Err(Error::new("render: no scene set"));
        }
        self.view = view.clone();
        let exposure = self.view_exposure(view);
        let frame = self.scene.as_ref().unwrap().frame;
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let o = Encode {
            mode: Mode::Frame,
            exports: None,
            capture: None,
            isolate: view.isolate.as_deref(),
            frame,
            gains: self.response_gains(exposure),
            radiance_cap: view.radiance_cap,
        };
        self.last_chunks = self.encode_layers(&mut encoder, &o)?;
        self.gpu.submit([encoder.finish()]);
        Ok(())
    }

    // Keeps the view's gains, isolate, and radiance cap for the readbacks that follow, without drawing.
    pub fn set_view(&mut self, view: &View) {
        self.view = view.clone();
    }

    // Draws the layers of the scene with the view's settings and returns the frame the browser engine draws to a canvas of `size` pixels: the composite at the view's exposure and gains (or the sensor response image), sRGB encoded into RGBA8, fit inside the canvas with a black border.
    // Only the RGBA8 frame is read back; the view's gains are kept for readback, as render keeps them.
    #[cfg(not(target_family = "wasm"))]
    pub fn display(&mut self, view: &View, size: [u32; 2]) -> Result<DisplayFrame, Error> {
        pollster::block_on(self.display_async(view, size))
    }

    // As display, awaiting the read back.
    pub async fn display_async(&mut self, view: &View, size: [u32; 2]) -> Result<DisplayFrame, Error> {
        self.restore()?;
        if self.scene.is_none() {
            return Err(Error::new("display: no scene set"));
        }
        if size[0] == 0 || size[1] == 0 {
            return Err(Error::new("display: the size must be at least 1 by 1"));
        }
        let target = self.display.target(&self.gpu, size);
        let span = profile::span("display.encode");
        let mut encoder = self.encode_display(view, &target)?;
        span.end();
        // While profiling, the stage times of the frame are read with it.
        if let Some(t) = &self.timer {
            t.mark(&mut encoder, "canvas");
            t.resolve(&mut encoder);
        }
        let span = profile::span("display.read");
        let frame = self.display.read(&self.gpu, encoder).await?;
        span.end();
        if let Some(t) = &self.timer {
            t.finish(&self.gpu).await?;
        }
        let span = profile::span("display.learn");
        self.trace.learn(&self.gpu).await;
        span.end();
        Ok(frame)
    }

    // Draws the layers of the scene with the view's settings and composites them into `target` as display composites its frame, with no read back.
    // `target` is the current texture of a canvas surface; the view's gains are kept for readback, as render keeps them.
    pub fn render_to(&mut self, view: &View, target: &wgpu::Texture) -> Result<(), Error> {
        self.restore()?;
        if self.scene.is_none() {
            return Err(Error::new("render: no scene set"));
        }
        let encoder = self.encode_display(view, target)?;
        self.gpu.submit([encoder.finish()]);
        Ok(())
    }

    // Encodes one frame and its display composite (or the sensor response image) into `target`, fit inside it with a black border.
    fn encode_display(&mut self, view: &View, target: &wgpu::Texture) -> Result<wgpu::CommandEncoder, Error> {
        let frame = self.scene.as_ref().expect("scene set").frame;
        self.view = view.clone();
        let exposure = self.view_exposure(view);
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if let Some(t) = &self.timer {
            t.start(&mut encoder);
        }
        let o = Encode {
            mode: Mode::Frame,
            exports: None,
            capture: None,
            isolate: view.isolate.as_deref(),
            frame,
            gains: self.response_gains(exposure),
            radiance_cap: view.radiance_cap,
        };
        self.last_chunks = self.encode_layers(&mut encoder, &o)?;
        self.encode_canvas(&mut encoder, view, target);
        Ok(encoder)
    }

    // Encodes the display composite of the layers as they are (or the sensor response image of the last frame) into `target`, fit inside it with a black border.
    fn encode_canvas(&mut self, encoder: &mut wgpu::CommandEncoder, view: &View, target: &wgpu::Texture) {
        let scene = self.scene.as_ref().expect("scene set");
        let size = [target.width(), target.height()];
        let fit = display_fit(scene.layer_size(), size);
        let exposure = self.view_exposure(view);
        if let Some(out) = self.response.outputs() {
            // The response image was summed with the view's gains and exposure, so it is drawn at gain 1.
            let image = out.image.clone();
            self.display.encode_response(&self.gpu, encoder, &image, 1.0, view.rolloff || self.display.use_host, fit, target);
        } else {
            let layers = self.layers.as_ref().expect("layers sized");
            let e = 2f64.powf(exposure) as f32;
            let g = self.view.layer_gains;
            let t = self.flare_tint();
            let rolloff = view.rolloff && !self.display.draws_host();
            let params = [
                g.primary * e,
                self.plate_view_gain(),
                fit[0],
                fit[1],
                1.0,
                1.0 / self.gpu.ghost_pre_scale,
                g.ghost * e,
                if rolloff { 1.0 } else { 0.0 },
                t[0],
                t[1],
                t[2],
                0.0,
            ];
            self.display.encode_composite(
                &self.gpu,
                encoder,
                &self.composite.layout,
                [&layers.primary, &layers.ghosts, &layers.plate, &layers.patterns],
                params,
                target,
            );
        }
    }

    // The render pipelines the copy pass of the playback cache has made, one per target format; 0 before the first capture or present.
    pub fn playback_pipelines(&self) -> usize {
        self.playback.as_ref().map_or(0, Playback::pipeline_count)
    }

    // The copy pass of the playback cache, made on first use from kernels/playback.wgsl.
    fn playback(&mut self) -> Result<(), Error> {
        if self.playback.is_none() {
            let code = self.kernels.find("playback.wgsl").ok_or_else(|| Error::new("playback cache: the kernels folder has no playback.wgsl"))?;
            self.playback = Some(Playback::new(&self.gpu, code));
        }
        Ok(())
    }

    // Draws the stages named in `wanted` of the scene into the slots of a playback cache entry: a stage without a slot is skipped.
    // The primary, ghost, and plate layers are traced and copied into their slots times the slot's scale; the plate slot is cleared when no plate is loaded.
    // Each post layer (starburst, glare, contamination, edgeScatter) is drawn into a pattern size texture from its section of `post`, the tables of the rig with that section enabled at gain 1 (lensed_pack::pack::capture_stages), or from the scene's own section where `post` has none, and copied into its slot.
    // The emitters carry the flicker gain of the frame the scene was packed for.
    pub fn capture(&mut self, slots: &CacheSlots, wanted: &[&str], post: &lensed_pack::scene::Stages) -> Result<Captured, Error> {
        self.restore()?;
        let Some(scene) = self.scene.as_ref() else { return Err(Error::new("capture: no scene set")) };
        let (frame, pattern, exposure) = (scene.frame, scene.pattern_layer_size(), scene.render.exposure);
        let (drawn, filter) = (scene.pattern_drawn_size(), scene.output_filter()?);
        let dof = crate::stages::depth_of_field::active(scene);
        self.playback()?;
        let has = |name: &str| wanted.contains(&name) && slots.get(name).is_some();
        let cap = Capture { primary: has("primary"), ghost: has("ghosts"), plate: has("plate") };
        // The depth of field stage draws the plate layer without a plate.
        let plate_loaded = self.plate.loaded() || dof;
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.playback.as_mut().expect("playback").begin();
        if cap.primary || cap.ghost || cap.plate {
            let o = Encode { mode: Mode::Capture, exports: None, capture: Some(cap), isolate: None, frame, gains: Gains::UNIT, radiance_cap: true };
            self.last_chunks = self.encode_layers(&mut encoder, &o)?;
            let layers = self.layers.as_ref().expect("layers sized");
            let copies = [
                (cap.plate, "plate", plate_loaded.then_some(&layers.plate)),
                (cap.primary, "primary", Some(&layers.primary)),
                (cap.ghost, "ghosts", Some(&layers.ghosts)),
            ];
            for (on, name, src) in copies {
                if let Some(slot) = slots.get(name).filter(|_| on) {
                    self.playback.as_mut().expect("playback").blit(&self.gpu, &mut encoder, src, &slot.texture, slot.scale, true)?;
                }
            }
        }
        for name in POST_LAYERS {
            if !has(name) {
                continue;
            }
            let slot = slots.get(name).expect("slot").clone();
            // The post layer is drawn at the pattern layer's drawn size and upsampled to its size (render.flareOutput).
            let scratch = self.export_texture(&format!("cache {name}"), drawn);
            clear(&mut encoder, &scratch);
            let gpu = &self.gpu;
            match name {
                // Each state made for the capture is retired, so the submit below releases what it uploaded.
                "starburst" => {
                    let state = self.starburst.state(gpu, post.starburst.as_ref());
                    self.starburst.draw_state(&mut encoder, &scratch, state.as_ref());
                    self.starburst.retire_state(gpu, state);
                }
                "glare" => {
                    let state = Glare::state(gpu, post.glare.as_ref());
                    self.glare.draw_state(gpu, &mut encoder, &scratch, state.as_ref());
                    if let Some(st) = state {
                        st.retire(gpu);
                    }
                }
                "contamination" => {
                    let state = self.dust.lens_state(gpu, post.dust.as_ref());
                    self.dust.draw_lens(gpu, &mut encoder, &[Some(&scratch)], state.as_ref());
                    if let Some(st) = state {
                        st.retire(gpu);
                    }
                }
                _ => {
                    let state = EdgeScatter::state(gpu, post.edge_scatter.as_ref());
                    self.edge_scatter.draw_state(gpu, &mut encoder, &scratch, state.as_ref());
                    if let Some(st) = state {
                        st.retire(gpu);
                    }
                }
            }
            let out = if drawn == pattern {
                scratch
            } else {
                let out = self.export_texture(&format!("cache {name} output"), pattern);
                self.resampler.encode(&self.gpu, &mut encoder, &scratch, &out, filter);
                out
            };
            self.playback.as_mut().expect("playback").blit(&self.gpu, &mut encoder, Some(&out), &slot.texture, slot.scale, true)?;
        }
        self.gpu.submit([encoder.finish()]);
        Ok(Captured { plate: cap.plate && plate_loaded, exposure })
    }

    // Rebuilds the layers from the slots of a playback cache entry and composites them into `target` (the current texture of a canvas surface) when one is given.
    // The primary, ghost, and plate layers are the slots over their scale; the pattern layer is the sum of the post slots, each at its gain in `frame.gains`.
    // The sensor stage, the sensor dust, and the sensor response then run with the scene's rig, the entry's frame number, and the halation splats of `frame.sensor` when it is given, and the composite is drawn with the view.
    pub fn present(&mut self, view: &View, target: Option<&wgpu::Texture>, slots: &CacheSlots, frame: &PresentFrame) -> Result<(), Error> {
        self.restore()?;
        if self.scene.is_none() {
            return Err(Error::new("present: no scene set"));
        }
        // The entry's layers replace the layers the cache describes.
        self.layer_cache.invalidate();
        self.playback()?;
        self.view = view.clone();
        let scene = self.scene.as_ref().expect("scene set");
        let layers = self.layers.as_ref().expect("layers sized");
        let gpu = &self.gpu;
        let pb = self.playback.as_mut().expect("playback");
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        pb.begin();
        let inv = |slot: Option<&CacheSlot>| slot.map_or(0.0, |s| 1.0 / s.scale);
        fn texture(slot: Option<&CacheSlot>) -> Option<&wgpu::Texture> {
            slot.map(|s| &s.texture)
        }
        pb.blit(gpu, &mut encoder, texture(slots.get("primary")), &layers.primary, inv(slots.get("primary")), true)?;
        pb.blit(gpu, &mut encoder, texture(slots.get("ghosts")), &layers.ghosts, inv(slots.get("ghosts")), true)?;
        pb.blit(gpu, &mut encoder, None, &layers.patterns, 0.0, true)?;
        for (name, gain) in POST_LAYERS.into_iter().zip(frame.gains) {
            if let Some(slot) = slots.get(name) {
                pb.blit(gpu, &mut encoder, Some(&slot.texture), &layers.patterns, gain * inv(Some(slot)), false)?;
            }
        }
        let plate = slots.get("plate").filter(|_| frame.plate);
        pb.blit(gpu, &mut encoder, texture(plate), &layers.plate, inv(slots.get("plate")), true)?;
        // The sensor response sums the layers at the view gains and render.exposure.
        let e = 2f64.powf(scene.render.exposure) as f32;
        let g = view.layer_gains;
        let ctx = FrameCtx {
            mode: Mode::Present,
            scene,
            exports: None,
            capture: None,
            isolate: None,
            post: false,
            plate_loaded: plate.is_some(),
            plate_drawn: PlateDrawn::default(),
            relensed: (scene.render.primary_source == "relensed").then_some(Relensed::Plate),
            draws_primary: scene.draws_primary(),
            frame: frame.number,
            gains: Gains { plate: if g.plate_on { g.plate_gain } else { 0.0 }, primary: g.primary * e, ghost: g.ghost * e },
            layers,
            layer_size: scene.layer_size(),
            ghost_layer_size: scene.ghost_layer_size(),
            ghost_pre_scale: gpu.ghost_pre_scale,
        };
        let mut halation = self.sensor_stage.halation_state(gpu, frame.sensor);
        if frame.sensor.is_some() {
            self.sensor_stage.swap_halation(&mut halation);
        }
        self.sensor_dust.encode(gpu, &mut encoder, &ctx);
        self.sensor_stage.encode(gpu, &mut encoder, &ctx, &self.helpers);
        self.sensor_dust.encode_map(gpu, &mut encoder, &ctx);
        if frame.sensor.is_some() {
            self.sensor_stage.swap_halation(&mut halation);
        }
        self.response.encode(gpu, &mut encoder, &ctx);
        if let Some(target) = target {
            self.encode_canvas(&mut encoder, view, target);
        }
        self.gpu.submit([encoder.finish()]);
        self.gpu.trim_scratch(self.cuts.pool_bytes);
        // The halation splats of the entry's emitters were made for this present alone.
        if let Some(h) = halation.filter(|_| frame.sensor.is_some()) {
            h.release(&self.gpu);
        }
        Ok(())
    }

    // Blocks until the GPU has finished the submitted work.
    #[cfg(not(target_family = "wasm"))]
    pub fn wait(&self) -> Result<(), Error> {
        pollster::block_on(self.gpu.done())
    }

    // Resolves when the GPU has finished the submitted work.
    pub async fn done(&self) -> Result<(), Error> {
        self.gpu.done().await
    }

    // The composited linear frame at the sensor resolution: the plate, primary, ghost, and pattern layers summed at the view gains, with `exposure` stops on the primary, ghost, and pattern layers, or the sensor response image when a response section is on.
    #[cfg(not(target_family = "wasm"))]
    pub fn readback(&mut self, exposure: f64) -> Result<Image, Error> {
        pollster::block_on(self.readback_async(exposure))
    }

    // As readback, awaiting the read back.
    pub async fn readback_async(&mut self, exposure: f64) -> Result<Image, Error> {
        self.read_composite(exposure, true).await
    }

    // As readback_presented_async, blocking.
    #[cfg(not(target_family = "wasm"))]
    pub fn readback_presented(&mut self, exposure: f64) -> Result<Image, Error> {
        pollster::block_on(self.readback_presented_async(exposure))
    }

    // The composite readback reads, of the layers as the last render or present left them, without drawing them again; a check of present reads it.
    pub async fn readback_presented_async(&mut self, exposure: f64) -> Result<Image, Error> {
        self.read_composite(exposure, false).await
    }

    async fn read_composite(&mut self, exposure: f64, draw: bool) -> Result<Image, Error> {
        self.restore()?;
        let Some(scene) = self.scene.as_ref() else { return Err(Error::new("readback: no scene set")) };
        let frame = scene.frame;
        let view = self.view.clone();
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if draw {
            let o = Encode {
                mode: Mode::Frame,
                exports: None,
                capture: None,
                isolate: view.isolate.as_deref(),
                frame,
                gains: self.response_gains(exposure),
                radiance_cap: view.radiance_cap,
            };
            self.last_chunks = self.encode_layers(&mut encoder, &o)?;
        }
        let target = if let Some(out) = self.response.outputs() {
            out.image.clone()
        } else {
            let e = 2f64.powf(exposure) as f32;
            let g = self.view.layer_gains;
            self.encode_composite(&mut encoder, g.primary * e, g.ghost * e, self.plate_view_gain());
            self.readback.clone().unwrap()
        };
        let data = read_rgba32(&self.gpu, encoder, &target).await?;
        if draw {
            self.trace.learn(&self.gpu).await;
        }
        Ok(Image { width: target.width(), height: target.height(), data })
    }

    // The texture of export `name` the stages draw into at `drawn`, and the one read back at `size`: the same texture when the sizes agree, else an output size twin that the engine upsamples into after the flare stages (Exports::upsample).
    fn drawn_and_output(&mut self, ex: &mut Exports, name: &str, drawn: [u32; 2], size: [u32; 2]) -> (wgpu::Texture, wgpu::Texture) {
        let t = self.export_texture(name, drawn);
        if drawn == size {
            return (t.clone(), t);
        }
        let out = self.export_texture(&format!("{name} output"), size);
        ex.upsample.push((t.clone(), out.clone()));
        (t, out)
    }

    fn export_texture(&mut self, name: &str, size: [u32; 2]) -> wgpu::Texture {
        if let Some(t) = self.export_textures.get(name) {
            if t.width() == size[0] && t.height() == size[1] {
                return t.clone();
            }
        }
        let usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        let t = self.gpu.texture(&format!("export {name}"), size, self.gpu.layer_format, usage);
        if let Some(old) = self.export_textures.insert(name.to_string(), t.clone()) {
            self.gpu.retire(&old);
        }
        // A new export texture holds no snapshot an export kept.
        self.forget_export_layers();
        t
    }

    // Destroys every texture and buffer the engine made; the engine draws nothing afterwards and is dropped next.
    // In a browser dropping frees nothing until the page collects the JavaScript objects, so a host that is done with an engine calls this first.
    pub fn release_resources(&mut self) {
        self.scene = None;
        self.layers = None;
        self.reduced = Reduced::default();
        self.readback = None;
        self.export_textures.clear();
        self.gpu.release_all();
    }

    // Destroys the pack and staging buffers read_layers keeps for its next read; the next read makes new ones.
    pub fn release_readback(&mut self) {
        self.packer.release(&self.gpu);
    }

    // The bytes of the readback buffers read_layers keeps.
    pub fn readback_bytes(&self) -> u64 {
        self.packer.kept_bytes()
    }

    // The textures and buffers the engine made and has not released, in a browser; 0 and 0 natively, where none are held.
    pub fn held_resources(&self) -> (usize, usize) {
        self.gpu.held_resources()
    }

    // Draws the scene once and reads back the requested layers, in layered EXR order with the beauty frame first and the ghosts in rig order.
    #[cfg(not(target_family = "wasm"))]
    pub fn read_layers(&mut self, request: &LayerRequest) -> Result<LayerSet, Error> {
        pollster::block_on(self.read_layers_async(request))
    }

    // As read_layers, awaiting each read back.
    pub async fn read_layers_async(&mut self, request: &LayerRequest) -> Result<LayerSet, Error> {
        self.restore()?;
        self.check_export(request)?;
        let Some(scene) = self.scene.as_ref() else { return Err(Error::new("read_layers: no scene set")) };
        let t0 = Instant::now();
        let sensor = scene.layer_size();
        let ghost = scene.ghost_layer_size();
        // The ghost and pattern export textures are drawn at the flare layers' drawn size and read back at the layers' own size (render.flareOutput).
        let (ghost_drawn, pattern_drawn) = (scene.ghost_drawn_size(), scene.pattern_drawn_size());
        let ghost_scale = 1.0 / self.gpu.ghost_pre_scale;
        let frame = request.frame.unwrap_or(scene.frame);
        let gains = request.response_gains.unwrap_or(Gains::UNIT);
        let per_ghost: Vec<String> = match &request.per_ghost {
            PerGhost::None => Vec::new(),
            PerGhost::All => scene.paths.ghosts.iter().filter(|g| g.enabled).map(|g| g.id.clone()).collect(),
            PerGhost::Ids(ids) => scene.paths.ghosts.iter().filter(|g| g.enabled && ids.contains(&g.id)).map(|g| g.id.clone()).collect(),
        };
        let draws = |id: &str| scene.meshes.ranges.iter().any(|r| r.id == id && (r.end > r.start || r.coarse_end > r.coarse_start));
        let (drawn, undrawn): (Vec<String>, Vec<String>) = per_ghost.iter().cloned().partition(|id| draws(id));
        let plate_loaded = self.plate.loaded();
        let has_walls = scene.has_walls();
        let wanted: Vec<registry::Layer> =
            registry::exr_layers().into_iter().filter(|l| request.wants(l.request) && registry::available(l, scene, plate_loaded)).collect();
        let texel = if self.gpu.float32_blendable { 16 } else { 8 };
        // A ghost drawn at a reduced size holds a drawn texture and its output size twin.
        let ghost_texels = ghost[0] as u64 * ghost[1] as u64 + if ghost_drawn == ghost { 0 } else { ghost_drawn[0] as u64 * ghost_drawn[1] as u64 };
        let per_batch = (self.cuts.export_ghost_bytes / (ghost_texels * texel)).max(1) as usize;
        let mut batches: Vec<Vec<String>> = drawn.chunks(per_batch).map(|c| c.to_vec()).collect();
        if batches.is_empty() {
            batches.push(Vec::new());
        }
        let pattern = scene.pattern_layer_size();
        let size_of = |l: &registry::Layer| match l.resolution {
            Resolution::Ghost => ghost,
            Resolution::Pattern => pattern,
            Resolution::Sensor => sensor,
        };
        let drawn_of = |l: &registry::Layer| match l.resolution {
            Resolution::Ghost => ghost_drawn,
            Resolution::Pattern => pattern_drawn,
            Resolution::Sensor => sensor,
        };

        let mut ex = Exports::default();
        // The texture each export is read back from, by its drawn texture.
        let mut output_of: Vec<(wgpu::Texture, wgpu::Texture)> = Vec::new();
        for (i, id) in batches[0].iter().enumerate() {
            let (t, out) = self.drawn_and_output(&mut ex, &format!("ghost{i}"), ghost_drawn, ghost);
            output_of.push((t.clone(), out));
            ex.per_ghost.push((id.clone(), t));
        }
        for l in &wanted {
            if !l.snapshot || l.role == Role::Ghost {
                continue;
            }
            let (t, out) = self.drawn_and_output(&mut ex, l.name, drawn_of(l), size_of(l));
            output_of.push((t.clone(), out));
            let t = Some(t);
            match l.name {
                "primary" => ex.primary = t,
                "ghosts" => ex.ghosts = t,
                "barrel" => ex.barrel = t,
                "plate" => ex.plate = t,
                "starburst" => ex.starburst = t,
                "glare" => ex.glare = t,
                "contamination" => ex.contamination = t,
                "edgeScatter" => ex.edge_scatter = t,
                _ => {}
            }
        }
        // The ghosts layer asked for without the barrel layer still leaves the wall paths out, so they draw into a barrel texture that is not read back.
        if ex.ghosts.is_some() && ex.barrel.is_none() && has_walls {
            ex.barrel = Some(self.export_texture("barrel", ghost_drawn));
        }
        let encode_span = profile::span("readLayers.encode");
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if let Some(t) = &self.timer {
            t.start(&mut encoder);
        }
        let o = Encode { mode: Mode::Export, exports: Some(&ex), capture: None, isolate: None, frame, gains, radiance_cap: true };
        self.last_chunks = self.encode_layers(&mut encoder, &o)?;

        // (key, id, texture, scale) in output order.
        let mut jobs: Vec<(String, Option<String>, wgpu::Texture, f32)> = Vec::new();
        if request.beauty {
            // With the sensor response on the beauty frame is the response image of the request's gains.
            if let Some(out) = self.response.outputs() {
                jobs.push((BEAUTY.into(), None, out.image.clone(), 1.0));
            } else {
                // Without it the beauty frame never depends on the view: full gain on the primary and ghost layers, and the plate excluded.
                self.encode_composite(&mut encoder, 1.0, 1.0, 0.0);
                if let Some(t) = &self.timer {
                    t.mark(&mut encoder, "composite");
                }
                jobs.push((BEAUTY.into(), None, self.readback.clone().unwrap(), 1.0));
            }
        }
        for l in &wanted {
            if l.role == Role::Ghost {
                continue;
            }
            let texture = if l.snapshot {
                match l.name {
                    "primary" => ex.primary.clone(),
                    "ghosts" => ex.ghosts.clone(),
                    "barrel" => ex.barrel.clone(),
                    "plate" => ex.plate.clone(),
                    "starburst" => ex.starburst.clone(),
                    "glare" => ex.glare.clone(),
                    "contamination" => ex.contamination.clone(),
                    "edgeScatter" => ex.edge_scatter.clone(),
                    _ => None,
                }
            } else {
                self.stage_layer(l.name)
            };
            if let Some(t) = texture {
                let t = read_from(&output_of, &t);
                jobs.push((l.name.into(), None, t, if l.pre_scaled { ghost_scale } else { 1.0 }));
            }
        }
        for (id, t) in &ex.per_ghost {
            jobs.push(("ghost".into(), Some(id.clone()), read_from(&output_of, t), ghost_scale));
        }

        encode_span.end();
        let mut out: Vec<Layer> = Vec::new();
        let mut encode_ms = 0.0;
        let mut gpu_ms = 0.0;
        let mut t1 = t0;
        for (b, batch) in batches.iter().enumerate() {
            if b > 0 {
                t1 = Instant::now();
                encoder = self.gpu.device.create_command_encoder(&Default::default());
                if let Some(t) = &self.timer {
                    t.start(&mut encoder);
                }
                let mut only = Exports { only: true, ..Default::default() };
                let mut outputs = Vec::new();
                for (i, id) in batch.iter().enumerate() {
                    let (t, out) = self.drawn_and_output(&mut only, &format!("ghost{i}"), ghost_drawn, ghost);
                    outputs.push(out);
                    only.per_ghost.push((id.clone(), t));
                }
                let o = Encode { mode: Mode::Export, exports: Some(&only), capture: None, isolate: None, frame, gains, radiance_cap: true };
                self.encode_layers(&mut encoder, &o)?;
                jobs = only.per_ghost.iter().zip(outputs).map(|((id, _), t)| ("ghost".to_string(), Some(id.clone()), t, ghost_scale)).collect();
            }
            let pack: Vec<PackJob> = jobs.iter().map(|j| PackJob { texture: &j.2, scale: j.3 }).collect();
            let t2 = Instant::now();
            encode_ms += (t2 - t1).as_secs_f64() * 1e3;
            let packed = self.packer.read(&self.gpu, encoder, &pack, request.half, self.timer.as_ref()).await?;
            if let Some(t) = &self.timer {
                t.finish(&self.gpu).await?;
            }
            self.trace.learn(&self.gpu).await;
            gpu_ms += t2.elapsed().as_secs_f64() * 1e3;
            for (j, p) in jobs.iter().zip(packed) {
                out.push(Layer {
                    key: j.0.clone(),
                    id: j.1.clone(),
                    width: j.2.width(),
                    height: j.2.height(),
                    data: Some(p.data),
                    empty: p.empty,
                    half: request.half,
                });
            }
            encoder = self.gpu.device.create_command_encoder(&Default::default());
        }
        drop(encoder);
        // Requested ghosts that drew nothing come back without data; ghost layers are listed in rig order.
        for id in &undrawn {
            out.push(Layer { key: "ghost".into(), id: Some(id.clone()), width: ghost[0], height: ghost[1], data: None, empty: true, half: request.half });
        }
        let order: HashMap<&str, usize> = per_ghost.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        let (mut fixed, mut ghosts): (Vec<Layer>, Vec<Layer>) = out.into_iter().partition(|l| l.key != "ghost");
        ghosts.sort_by_key(|l| order.get(l.id.as_deref().unwrap_or("")).copied().unwrap_or(usize::MAX));
        fixed.extend(ghosts);
        // Without the cache the export textures and the readback buffers go after the export.
        if !self.cuts.cache {
            self.release_exports();
            self.packer.release(&self.gpu);
        }
        Ok(LayerSet {
            width: sensor[0],
            height: sensor[1],
            ghost_width: ghost[0],
            ghost_height: ghost[1],
            half: request.half,
            layers: fixed,
            passes: batches.len() as u32,
            encode_ms,
            gpu_ms,
        })
    }

    // Checks an export's textures against the budget before any is made: it takes the first rung of the ladder that fits (dropping the cache, then drawing the per ghost layers in smaller passes), and an export that fits at none is refused with a message.
    fn check_export(&mut self, request: &LayerRequest) -> Result<(), Error> {
        let Some(scene) = self.scene.as_ref() else { return Ok(()) };
        let plate_loaded = self.plate.loaded();
        let mut f = self.footprint(scene);
        f.export_layers = registry::exr_layers().into_iter().filter(|l| request.wants(l.request) && registry::available(l, scene, plate_loaded)).count() as u64 + 1;
        f.export_ghosts = match &request.per_ghost {
            PerGhost::None => 0,
            PerGhost::All => scene.paths.ghosts.iter().filter(|g| g.enabled).count() as u64,
            PerGhost::Ids(ids) => ids.len() as u64,
        };
        if budget::predict(&f, &self.cuts).peak() <= self.budget.bytes {
            return Ok(());
        }
        // The rungs of the ladder that cut no less than the scene's cuts, so an export never lifts a cut the scene took.
        let rungs: Vec<Cuts> = Cuts::ladder()
            .into_iter()
            .filter(|c| c.kernel_batch <= self.cuts.kernel_batch && c.grid_bytes <= self.cuts.grid_bytes && (self.cuts.cache || !c.cache) && c.pool_bytes <= self.cuts.pool_bytes)
            .collect();
        for cuts in &rungs {
            if budget::predict(&f, cuts).peak() <= self.budget.bytes {
                self.apply_cuts(*cuts);
                return Ok(());
            }
        }
        let last = *rungs.last().unwrap_or(&self.cuts);
        // A guessed budget (Budget::known false) cuts the export as far as it goes and draws it.
        if !self.budget.known {
            self.apply_cuts(last);
            return Ok(());
        }
        let p = budget::predict(&f, &last);
        Err(Error::new(budget::refusal(&p, &self.budget, &f)))
    }

    // The texture a stage hands out for a layer it owns: bloom, halation, the dust gain map, and the response layers.
    fn stage_layer(&self, name: &str) -> Option<wgpu::Texture> {
        match name {
            "bloom" => self.sensor_stage.bloom_layer.clone(),
            "halation" => self.sensor_stage.halation_layer.clone(),
            "dust" => self.sensor_dust.gain.clone(),
            "response" => self.response.outputs().map(|o| o.response.clone()),
            "noise" => self.response.outputs().map(|o| o.noise.clone()),
            "grain" => self.response.outputs().map(|o| o.grain.clone()),
            _ => None,
        }
    }

    pub fn stats(&self) -> Stats {
        let s = self.scene.as_ref();
        let info = &self.gpu.adapter_info;
        Stats {
            primary_meshes: s.map_or(0, |s| s.meshes.primary),
            ghost_meshes: s.map_or(0, |s| s.meshes.count - s.meshes.primary),
            chunks: self.last_chunks,
            chunk_meshes: self.trace.chunk_capacity(),
            skipped_meshes: self.trace.skipped,
            layer_format: format!("{:?}", self.gpu.layer_format),
            ghost_pre_scale: self.gpu.ghost_pre_scale,
            float32_blendable: self.gpu.float32_blendable,
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
        }
    }
}

// The texture an export is read back from: the output size twin of a texture drawn at a reduced size, else the texture itself.
fn read_from(output_of: &[(wgpu::Texture, wgpu::Texture)], t: &wgpu::Texture) -> wgpu::Texture {
    output_of.iter().find(|(d, _)| d == t).map_or_else(|| t.clone(), |(_, out)| out.clone())
}

// Sets the device's handler of errors no scope caught to one that panics, as the native hosts expect.
fn panic_on_gpu_errors(gpu: &Gpu) {
    gpu.device.on_uncaptured_error(std::sync::Arc::new(|e: wgpu::Error| panic!("wgpu: {e}")));
}
