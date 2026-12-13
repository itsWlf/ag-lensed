//! The lensed-gpu engine for the browser, on wgpu's WebGPU backend: the engine contract of docs/ENGINE.md behind wasm-bindgen.
//! host/web/gpu/wasmEngine.js wraps the exports in the createEngine API, and tools/wasm.mjs builds the module into host/web/engine/.
//! Every engine of a module shares one device per layer format; ScenePacker packs a scene in a Worker and WebEngine::set_packed takes its bytes.

#![cfg(target_family = "wasm")]

mod scene;

use lensed_gpu::gpu::{DeviceOptions, Gpu};
use lensed_gpu::kernels::Kernels;
use lensed_gpu::{CacheSlot, CacheSlots, Engine, LayerRequest, PackedScene, PerGhost, PresentFrame, View};
use scene::SceneState;
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};
use wgpu::web_sys::{HtmlCanvasElement, OffscreenCanvas};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(s: &str);
}

// The kernels, compiled into the module.
const KERNELS: &[(&str, &str)] = &[
    ("trace.wgsl", include_str!("../../../kernels/trace.wgsl")),
    ("ghost_grid.wgsl", include_str!("../../../kernels/ghost_grid.wgsl")),
    ("ghost_quads.wgsl", include_str!("../../../kernels/ghost_quads.wgsl")),
    ("iris.wgsl", include_str!("../../../kernels/iris.wgsl")),
    ("composite.wgsl", include_str!("../../../kernels/composite.wgsl")),
    ("export.wgsl", include_str!("../../../kernels/export.wgsl")),
    ("plate.wgsl", include_str!("../../../kernels/plate.wgsl")),
    ("stmap.wgsl", include_str!("../../../kernels/stmap.wgsl")),
    ("psf.wgsl", include_str!("../../../kernels/psf.wgsl")),
    ("starburst.wgsl", include_str!("../../../kernels/starburst.wgsl")),
    ("wave.wgsl", include_str!("../../../kernels/wave.wgsl")),
    ("wave_render.wgsl", include_str!("../../../kernels/wave_render.wgsl")),
    ("glare.wgsl", include_str!("../../../kernels/glare.wgsl")),
    ("contamination.wgsl", include_str!("../../../kernels/contamination.wgsl")),
    ("edgescatter.wgsl", include_str!("../../../kernels/edgescatter.wgsl")),
    ("sensor.wgsl", include_str!("../../../kernels/sensor.wgsl")),
    ("sensordust.wgsl", include_str!("../../../kernels/sensordust.wgsl")),
    ("response.wgsl", include_str!("../../../kernels/response.wgsl")),
    ("resample.wgsl", include_str!("../../../kernels/resample.wgsl")),
    ("playback.wgsl", include_str!("../../../kernels/playback.wgsl")),
];

// performance.now of the page or the Worker in milliseconds, the clock of the packer's stage timing.
fn clock_ms() -> f64 {
    thread_local! {
        static PERFORMANCE: JsValue = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("performance")).unwrap_or(JsValue::UNDEFINED);
    }
    PERFORMANCE.with(|p| {
        js_sys::Reflect::get(p, &JsValue::from_str("now"))
            .ok()
            .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
            .and_then(|f| f.call0(p).ok())
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    })
}

fn thrown(e: impl std::fmt::Display) -> JsValue {
    js_sys::Error::new(&e.to_string()).into()
}

fn set(object: &js_sys::Object, key: &str, value: impl Into<JsValue>) {
    let _ = js_sys::Reflect::set(object, &JsValue::from_str(key), &value.into());
}

/// Runs when the module is instantiated: a panic is written to the console, and the error scopes of an awaited call are lifted while it waits on the GPU (CallScopes).
#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| console_error(&format!("lensed-gpu-web: {info}"))));
    lensed_gpu::gpu::set_yield_hook(Some(Rc::new(|yielding: bool| {
        CALL.with(|c| {
            if let Some(call) = c.borrow_mut().as_mut() {
                if yielding {
                    call.lift();
                } else {
                    call.push();
                }
            }
        })
    })));
}

/// The module's name and version, with the packed scene version of the packer it carries.
#[wasm_bindgen]
pub fn engine_version() -> String {
    format!("lensed {} (lensed-gpu-web, {} {})", env!("CARGO_PKG_VERSION"), lensed_pack::scene::PACKED_FORMAT, lensed_pack::scene::PACKED_VERSION)
}

/// Turns the stage timing of this instance of the module on or off (lensed_core::profile); while on, takeProfile returns the spans recorded since its last call.
#[wasm_bindgen]
pub fn profile(on: bool) {
    lensed_core::profile::set_clock(clock_ms);
    lensed_core::profile::set_enabled(on);
}

/// The spans recorded since the last call as JSON text: {name: [total ms, count]}.
#[wasm_bindgen(js_name = takeProfile)]
pub fn take_profile() -> String {
    let mut sums: Vec<(String, f64, u32)> = Vec::new();
    for (name, ms) in lensed_core::profile::take() {
        match sums.iter_mut().find(|s| s.0 == name) {
            Some(s) => {
                s.1 += ms;
                s.2 += 1;
            }
            None => sums.push((name, ms, 1)),
        }
    }
    let map: serde_json::Map<String, serde_json::Value> = sums.into_iter().map(|(n, ms, c)| (n, serde_json::json!([ms, c]))).collect();
    serde_json::Value::Object(map).to_string()
}

/// The layer sizes a rig (JSON text) is drawn at with draft settings (JSON text, or undefined for full quality): the columns and rows of the sensor, ghost, and pattern layers, six numbers.
#[wasm_bindgen(js_name = layerSizes)]
pub fn layer_sizes(rig_json: &str, draft_json: Option<String>) -> Result<Vec<u32>, JsValue> {
    let rig = lensed_core::Rig::from_json(rig_json).map_err(thrown)?;
    let draft = match draft_json {
        None => None,
        Some(text) => Some(lensed_pack::draft::DraftSettings::from_value(&serde_json::from_str(&text).map_err(thrown)?)),
    };
    let (drawn, _) = lensed_pack::draft::drafted(&rig, draft.as_ref(), Default::default()).map_err(thrown)?;
    let ghost = lensed_pack::pack::ghost_layer_size(&drawn);
    let pattern = lensed_pack::pack::pattern_layer_size(&drawn);
    Ok(vec![drawn.sensor.cols, drawn.sensor.rows, ghost[0], ghost[1], pattern[0], pattern[1]])
}

// What a device's callbacks record: why the device was lost.
#[derive(Default)]
struct DeviceState {
    lost: Option<String>,
}

// A device the engines of the module share, with its layer format choice.
struct SharedDevice {
    float16: bool,
    gpu: Arc<Gpu>,
    state: Arc<Mutex<DeviceState>>,
}

thread_local! {
    // The devices of the module, at most one per layer format that is not lost.
    static DEVICES: RefCell<Vec<SharedDevice>> = const { RefCell::new(Vec::new()) };
    // The function setDeviceErrorHandler set, which device errors go to.
    static DEVICE_ERROR_HANDLER: RefCell<Option<js_sys::Function>> = const { RefCell::new(None) };
}

// Hands an error that no scope caught on a shared device to the page's device error handler, with whether that device is the one without float32 blending, or writes it to the console without one.
// Every engine call keeps its own GPU work in its own scopes, so such an error came from other GPU work on the device and fails no engine call.
fn device_error(float16: bool, message: String) {
    let handler = DEVICE_ERROR_HANDLER.with(|h| h.borrow().clone());
    match handler {
        Some(f) => {
            let _ = f.call2(&JsValue::NULL, &JsValue::from_bool(float16), &thrown(format!("GPU error: {message}")));
        }
        None => console_error(&format!("lensed-gpu-web: GPU error outside an engine call: {message}")),
    }
}

/// Sets the function an error that no engine call caught on a shared device is handed to, as (float16, Error), or clears it with undefined.
#[wasm_bindgen(js_name = setDeviceErrorHandler)]
pub fn set_device_error_handler(handler: Option<js_sys::Function>) {
    DEVICE_ERROR_HANDLER.with(|h| *h.borrow_mut() = handler);
}

// The shared device with float32 blending, or without it when `float16`: the one the module holds, or a new one when there is none or it was lost.
async fn shared_device(float16: bool) -> Result<(Arc<Gpu>, Arc<Mutex<DeviceState>>), lensed_gpu::Error> {
    let found = DEVICES.with(|d| {
        let mut d = d.borrow_mut();
        d.retain(|s| s.state.lock().unwrap().lost.is_none());
        d.iter().find(|s| s.float16 == float16).map(|s| (s.gpu.clone(), s.state.clone()))
    });
    if let Some(found) = found {
        return Ok(found);
    }
    let options = DeviceOptions { force_f16: float16 };
    #[allow(clippy::arc_with_non_send_sync)]
    let gpu = Arc::new(Gpu::create(&options, None).await?);
    let state = Arc::new(Mutex::new(DeviceState::default()));
    gpu.device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| device_error(float16, e.to_string())));
    let lost = state.clone();
    gpu.device.set_device_lost_callback(move |reason, message| lost.lock().unwrap().lost = Some(format!("{reason:?}: {message}")));
    DEVICES.with(|d| d.borrow_mut().push(SharedDevice { float16, gpu: gpu.clone(), state: state.clone() }));
    Ok((gpu, state))
}

// The filters of the error scopes around a call, in the order they are pushed.
const SCOPE_FILTERS: [wgpu::ErrorFilter; 3] = [wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal, wgpu::ErrorFilter::Validation];

type ScopeResult = Pin<Box<dyn Future<Output = Option<wgpu::Error>>>>;

// The error scopes of the awaited call that is running; the engines of the module run their awaited calls one at a time (the queue of host/web/gpu/wasmEngine.js).
// The scopes are popped when the call waits on the GPU and pushed again when it resumes (lensed_gpu::gpu::set_yield_hook), so they hold the errors of the call's own GPU work and never those of work the page or another engine does while it waits.
struct CallScopes {
    device: wgpu::Device,
    guards: Vec<wgpu::ErrorScopeGuard>,
    // The results of the scopes popped so far, in the order they were popped.
    caught: Vec<ScopeResult>,
}

impl CallScopes {
    fn push(&mut self) {
        if self.guards.is_empty() {
            self.guards = SCOPE_FILTERS.into_iter().map(|f| self.device.push_error_scope(f)).collect();
        }
    }

    // Pops the scopes that are pushed, last pushed first.
    fn lift(&mut self) {
        while let Some(guard) = self.guards.pop() {
            self.caught.push(Box::pin(guard.pop()));
        }
    }
}

thread_local! {
    static CALL: RefCell<Option<CallScopes>> = const { RefCell::new(None) };
}

// The error scopes around one awaited call: an error of the call's GPU work is returned by pop and never reaches the device's uncaptured error handler.
// One call holds them at a time; a call made while another runs is refused.
struct Scopes(());

impl Scopes {
    fn push(gpu: &Gpu) -> Result<Scopes, JsValue> {
        CALL.with(|c| {
            let mut c = c.borrow_mut();
            if c.is_some() {
                return Err(thrown("a GPU call of another engine is still running"));
            }
            let mut call = CallScopes { device: gpu.device.clone(), guards: Vec::new(), caught: Vec::new() };
            call.push();
            *c = Some(call);
            Ok(Scopes(()))
        })
    }

    // Pops the scopes and returns the first error any of them caught.
    async fn pop(self) -> Option<String> {
        let call = CALL.with(|c| c.borrow_mut().take());
        std::mem::forget(self);
        let mut call = call?;
        call.lift();
        let mut first = None;
        for result in call.caught {
            if let Some(e) = result.await {
                first.get_or_insert(e.to_string());
            }
        }
        first
    }
}

impl Drop for Scopes {
    // Scopes dropped without pop, by a call that ended early, are popped and their errors dropped.
    fn drop(&mut self) {
        if let Some(mut call) = CALL.with(|c| c.borrow_mut().take()) {
            call.lift();
        }
    }
}

// Runs a call that does not wait on the GPU (render, present) inside error scopes it pushes and pops before it returns, and returns its value with the first error the scopes caught.
fn scoped<T>(gpu: &Gpu, f: impl FnOnce() -> T) -> (T, Pin<Box<dyn Future<Output = Option<String>>>>) {
    let guards: Vec<wgpu::ErrorScopeGuard> = SCOPE_FILTERS.into_iter().map(|f| gpu.device.push_error_scope(f)).collect();
    let value = f();
    let results: Vec<ScopeResult> = guards.into_iter().rev().map(|g| Box::pin(g.pop()) as ScopeResult).collect();
    (
        value,
        Box::pin(async move {
            let mut first = None;
            for result in results {
                if let Some(e) = result.await {
                    first.get_or_insert(e.to_string());
                }
            }
            first
        }),
    )
}

// The canvas an engine composites to.
enum CanvasElement {
    Html(HtmlCanvasElement),
    Offscreen(OffscreenCanvas),
}

impl CanvasElement {
    fn size(&self) -> [u32; 2] {
        match self {
            CanvasElement::Html(c) => [c.width(), c.height()],
            CanvasElement::Offscreen(c) => [c.width(), c.height()],
        }
    }
}

struct Canvas {
    element: CanvasElement,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    // The size the surface is configured for, [0, 0] before the first frame.
    configured: [u32; 2],
}

struct Inner {
    gpu: Arc<Gpu>,
    state: Arc<Mutex<DeviceState>>,
    // The engine, taken out while a call that awaits the GPU runs and None once disposed.
    engine: RefCell<Option<Engine>>,
    canvas: RefCell<Option<Canvas>>,
    // The view of the last render with the gains and display transform of set_view.
    view: RefCell<View>,
    // The scene set_scene packs on this thread.
    scene: RefCell<SceneState>,
    // The frame number set_frame gave, which the next frame is drawn with.
    frame: std::cell::Cell<Option<u32>>,
    // True when the display transform is "host".
    host: std::cell::Cell<bool>,
    // The tables of the last packed scene read, which the next one leaves out where it carries them again.
    held: RefCell<lensed_pack::scene::Held>,
    stats: RefCell<String>,
    on_error: RefCell<Option<js_sys::Function>>,
    // GPU errors of this engine's drawn frames kept while no error handler is set, which its next awaited call returns.
    pending: RefCell<Vec<String>>,
}

impl Inner {
    fn take(&self) -> Result<Engine, JsValue> {
        self.engine.borrow_mut().take().ok_or_else(|| thrown("the engine is disposed or a call is still running"))
    }

    fn put(&self, engine: Engine) {
        *self.engine.borrow_mut() = Some(engine);
    }

    fn lost(&self) -> Option<String> {
        self.state.lock().unwrap().lost.as_ref().map(|l| format!("GPU device lost ({l})"))
    }

    // Hands a GPU error of a drawn frame to the page's handler, or keeps it for the next awaited call when there is none.
    fn report(&self, message: String) {
        let handler = self.on_error.borrow().clone();
        match handler {
            Some(f) => {
                let _ = f.call1(&JsValue::NULL, &thrown(message));
            }
            None => self.pending.borrow_mut().push(message),
        }
    }

    // The result of an awaited call: the device loss when the device is lost, else the call's own error, else an error its scopes caught, else an error of this engine's drawn frames kept while it had no error handler.
    async fn finish<T>(&self, scopes: Scopes, result: Result<T, lensed_gpu::Error>) -> Result<T, JsValue> {
        let scoped = scopes.pop().await;
        if let Some(lost) = self.lost() {
            return Err(thrown(lost));
        }
        let kept: Vec<String> = std::mem::take(&mut *self.pending.borrow_mut());
        let value = result.map_err(thrown)?;
        if let Some(e) = scoped {
            return Err(thrown(format!("GPU error: {e}")));
        }
        if !kept.is_empty() {
            return Err(thrown(kept.join("; ")));
        }
        Ok(value)
    }

    // Sets a packed scene on the engine, awaiting the distort maps of a relensed plate.
    async fn apply(&self, scene: PackedScene) -> Result<JsValue, JsValue> {
        let scopes = Scopes::push(&self.gpu)?;
        let mut engine = self.take()?;
        let result = engine.set_scene_async(scene).await;
        self.put(engine);
        self.finish(scopes, result).await?;
        Ok(JsValue::UNDEFINED)
    }

    fn stats(&self) -> String {
        if let Some(engine) = self.engine.borrow().as_ref() {
            *self.stats.borrow_mut() = stats_json(engine, &self.gpu, self.canvas.borrow().is_some());
        }
        self.stats.borrow().clone()
    }
}

// The slots of a playback cache entry from a list of [name, GPUTexture, scale]: each texture, made by the page on the engine's device, is wrapped for the engine without a copy.
fn cache_slots(gpu: &Gpu, list: &js_sys::Array) -> Result<CacheSlots, lensed_gpu::Error> {
    let field = |object: &JsValue, key: &str| js_sys::Reflect::get(object, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED);
    let mut slots = CacheSlots::default();
    for item in list.iter() {
        let item = js_sys::Array::from(&item);
        let name = item.get(0).as_string().unwrap_or_default();
        let texture = item.get(1);
        let scale = item.get(2).as_f64().filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
        let format = match field(&texture, "format").as_string().as_deref() {
            Some("rgba32float") => wgpu::TextureFormat::Rgba32Float,
            Some("rgba16float") => wgpu::TextureFormat::Rgba16Float,
            other => return Err(lensed_gpu::Error::new(format!("playback cache: the {name} texture has format {}", other.unwrap_or("none")))),
        };
        let size = |key: &str| field(&texture, key).as_f64().unwrap_or(0.0) as u32;
        let desc = wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size("width"), height: size("height"), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            // The bits of GPUTextureUsage are those of wgpu::TextureUsages.
            usage: wgpu::TextureUsages::from_bits_truncate(size("usage")),
            view_formats: &[],
        };
        let handle: wgpu::webgpu::GpuTexture = texture.unchecked_into();
        slots.set(&name, CacheSlot { texture: gpu.device.create_texture_from_webgpu_handle(handle, &desc, None), scale });
    }
    Ok(slots)
}

// The current texture of the engine's canvas, with the surface configured for the canvas size; None without a canvas, or while it has no pixels.
fn canvas_texture(inner: &Inner) -> Option<wgpu::SurfaceTexture> {
    let mut canvas = inner.canvas.borrow_mut();
    canvas.as_mut().and_then(|c| {
        let size = c.element.size();
        if size[0] == 0 || size[1] == 0 {
            return None;
        }
        if c.configured != size {
            c.config.width = size[0];
            c.config.height = size[1];
            c.surface.configure(&inner.gpu.device, &c.config);
            c.configured = size;
        }
        match c.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Some(t),
            _ => None,
        }
    })
}

// The WebGPU name of a layer format.
fn format_name(format: wgpu::TextureFormat) -> &'static str {
    match format {
        wgpu::TextureFormat::Rgba32Float => "rgba32float",
        wgpu::TextureFormat::Rgba16Float => "rgba16float",
        _ => "",
    }
}

// The counts of the engine's scene and last frame as JSON, with the names of the JavaScript engine's stats.
fn stats_json(engine: &Engine, gpu: &Gpu, canvas: bool) -> String {
    let st = engine.stats();
    let scene = engine.scene();
    let size = |s: Option<[u32; 2]>| s.unwrap_or([0, 0]);
    let ghosts: Vec<serde_json::Value> = scene.map_or(Vec::new(), |s| {
        s.paths
            .ghosts
            .iter()
            .map(|g| {
                let range = s.meshes.ranges.iter().find(|r| r.id == g.id);
                let draws = range.is_some_and(|r| r.end > r.start || r.coarse_end > r.coarse_start);
                serde_json::json!({
                    "id": g.id,
                    "enabled": g.enabled && draws,
                    "range": range.map(|r| [r.start, r.end, r.coarse_start, r.coarse_end]),
                    "spans": range.map_or(Vec::new(), |r| r.spans.clone()),
                })
            })
            .collect()
    });
    serde_json::json!({
        "engine": "rust",
        "primaryMeshes": st.primary_meshes,
        "ghostMeshes": st.ghost_meshes,
        "coarseMeshes": scene.map_or([0, 0], |s| s.meshes.coarse),
        "chunks": st.chunks,
        "chunkMeshes": st.chunk_meshes,
        "skippedMeshes": st.skipped_meshes,
        "layerFormat": format_name(gpu.layer_format),
        "ghostPreScale": st.ghost_pre_scale,
        "float32Blendable": st.float32_blendable,
        "layerSize": size(scene.map(|s| s.layer_size())),
        "ghostLayerSize": size(scene.map(|s| s.ghost_layer_size())),
        "patternLayerSize": size(scene.map(|s| s.pattern_layer_size())),
        "plate": scene.and_then(|s| s.plate.as_ref()).map(|p| [p.width, p.height]),
        "frame": scene.map(|s| s.frame),
        "drawn": scene.map(|s| serde_json::json!({ "gridSize": s.grid.grid_size, "wavelengths": s.wavelengths.len(), "cols": s.sensor.cols, "rows": s.sensor.rows })),
        "canvas": canvas,
        "edgeScatter": scene.and_then(|s| s.stages.edge_scatter.as_ref()).map(|e| serde_json::json!({ "splats": e.count, "accounting": e.accounting })),
        "adapter": st.adapter,
        "backend": st.backend,
        "ghosts": ghosts,
    })
    .to_string()
}

/// One engine of docs/ENGINE.md.
#[wasm_bindgen]
pub struct WebEngine {
    inner: Rc<Inner>,
}

/// Resolves to the GPUDevice the engines of the module share, made when the module holds none; `float16` asks for the one without float32 blending.
#[wasm_bindgen(js_name = sharedDevice)]
pub async fn shared_device_handle(float16: bool) -> Result<JsValue, JsValue> {
    let (gpu, _) = shared_device(float16).await.map_err(thrown)?;
    Ok(gpu.device.as_webgpu().map_or(JsValue::UNDEFINED, |d| {
        let value: &JsValue = d.as_ref();
        value.clone()
    }))
}

/// Builds an engine without a canvas on the module's shared device and releases it, calling `begin` right before the build and `end` right after it, with no other JavaScript run between the two.
/// host/web/gpu/wasmEngine.js replaces the device's pipeline creation between the two calls, so the pipelines of the kernels compile through the asynchronous calls of the browser.
#[wasm_bindgen(js_name = buildPipelines)]
pub async fn build_pipelines(float16: bool, begin: js_sys::Function, end: js_sys::Function) -> Result<(), JsValue> {
    let (gpu, _) = shared_device(float16).await.map_err(thrown)?;
    let sources: HashMap<String, String> = KERNELS.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    begin.call0(&JsValue::NULL)?;
    let built = Kernels::from_sources(sources).and_then(|k| Engine::with_gpu(gpu.clone(), k)).map(|mut engine| engine.release_resources());
    end.call0(&JsValue::NULL)?;
    built.map_err(thrown)
}

/// Creates an engine on the module's shared device and compiles the kernels.
/// `canvas` is an HTMLCanvasElement or an OffscreenCanvas to composite to, or undefined; `float16` asks for the device without float32 blending.
#[wasm_bindgen(js_name = createEngine)]
pub async fn create_engine(canvas: JsValue, float16: bool) -> Result<WebEngine, JsValue> {
    let (gpu, state) = shared_device(float16).await.map_err(thrown)?;
    let scopes = Scopes::push(&gpu)?;
    let sources: HashMap<String, String> = KERNELS.iter().map(|(n, s)| (n.to_string(), s.to_string())).collect();
    let built = Kernels::from_sources(sources).and_then(|k| Engine::with_gpu(gpu.clone(), k));
    let surface = if canvas.is_undefined() || canvas.is_null() { None } else { Some(canvas_surface(&gpu, canvas)) };
    let inner = Rc::new(Inner {
        gpu,
        state,
        engine: RefCell::new(None),
        canvas: RefCell::new(None),
        view: RefCell::new(View::default()),
        scene: RefCell::new(SceneState::default()),
        frame: std::cell::Cell::new(None),
        host: std::cell::Cell::new(false),
        held: RefCell::new(Default::default()),
        stats: RefCell::new("{}".to_string()),
        on_error: RefCell::new(None),
        pending: RefCell::new(Vec::new()),
    });
    let engine = inner.finish(scopes, built).await?;
    inner.put(engine);
    if let Some(surface) = surface {
        *inner.canvas.borrow_mut() = Some(surface.map_err(thrown)?);
    }
    Ok(WebEngine { inner })
}

// The surface of a canvas with the canvas format the browser prefers, opaque.
fn canvas_surface(gpu: &Gpu, canvas: JsValue) -> Result<Canvas, lensed_gpu::Error> {
    let failed = |e: wgpu::CreateSurfaceError| lensed_gpu::Error::new(format!("canvas surface: {e}"));
    let (element, surface) = match canvas.dyn_into::<HtmlCanvasElement>() {
        Ok(c) => (CanvasElement::Html(c.clone()), gpu.instance.create_surface(wgpu::SurfaceTarget::Canvas(c)).map_err(failed)?),
        Err(other) => {
            let c = other.dyn_into::<OffscreenCanvas>().map_err(|_| lensed_gpu::Error::new("canvas surface: not a canvas"))?;
            (CanvasElement::Offscreen(c.clone()), gpu.instance.create_surface(wgpu::SurfaceTarget::OffscreenCanvas(c)).map_err(failed)?)
        }
    };
    let mut config =
        surface.get_default_config(&gpu.adapter, 1, 1).ok_or_else(|| lensed_gpu::Error::new("canvas surface: the adapter has no format for it"))?;
    config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
    Ok(Canvas { element, surface, config, configured: [0, 0] })
}

#[wasm_bindgen]
impl WebEngine {
    /// Sets the scene from its parts and packs it on this thread: the rig as JSON text, the emitters as JSON text, the plate as {width, height, data: Float32Array}, null for no plate, and the frame number.
    /// A part given as undefined keeps its value; the promise resolves when the scene is set.
    #[wasm_bindgen(js_name = setScene)]
    pub fn set_scene(&self, rig_json: Option<String>, emitters_json: Option<String>, plate: JsValue, frame: Option<f64>) -> js_sys::Promise {
        let packed = {
            let mut scene = self.inner.scene.borrow_mut();
            scene.set(rig_json.as_deref(), emitters_json.as_deref(), &plate, frame).and_then(|()| scene.pack())
        };
        let inner = self.inner.clone();
        future_to_promise(async move {
            match packed.map_err(thrown)? {
                Some(scene) => inner.apply(scene).await,
                None => Ok(JsValue::UNDEFINED),
            }
        })
    }

    /// Sets a scene from the bytes ScenePacker.pack returned; the promise resolves when the scene is set.
    /// Every scene one packer returns goes to one engine, in order: each leaves out the tables the one before carried.
    #[wasm_bindgen(js_name = setPacked)]
    pub fn set_packed(&self, bytes: Vec<u8>) -> js_sys::Promise {
        let scene = PackedScene::from_delta(&bytes, &mut self.inner.held.borrow_mut());
        let inner = self.inner.clone();
        future_to_promise(async move { inner.apply(scene.map_err(thrown)?).await })
    }

    /// Sets the frame number of the sensor noise and grain for the frames drawn from now on, without a new scene.
    #[wasm_bindgen(js_name = setFrame)]
    pub fn set_frame(&self, frame: f64) {
        self.inner.frame.set(Some(if frame.is_finite() && frame > 0.0 { frame as u32 } else { 0 }));
    }

    /// Sets the draft settings setScene packs with, as JSON text, or full quality with undefined.
    #[wasm_bindgen(js_name = setDraft)]
    pub fn set_draft(&self, settings_json: Option<String>) -> Result<(), JsValue> {
        self.inner.scene.borrow_mut().set_draft(settings_json.as_deref()).map_err(thrown)
    }

    /// Sets the stops added to render.exposure for ghosts.minEnergy culling in the scenes setScene packs.
    #[wasm_bindgen(js_name = setCullHeadroom)]
    pub fn set_cull_headroom(&self, stops: f64) {
        self.inner.scene.borrow_mut().set_cull_headroom(stops);
    }

    /// Sets the host's display transform, or clears it with undefined: `size` points per axis, `data` size^3 RGB triplets (red fastest, display encoded), the shaper's lowest stop and range in stops, and `to_lut`, the 9 values of the row major matrix from the working space to the LUT's space.
    /// The canvas draws through it while the display is "host".
    #[wasm_bindgen(js_name = setHostView)]
    pub fn set_host_view(&self, size: u32, data: Option<Vec<f32>>, shaper_min_stops: f32, shaper_range_stops: f32, to_lut: Vec<f32>) -> Result<(), JsValue> {
        let lut = match data {
            None => None,
            Some(data) => {
                if to_lut.len() != 9 {
                    return Err(thrown("host view: toLut must hold 9 values"));
                }
                let m = |r: usize| [to_lut[r * 3], to_lut[r * 3 + 1], to_lut[r * 3 + 2]];
                Some(lensed_gpu::HostLut { size, data, shaper_min_stops, shaper_range_stops, to_lut: [m(0), m(1), m(2)] })
            }
        };
        let mut slot = self.inner.engine.borrow_mut();
        let engine = slot.as_mut().ok_or_else(|| thrown("the engine is disposed or a call is still running"))?;
        engine.set_host_view(lut.as_ref()).map_err(thrown)
    }

    /// Sets the view without drawing: the layer gains and the display transform ("clip", "rolloff", or "host"); a value given as undefined keeps its value.
    #[wasm_bindgen(js_name = setView)]
    pub fn set_view(&self, primary: Option<f32>, ghost: Option<f32>, plate_on: Option<bool>, plate_gain: Option<f32>, display: Option<String>) {
        let mut view = self.inner.view.borrow_mut();
        let g = &mut view.layer_gains;
        g.primary = primary.unwrap_or(g.primary);
        g.ghost = ghost.unwrap_or(g.ghost);
        g.plate_on = plate_on.unwrap_or(g.plate_on);
        g.plate_gain = plate_gain.unwrap_or(g.plate_gain);
        match display.as_deref() {
            Some("clip") | Some("host") => view.rolloff = false,
            Some("rolloff") => view.rolloff = true,
            _ => {}
        }
        if let Some(name) = display.as_deref() {
            self.inner.host.set(name == "host");
        }
    }

    /// Draws the scene with the view's exposure (render.exposure when undefined) and isolated ghost, and composites it to the canvas when the engine has one.
    /// Returns false, drawing nothing, while no scene is set or a call that awaits the GPU is running.
    pub fn render(&self, exposure: Option<f64>, isolate: Option<String>, radiance_cap: Option<bool>) -> Result<bool, JsValue> {
        let inner = &self.inner;
        if let Some(lost) = inner.lost() {
            return Err(thrown(lost));
        }
        // The view is kept for the readbacks that follow, also when this call draws nothing.
        let view = {
            let mut view = inner.view.borrow_mut();
            view.exposure = exposure.filter(|e| e.is_finite());
            view.isolate = isolate;
            view.radiance_cap = radiance_cap.unwrap_or(true);
            view.clone()
        };
        let mut slot = inner.engine.borrow_mut();
        let Some(engine) = slot.as_mut().filter(|e| e.scene().is_some()) else { return Ok(false) };
        if let Some(frame) = inner.frame.get() {
            engine.set_frame(frame);
        }
        engine.set_display_host(inner.host.get());
        let (result, caught) = scoped(&inner.gpu, || match canvas_texture(inner) {
            Some(t) => {
                let r = engine.render_to(&view, &t.texture);
                inner.gpu.queue.present(t);
                r
            }
            None => engine.render(&view),
        });
        let reporter = inner.clone();
        spawn_local(async move {
            if let Some(e) = caught.await {
                reporter.report(format!("GPU error: {e}"));
            }
        });
        result.map(|()| true).map_err(thrown)
    }

    /// Draws the stages named in `wanted` of the scene into the slots of a playback cache entry, a list of [name, GPUTexture, scale] with textures made on the engine's device.
    /// `post` is the bytes ScenePacker.captureStages returned for the scene, or undefined; the promise resolves to {plate, exposure}: whether a plate layer was drawn, and render.exposure of the scene.
    pub fn capture(&self, slots: js_sys::Array, wanted: Vec<String>, post: Option<Vec<u8>>) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            let scopes = Scopes::push(&inner.gpu)?;
            let mut engine = inner.take()?;
            let names: Vec<&str> = wanted.iter().map(String::as_str).collect();
            let result = cache_slots(&inner.gpu, &slots).and_then(|slots| {
                let post = match post {
                    Some(bytes) => lensed_pack::scene::tables_from_bytes(bytes)?,
                    None => lensed_pack::scene::Stages::default(),
                };
                engine.capture(&slots, &names, &post)
            });
            inner.put(engine);
            let captured = inner.finish(scopes, result).await?;
            let out = js_sys::Object::new();
            set(&out, "plate", captured.plate);
            set(&out, "exposure", captured.exposure);
            Ok(out.into())
        })
    }

    /// Rebuilds the layers from the slots of a playback cache entry (as capture takes them) and composites them to the canvas when the engine has one, with the view of the last render.
    /// `plate` says whether the entry holds a plate layer, `number` is its frame number (the scene's when undefined), `gains` the gains of the starburst, glare, contamination, and edge scatter slots in the pattern layer, and `sensor` the bytes ScenePacker.presentStages returned for the entry's emitters, or undefined when the scene's emitters are the entry's.
    /// Returns false, drawing nothing, while no scene is set or a call that awaits the GPU is running.
    pub fn present(&self, slots: js_sys::Array, plate: bool, number: Option<f64>, gains: Vec<f64>, sensor: Option<Vec<u8>>) -> Result<bool, JsValue> {
        let inner = &self.inner;
        if let Some(lost) = inner.lost() {
            return Err(thrown(lost));
        }
        let view = inner.view.borrow().clone();
        let mut slot = inner.engine.borrow_mut();
        let Some(engine) = slot.as_mut().filter(|e| e.scene().is_some()) else { return Ok(false) };
        if let Some(frame) = inner.frame.get() {
            engine.set_frame(frame);
        }
        engine.set_display_host(inner.host.get());
        let sensor: Option<lensed_pack::scene::Stages> = sensor.map(lensed_pack::scene::tables_from_bytes).transpose().map_err(thrown)?;
        let number = number.filter(|n| n.is_finite()).map(|n| n.max(0.0) as u32).unwrap_or_else(|| engine.scene().map_or(0, |s| s.frame));
        let mut g = [0.0; 4];
        for (place, value) in g.iter_mut().zip(&gains) {
            *place = if value.is_finite() { *value } else { 0.0 };
        }
        let frame = PresentFrame { plate, number, gains: g, sensor: sensor.as_ref().and_then(|s| s.sensor_stage.as_ref()) };
        let (result, caught) = scoped(&inner.gpu, || {
            cache_slots(&inner.gpu, &slots).and_then(|slots| match canvas_texture(inner) {
                Some(t) => {
                    let r = engine.present(&view, Some(&t.texture), &slots, &frame);
                    inner.gpu.queue.present(t);
                    r
                }
                None => engine.present(&view, None, &slots, &frame),
            })
        });
        let reporter = inner.clone();
        spawn_local(async move {
            if let Some(e) = caught.await {
                reporter.report(format!("GPU error: {e}"));
            }
        });
        result.map(|()| true).map_err(thrown)
    }

    /// Resolves when the GPU has finished the submitted work.
    pub fn done(&self) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            let scopes = Scopes::push(&inner.gpu)?;
            let result = inner.gpu.done().await;
            inner.finish(scopes, result).await?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Draws the scene and resolves to the composited linear frame {width, height, data: Float32Array}, with `exposure` stops on the primary, ghost, and pattern layers.
    /// With `presented` the layers are read as the last render or present left them, without drawing them again.
    pub fn readback(&self, exposure: f64, presented: Option<bool>) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            let scopes = Scopes::push(&inner.gpu)?;
            let mut engine = inner.take()?;
            engine.set_view(&inner.view.borrow());
            if let Some(frame) = inner.frame.get() {
                engine.set_frame(frame);
            }
            let result = if presented == Some(true) { engine.readback_presented_async(exposure).await } else { engine.readback_async(exposure).await };
            inner.put(engine);
            let image = inner.finish(scopes, result).await?;
            let out = js_sys::Object::new();
            set(&out, "width", image.width);
            set(&out, "height", image.height);
            set(&out, "data", js_sys::Float32Array::from(image.data.as_slice()));
            Ok(out.into())
        })
    }

    /// Draws the scene once and resolves to the layers the request names, in the shape of docs/ENGINE.md; `request_json` is the request as JSON text.
    /// A layer's data is a Uint8Array of its float32 values, or its float16 values when the request asks for half.
    #[wasm_bindgen(js_name = renderLayers)]
    pub fn render_layers(&self, request_json: &str) -> js_sys::Promise {
        let request = layer_request(request_json);
        let inner = self.inner.clone();
        future_to_promise(async move {
            let request = request.map_err(thrown)?;
            let scopes = Scopes::push(&inner.gpu)?;
            let mut engine = inner.take()?;
            let result = engine.read_layers_async(&request).await;
            inner.put(engine);
            let layers = inner.finish(scopes, result).await?;
            Ok(layer_set(layers).into())
        })
    }

    /// The counts of the scene and the last frame as JSON text.
    pub fn stats(&self) -> String {
        self.inner.stats()
    }

    /// Sets the function a GPU error of a drawn frame is handed to, as an Error.
    #[wasm_bindgen(js_name = setErrorHandler)]
    pub fn set_error_handler(&self, handler: Option<js_sys::Function>) {
        *self.inner.on_error.borrow_mut() = handler;
    }

    /// The GPUDevice the engine draws with.
    pub fn device(&self) -> JsValue {
        self.inner.gpu.device.as_webgpu().map_or(JsValue::UNDEFINED, |d| {
            let value: &JsValue = d.as_ref();
            value.clone()
        })
    }

    /// Destroys the engine's GPU textures and buffers and drops the engine; the shared device stays for the other engines.
    pub fn dispose(&self) {
        if let Some(mut engine) = self.inner.engine.borrow_mut().take() {
            engine.release_resources();
        }
        self.inner.canvas.borrow_mut().take();
    }

    /// Makes a GPU fault for the tests of the error paths: "validation" inside an awaited call, "uncaptured" outside any scope, and "lost" destroys the shared device.
    #[wasm_bindgen(js_name = debugFault)]
    pub fn debug_fault(&self, kind: &str) -> js_sys::Promise {
        let inner = self.inner.clone();
        let kind = kind.to_string();
        future_to_promise(async move {
            // A texture wider than the device allows is a validation error.
            let too_wide = [inner.gpu.limits.max_texture_dimension_2d + 1, 1];
            let usage = wgpu::TextureUsages::TEXTURE_BINDING;
            match kind.as_str() {
                "validation" => {
                    let scopes = Scopes::push(&inner.gpu)?;
                    let _ = inner.gpu.texture("fault", too_wide, wgpu::TextureFormat::Rgba8Unorm, usage);
                    inner.finish(scopes, Ok(())).await?;
                }
                "uncaptured" => {
                    let _ = inner.gpu.texture("fault", too_wide, wgpu::TextureFormat::Rgba8Unorm, usage);
                }
                "lost" => inner.gpu.device.destroy(),
                other => return Err(thrown(format!("debugFault: unknown fault {other}"))),
            }
            Ok(JsValue::UNDEFINED)
        })
    }
}

// The LayerRequest of a renderLayers request object given as JSON text: a true request key per layer, beauty, perGhost ("all", a list of ghost ids, or null), half, and frame.
fn layer_request(json: &str) -> Result<LayerRequest, lensed_gpu::Error> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| lensed_gpu::Error::new(format!("renderLayers: invalid request: {e}")))?;
    let object = v.as_object().ok_or_else(|| lensed_gpu::Error::new("renderLayers: the request must be an object"))?;
    let mut request = LayerRequest::default();
    for (key, value) in object {
        match key.as_str() {
            "beauty" => request.beauty = value.as_bool().unwrap_or(false),
            "half" => request.half = value.as_bool().unwrap_or(false),
            "frame" => request.frame = value.as_f64().filter(|f| f.is_finite()).map(|f| f as u32),
            "perGhost" => {
                request.per_ghost = match value {
                    serde_json::Value::String(s) if s == "all" => PerGhost::All,
                    serde_json::Value::Array(ids) => PerGhost::Ids(ids.iter().filter_map(|i| i.as_str().map(str::to_string)).collect()),
                    _ => PerGhost::None,
                }
            }
            flag => {
                if value.as_bool() == Some(true) {
                    request.flags.push(flag.to_string());
                }
            }
        }
    }
    Ok(request)
}

// The result object of renderLayers.
fn layer_set(layers: lensed_gpu::LayerSet) -> js_sys::Object {
    let out = js_sys::Object::new();
    set(&out, "width", layers.width);
    set(&out, "height", layers.height);
    set(&out, "ghostWidth", layers.ghost_width);
    set(&out, "ghostHeight", layers.ghost_height);
    set(&out, "half", layers.half);
    set(&out, "passes", layers.passes);
    let ms = js_sys::Object::new();
    set(&ms, "encode", layers.encode_ms);
    set(&ms, "gpu", layers.gpu_ms);
    set(&out, "ms", ms);
    let list = js_sys::Array::new();
    for l in layers.layers {
        let layer = js_sys::Object::new();
        set(&layer, "key", l.key.as_str());
        if let Some(id) = &l.id {
            set(&layer, "id", id.as_str());
        }
        set(&layer, "width", l.width);
        set(&layer, "height", l.height);
        set(&layer, "empty", l.empty);
        let data = match &l.data {
            None => JsValue::NULL,
            Some(d) if l.half => {
                let bytes: Vec<u8> = d.iter().flat_map(|v| half::f16::from_f32(*v).to_le_bytes()).collect();
                js_sys::Uint8Array::from(bytes.as_slice()).into()
            }
            Some(d) => js_sys::Uint8Array::from(bytemuck::cast_slice::<f32, u8>(d)).into(),
        };
        set(&layer, "data", data);
        list.push(&layer);
    }
    set(&out, "layers", list);
    out
}

/// Packs scenes for an engine on another thread: the scene parts go in, and the bytes WebEngine.setPacked takes come out.
#[wasm_bindgen]
pub struct ScenePacker {
    state: SceneState,
}

#[wasm_bindgen]
impl ScenePacker {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ScenePacker {
        ScenePacker { state: SceneState::default() }
    }

    /// Sets parts of the scene, as WebEngine.setScene takes them.
    pub fn set(&mut self, rig_json: Option<String>, emitters_json: Option<String>, plate: JsValue, frame: Option<f64>) -> Result<(), JsValue> {
        self.state.set(rig_json.as_deref(), emitters_json.as_deref(), &plate, frame).map_err(thrown)
    }

    /// Sets the draft settings as JSON text, or full quality with undefined.
    #[wasm_bindgen(js_name = setDraft)]
    pub fn set_draft(&mut self, settings_json: Option<String>) -> Result<(), JsValue> {
        self.state.set_draft(settings_json.as_deref()).map_err(thrown)
    }

    /// Keeps the image of texture path `path` from its width by height pixels of 8 bit RGBA (a Uint8Array, rows top first), as the Rec. 709 luma of the values over 255.
    #[wasm_bindgen(js_name = setImage)]
    pub fn set_image(&mut self, path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), JsValue> {
        self.state.set_image(path, width, height, rgba).map_err(thrown)
    }

    /// The texture paths the enabled components of the rig as set name, without repeats.
    #[wasm_bindgen(js_name = texturePaths)]
    pub fn texture_paths(&self) -> Vec<String> {
        self.state.texture_paths()
    }

    /// Sets the stops added to render.exposure for ghosts.minEnergy culling.
    #[wasm_bindgen(js_name = setCullHeadroom)]
    pub fn set_cull_headroom(&mut self, stops: f64) {
        self.state.set_cull_headroom(stops);
    }

    /// The on axis energy of each ghost of the last scene packed, as JSON text: {id: energy}.
    pub fn energies(&mut self) -> Result<String, JsValue> {
        self.state.energies().map_err(thrown)
    }

    /// The rim loss ledger of the first `count` emitters of the last scene packed, as JSON text: a list of {emitter, fieldDeg, direct, ghosts, iris, complete}.
    #[wasm_bindgen(js_name = rimLoss)]
    pub fn rim_loss(&mut self, count: usize) -> Result<String, JsValue> {
        self.state.rim_loss(count).map_err(thrown)
    }

    /// The tables a capture draws the post stages named in `names` from, for the last scene packed, as the bytes WebEngine.capture takes; undefined when the scene's own tables serve every one.
    #[wasm_bindgen(js_name = captureStages)]
    pub fn capture_stages(&mut self, names: Vec<String>) -> Result<Option<Vec<u8>>, JsValue> {
        self.state.capture_stages(&names).map_err(thrown)
    }

    /// The sensor stage tables of the last scene packed with the emitters of a playback cache entry (JSON text) at its frame number, as the bytes WebEngine.present takes.
    #[wasm_bindgen(js_name = presentStages)]
    pub fn present_stages(&mut self, emitters_json: &str, frame: f64) -> Result<Vec<u8>, JsValue> {
        self.state.present_stages(emitters_json, frame).map_err(thrown)
    }

    /// What a present reads from the rig of the last scene packed, as JSON text: the gain of the starburst, glare, contamination, and edgeScatter layers (0 while its section is off), and whether the halation is on.
    #[wasm_bindgen(js_name = presentSettings)]
    pub fn present_settings(&self) -> Result<String, JsValue> {
        self.state.present_settings().map_err(thrown)
    }

    /// The number of emitters of the scene.
    #[wasm_bindgen(js_name = emitterCount)]
    pub fn emitter_count(&self) -> usize {
        self.state.emitter_count()
    }

    /// The rim loss ledger entry of emitter `index` of the last scene packed, as JSON text: {emitter, fieldDeg, direct, ghosts, iris, complete}, or null for an emitter without one.
    #[wasm_bindgen(js_name = rimLossAt)]
    pub fn rim_loss_at(&mut self, index: usize) -> Result<String, JsValue> {
        self.state.rim_loss_at(index).map_err(thrown)
    }

    /// Sets whether the probes of every path but the direct one are left to probe jobs, which ProbeTracer runs in other Workers.
    #[wasm_bindgen(js_name = deferProbes)]
    pub fn defer_probes(&mut self, on: bool) {
        self.state.defer_probes(on);
    }

    /// True when the last pack placed a path from a probe that has not arrived; a pack after the probe jobs have landed gives the settled scene.
    pub fn provisional(&self) -> bool {
        self.state.provisional()
    }

    /// The next probe job of the last scene packed: {id, lens, k, from, to, input}, with `lens` the key of the rig the job is traced with and `input` a Uint8Array or undefined; undefined when no job is left to hand out.
    #[wasm_bindgen(js_name = nextProbeJob)]
    pub fn next_probe_job(&mut self) -> JsValue {
        let Some(job) = self.state.next_probe_job() else { return JsValue::UNDEFINED };
        let out = js_sys::Object::new();
        set(&out, "id", job.id);
        set(&out, "lens", job.lens.as_str());
        set(&out, "k", job.k as f64);
        set(&out, "from", job.from as f64);
        set(&out, "to", job.to as f64);
        if let Some(input) = job.input {
            set(&out, "input", js_sys::Uint8Array::from(input.as_slice()));
        }
        out.into()
    }

    /// The rig, as JSON text, that the jobs of lens key `lens` are traced with.
    #[wasm_bindgen(js_name = probeRig)]
    pub fn probe_rig(&self, lens: &str) -> Option<String> {
        self.state.probe_rig(lens)
    }

    /// Enters the bytes ProbeTracer.trace returned for job `id`, or gives the job back with undefined.
    /// Returns true when the scene of the last pack reads the probes, so packing again refines it.
    #[wasm_bindgen(js_name = insertProbes)]
    pub fn insert_probes(&mut self, id: u32, bytes: Option<Vec<u8>>) -> Result<bool, JsValue> {
        self.state.insert_probes(id, bytes.as_deref()).map_err(thrown)
    }

    /// The next job for a table the last pack drew without, for ProbeTracer.stage: {kind, id, rig, lambdas, bucket, lamp}, with the rig as JSON text.
    /// `kind` is "starburst" (a starburst pattern at the wavelengths `lambdas`, a Float64Array: the iris pattern, with `lamp` the iris pattern of that lamp spectrum, or with `bucket` [spectrum, k, b] that field bucket), "contamination" (the lens contamination model), "lensBlur" (the lens blur atlas), or "glare" (the glare kernel of the geometry `lambdas` holds, with no rig).
    /// Undefined when the scene waits for none, or every job is out.
    #[wasm_bindgen(js_name = nextStageJob)]
    pub fn next_stage_job(&mut self) -> Result<JsValue, JsValue> {
        let out = js_sys::Object::new();
        if let Some((id, geometry)) = self.state.next_kernel_job() {
            set(&out, "kind", "glare");
            set(&out, "id", id);
            set(&out, "lambdas", js_sys::Float64Array::from(geometry.as_slice()));
            return Ok(out.into());
        }
        if let Some((id, rig)) = self.state.next_model_job().map_err(thrown)? {
            set(&out, "kind", "contamination");
            set(&out, "id", id);
            set(&out, "rig", rig.as_str());
            return Ok(out.into());
        }
        if let Some((id, rig)) = self.state.next_atlas_job().map_err(thrown)? {
            set(&out, "kind", "lensBlur");
            set(&out, "id", id);
            set(&out, "rig", rig.as_str());
            return Ok(out.into());
        }
        let Some((job, rig)) = self.state.next_pattern_job().map_err(thrown)? else { return Ok(JsValue::UNDEFINED) };
        set(&out, "kind", "starburst");
        set(&out, "id", job.id);
        set(&out, "rig", rig.as_str());
        set(&out, "lambdas", js_sys::Float64Array::from(job.lambdas.as_slice()));
        if let Some((sp, k, b)) = job.bucket {
            set(&out, "bucket", js_sys::Array::of3(&JsValue::from_f64(sp as f64), &JsValue::from_f64(k as f64), &JsValue::from_f64(b as f64)));
        }
        if let Some(sp) = job.lamp {
            set(&out, "lamp", sp as f64);
        }
        Ok(out.into())
    }

    /// Keeps the bytes ProbeTracer.stage returned for job `id` of kind `kind`, or forgets the job with undefined; true when packing again draws from the table.
    #[wasm_bindgen(js_name = insertStageJob)]
    pub fn insert_stage_job(&mut self, kind: &str, id: u32, bytes: Option<Vec<u8>>) -> Result<bool, JsValue> {
        match kind {
            "lensBlur" => self.state.insert_atlas(id, bytes.as_deref()).map_err(thrown),
            "contamination" => self.state.insert_model(id, bytes.as_deref()).map_err(thrown),
            "glare" => self.state.insert_kernel(id, bytes.as_deref()).map_err(thrown),
            _ => self.state.insert_pattern(id, bytes.as_deref()).map_err(thrown),
        }
    }

    /// The probe jobs handed out that have not come back.
    #[wasm_bindgen(js_name = probeJobs)]
    pub fn probe_jobs(&self) -> usize {
        self.state.probe_jobs()
    }

    /// Traces `count` paths of the rim loss ledger of emitter `index` from position `from` of its path list; true while paths are left, and rimLossAt then reads what was traced.
    #[wasm_bindgen(js_name = rimLossWarm)]
    pub fn rim_loss_warm(&mut self, index: usize, from: usize, count: usize) -> Result<bool, JsValue> {
        self.state.rim_loss_warm(index, from, count).map_err(thrown)
    }

    /// True when the rig's flicker section is on.
    pub fn flicker(&self) -> bool {
        self.state.flicker()
    }

    /// "full", "draft", or "real": the quality of the next pack.
    pub fn quality(&self) -> String {
        self.state.quality().to_string()
    }

    /// Panics with `message` while the packer is borrowed, as a fault of the packer does, for the check of the pack Worker's recovery (the "panic" fault of wasmPackWorker.js).
    #[wasm_bindgen(js_name = debugPanic)]
    pub fn debug_panic(&mut self, message: &str) {
        panic!("{message}");
    }

    /// Forgets which tables the engine holds, so the next bytes pack returns carry every table; for an engine that failed to read the last ones.
    #[wasm_bindgen(js_name = forgetSent)]
    pub fn forget_sent(&mut self) {
        self.state.forget_sent();
    }

    /// Packs the scene and returns its bytes, or undefined while no rig is set.
    /// A table is left out of the bytes when the last returned bytes carried it: WebEngine.setPacked of one engine takes every one in order.
    pub fn pack(&mut self) -> Result<Option<Vec<u8>>, JsValue> {
        let Some(scene) = self.state.pack().map_err(thrown)? else { return Ok(None) };
        self.state.transport(scene).map(Some).map_err(thrown)
    }
}

impl Default for ScenePacker {
    fn default() -> Self {
        ScenePacker::new()
    }
}

/// Traces probe jobs in a Worker: the field probes ScenePacker leaves to jobs while deferProbes is on.
#[wasm_bindgen]
pub struct ProbeTracer {
    lenses: HashMap<String, lensed_pack::probes::ProbeTracer>,
    // The texture images ScenePacker holds, which the starburst patterns of lens contamination read.
    images: lensed_pack::TextureImages,
    // The rig of the last field bucket job, as text and parsed, with its coverage grids by radial bucket.
    field: Option<(String, lensed_core::Rig, HashMap<i64, lensed_pack::stages::starburst::CutGrid>)>,
}

#[wasm_bindgen]
impl ProbeTracer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ProbeTracer {
        ProbeTracer { lenses: HashMap::new(), images: Default::default(), field: None }
    }

    /// Keeps the image of texture path `path`, as ScenePacker.setImage takes it.
    #[wasm_bindgen(js_name = setImage)]
    pub fn set_image(&mut self, path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), JsValue> {
        let image = lensed_pack::GrayImage::from_rgba8(width, height, rgba).map_err(thrown)?;
        self.images.insert(path, image);
        Ok(())
    }

    /// Registers the rig (JSON text, as ScenePacker.probeRig returns it) of lens key `lens`.
    pub fn lens(&mut self, lens: String, rig_json: &str) -> Result<(), JsValue> {
        let rig = lensed_core::Rig::from_json(rig_json).map_err(thrown)?;
        self.lenses.insert(lens, lensed_pack::probes::ProbeTracer::for_rig(&rig).map_err(thrown)?);
        Ok(())
    }

    /// Forgets lens key `lens`.
    #[wasm_bindgen(js_name = dropLens)]
    pub fn drop_lens(&mut self, lens: &str) {
        self.lenses.remove(lens);
    }

    /// Runs a job of ScenePacker.nextStageJob on a rig (JSON text) and returns the bytes ScenePacker.insertStageJob takes: the lens blur atlas for kind "lensBlur", the lens contamination model for "contamination", the glare kernel of the geometry in `lambdas` for "glare", else a starburst pattern at `lambdas`, the iris pattern, with `lamp` the iris pattern of that lamp spectrum, or with `bucket` ([spectrum, k, b]) that field bucket.
    pub fn stage(
        &mut self,
        kind: &str,
        rig_json: Option<String>,
        lambdas: Option<Vec<f64>>,
        bucket: Option<Vec<f64>>,
        lamp: Option<f64>,
    ) -> Result<Vec<u8>, JsValue> {
        if kind == "glare" {
            return lensed_pack::stages::glare::kernel_job(&lambdas.unwrap_or_default()).map_err(thrown);
        }
        let rig_json = rig_json.unwrap_or_default();
        let rig_json = rig_json.as_str();
        if kind == "lensBlur" {
            let rig = lensed_core::Rig::from_json(rig_json).map_err(thrown)?;
            return lensed_pack::stages::lens_blur::atlas_job(&rig).map_err(thrown);
        }
        if kind == "contamination" {
            let rig = lensed_core::Rig::from_json(rig_json).map_err(thrown)?;
            return lensed_pack::stages::contamination::model_job(&rig, &self.images).map_err(thrown);
        }
        let lambdas = lambdas.unwrap_or_default();
        if let Some(sp) = lamp {
            let rig = lensed_core::Rig::from_json(rig_json).map_err(thrown)?;
            return lensed_pack::stages::starburst::lamp_job(&rig, &self.images, &lambdas, sp as usize).map_err(thrown);
        }
        let Some(bucket) = bucket else {
            let rig = lensed_core::Rig::from_json(rig_json).map_err(thrown)?;
            return lensed_pack::stages::starburst::texture_job(&rig, &self.images, &lambdas).map_err(thrown);
        };
        if bucket.len() != 3 {
            return Err(thrown("starburst job: a bucket is [spectrum, k, b]"));
        }
        if self.field.as_ref().is_none_or(|(text, ..)| text != rig_json) {
            self.field = Some((rig_json.to_string(), lensed_core::Rig::from_json(rig_json).map_err(thrown)?, HashMap::new()));
        }
        let (_, rig, grids) = self.field.as_mut().expect("the rig of the job");
        lensed_pack::stages::starburst::field_job(rig, &self.images, &lambdas, bucket[0] as usize, bucket[1] as i64, bucket[2] as usize, grids).map_err(thrown)
    }

    /// Traces paths `from` to `to` - 1 of field bucket `k` for lens key `lens` and returns the bytes ScenePacker.insertProbes takes; `input` is the job's input, or undefined.
    pub fn trace(&self, lens: &str, k: f64, from: usize, to: usize, input: Option<Vec<u8>>) -> Result<Vec<u8>, JsValue> {
        let tracer = self.lenses.get(lens).ok_or_else(|| thrown(format!("probe job: lens {lens} is not registered")))?;
        tracer.trace(k as i64, from, to, input.as_deref()).map_err(thrown)
    }
}

impl Default for ProbeTracer {
    fn default() -> Self {
        ProbeTracer::new()
    }
}
