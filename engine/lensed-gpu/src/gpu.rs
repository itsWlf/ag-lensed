// Device acquisition and small wgpu helpers shared by the stages.
// The device takes the float32-blendable feature when the adapter has it, as host/web/gpu/device.js does; layers then accumulate in rgba32float, and otherwise in rgba16float with the ghost and pattern layers pre-scaled (FP16_GHOST_PRESCALE).

use crate::Error;
use wgpu::util::DeviceExt;

// Ghost and pattern layer pre-scale on the rgba16float path.
pub const FP16_GHOST_PRESCALE: f32 = 256.0;

// Parts of a frame (Gpu::part) the GPU may hold at once with a budget of 3 GiB or more; below it, 1.
pub const PARTS_IN_FLIGHT: usize = 2;

// The usage of every scratch texture of the pool, one set so textures of one size and format serve every stage that lends them.
pub const SCRATCH_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

// Instances of one draw of a stage that draws an instance per emitter, halo, or splat, between which the stage submits (Gpu::part).
pub const INSTANCES_PER_PART: u32 = 64;

// The instance range `range` cut into parts of INSTANCES_PER_PART, at least one part.
pub fn instance_parts(range: std::ops::Range<u32>) -> Vec<std::ops::Range<u32>> {
    if range.end <= range.start {
        return vec![range];
    }
    (range.start..range.end).step_by(INSTANCES_PER_PART as usize).map(|a| a..(a + INSTANCES_PER_PART).min(range.end)).collect()
}

// Stride of per chunk uniform and indirect argument slots, the WebGPU minimum offset alignment.
pub const SLOT_BYTES: u64 = 256;

// Options of device creation.
#[derive(Clone, Debug, Default)]
pub struct DeviceOptions {
    // Leaves out float32-blendable even when the adapter has it, which exercises the rgba16float path.
    pub force_f16: bool,
}

// The device, its queue, and the layer format the engine accumulates in.
pub struct Gpu {
    // The instance and adapter the device came from, which a canvas surface is made and configured with.
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: wgpu::AdapterInfo,
    pub limits: wgpu::Limits,
    pub float32_blendable: bool,
    pub layer_format: wgpu::TextureFormat,
    pub ghost_pre_scale: f32,
    // True when the device takes timestamp queries between passes, which it asks for only while profiling is on (lensed_core::profile).
    pub timestamps: bool,
    // The textures and buffers made through this Gpu and not released, and those retired until the next submit.
    ledger: Ledger,
    // The shader modules, layouts, and pipelines made on this device, shared by every Gpu on it (Gpu::with_own_ledger).
    made: std::sync::Arc<Made>,
    // Set by the device lost callback; shared by every Gpu on the device, and apart from `made` so the callback the device holds does not hold the device's own objects.
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

// Errors the GPU work of a closure raised, caught on its thread by error scopes instead of the uncaptured error handler (Gpu::catch_errors).
#[derive(Clone, Debug, Default)]
pub struct Caught {
    pub out_of_memory: Option<String>,
    pub validation: Option<String>,
}

// Values made once per key and shared: the first caller of a key makes the value, later callers of that key get a clone of it.
// The map's lock is held only to find or add the key's cell, never while a value is made, so callers of other keys make theirs at the same time and a caller of the same key waits on that cell alone.
// A panic while a value is made leaves the cell empty, and the next caller of the key makes it again.
struct Memo<K, V>(std::sync::Mutex<std::collections::HashMap<K, std::sync::Arc<std::sync::OnceLock<V>>>>);

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Memo(std::sync::Mutex::new(std::collections::HashMap::new()))
    }
}

impl<K: std::hash::Hash + Eq, V: Clone> Memo<K, V> {
    // In a browser every call makes its object, and nothing is shared.
    fn get(&self, key: K, make: impl FnOnce() -> V) -> V {
        #[cfg(target_family = "wasm")]
        {
            let _ = key;
            make()
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let cell = self.0.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone();
            cell.get_or_init(make).clone()
        }
    }

    fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).values().filter(|c| c.get().is_some()).count()
    }
}

// Key of a render pipeline: its label, layout, module, entry points, target format, blend, topology, and override constants by their bits.
type RenderKey = (
    String,
    Option<wgpu::PipelineLayout>,
    wgpu::ShaderModule,
    String,
    String,
    wgpu::TextureFormat,
    Option<wgpu::BlendState>,
    wgpu::PrimitiveTopology,
    Vec<(String, u64)>,
);

// The shader modules, bind group layouts, pipeline layouts, and pipelines made on one device, each keyed by everything its descriptor holds.
// Modules are keyed by their WGSL text, and layouts and pipelines by the objects they are made from, which are themselves made once; equal descriptors therefore give the same object, compiled once.
// The values are wgpu handles of one device, so the set goes with the device: a Gpu on a new device starts an empty one.
#[derive(Default)]
struct Made {
    modules: Memo<(String, String), wgpu::ShaderModule>,
    layouts: Memo<(String, Vec<wgpu::BindGroupLayoutEntry>), wgpu::BindGroupLayout>,
    pipeline_layouts: Memo<(String, Vec<wgpu::BindGroupLayout>), wgpu::PipelineLayout>,
    computes: Memo<(String, Option<wgpu::PipelineLayout>, wgpu::ShaderModule, String), wgpu::ComputePipeline>,
    renders: Memo<RenderKey, wgpu::RenderPipeline>,
}

// The textures and buffers made through the helpers of one Gpu and not released, which Gpu::release_all destroys, and those Gpu::retire set aside.
// `held` is kept in a browser alone, where dropping a wgpu resource frees nothing until the page collects its JavaScript object; natively the last handle dropped frees the resource.
#[derive(Default)]
struct Ledger {
    #[cfg(target_family = "wasm")]
    held: std::sync::Mutex<(std::collections::HashSet<wgpu::Texture>, std::collections::HashSet<wgpu::Buffer>)>,
    retired: std::sync::Mutex<(Vec<wgpu::Texture>, Vec<wgpu::Buffer>)>,
    // The index of the last submission made through this Gpu, which a wait of this Gpu waits for instead of for every engine's work on a shared device.
    #[cfg(not(target_family = "wasm"))]
    last: std::sync::Mutex<Option<wgpu::SubmissionIndex>>,
    // Textures and buffers made through this Gpu, and their bytes, since it was made (Gpu::made_bytes).
    made: std::sync::atomic::AtomicU64,
    made_bytes: std::sync::atomic::AtomicU64,
    // The budget a strict check holds creations to (budget::STRICT_VAR), 0 for none.
    strict: std::sync::atomic::AtomicU64,
    // The scratch textures of the stages (pool.rs).
    pool: std::sync::Mutex<crate::pool::Pool<wgpu::Texture>>,
    // The submissions of Gpu::part the GPU may not have finished, oldest first, and how many it may hold (0 takes PARTS_IN_FLIGHT).
    #[cfg(not(target_family = "wasm"))]
    parts: std::sync::Mutex<std::collections::VecDeque<wgpu::SubmissionIndex>>,
    in_flight: std::sync::atomic::AtomicUsize,
}

// One texture or buffer of a Resource.
pub enum Item<'a> {
    Texture(&'a wgpu::Texture),
    Buffer(&'a wgpu::Buffer),
}

// Textures and buffers that Gpu::release destroys and Gpu::retire sets aside.
pub trait Resource {
    fn each(&self, f: &mut dyn FnMut(Item));
}

impl Resource for wgpu::Texture {
    fn each(&self, f: &mut dyn FnMut(Item)) {
        f(Item::Texture(self));
    }
}

impl Resource for wgpu::Buffer {
    fn each(&self, f: &mut dyn FnMut(Item)) {
        f(Item::Buffer(self));
    }
}

impl<T: Resource> Resource for Option<T> {
    fn each(&self, f: &mut dyn FnMut(Item)) {
        if let Some(r) = self {
            r.each(f);
        }
    }
}

impl<T: Resource> Resource for [T] {
    fn each(&self, f: &mut dyn FnMut(Item)) {
        for r in self {
            r.each(f);
        }
    }
}

impl<T: Resource> Resource for Vec<T> {
    fn each(&self, f: &mut dyn FnMut(Item)) {
        self.as_slice().each(f);
    }
}

// Textures and buffers a stage made for one state, which it releases with the state.
#[derive(Default)]
pub struct Held {
    pub textures: Vec<wgpu::Texture>,
    pub buffers: Vec<wgpu::Buffer>,
}

impl Held {
    // Keeps a texture in the set and returns it.
    pub fn texture(&mut self, t: wgpu::Texture) -> wgpu::Texture {
        self.textures.push(t.clone());
        t
    }

    // Keeps a buffer in the set and returns it.
    pub fn buffer(&mut self, b: wgpu::Buffer) -> wgpu::Buffer {
        self.buffers.push(b.clone());
        b
    }
}

impl Resource for Held {
    fn each(&self, f: &mut dyn FnMut(Item)) {
        self.textures.each(f);
        self.buffers.each(f);
    }
}

// The key of a shared device: the backend bits, whether float16 layers are forced, and whether profiling is on.
#[cfg(not(target_family = "wasm"))]
type DeviceKey = (u32, bool, bool);

// The devices engines share, one per backend set, float32 blending, and timestamp choice, held while an engine uses them.
// Several devices created at once in one process deadlocked on Vulkan and on DirectX 12, so engines share one device and the lock makes one at a time.
#[cfg(not(target_family = "wasm"))]
static SHARED: std::sync::Mutex<Vec<(DeviceKey, std::sync::Weak<Gpu>)>> = std::sync::Mutex::new(Vec::new());

// A function run around each wait on the GPU.
#[cfg(target_family = "wasm")]
type YieldHook = std::rc::Rc<dyn Fn(bool)>;

// The function a browser host runs around each wait of this thread on the GPU (Gpu::map_wait and Gpu::done): with true right before the wait yields to the page, and with false when it resumes.
#[cfg(target_family = "wasm")]
thread_local! {
    static YIELD_HOOK: std::cell::RefCell<Option<YieldHook>> = const { std::cell::RefCell::new(None) };
}

// Sets the function run around each wait on the GPU, or clears it with None.
#[cfg(target_family = "wasm")]
pub fn set_yield_hook(hook: Option<YieldHook>) {
    YIELD_HOOK.with(|h| *h.borrow_mut() = hook);
}

#[cfg(target_family = "wasm")]
fn yielding(on: bool) {
    let hook = YIELD_HOOK.with(|h| h.borrow().clone());
    if let Some(hook) = hook {
        hook(on);
    }
}

// Environment variable naming the backends the engine may use, a comma separated list of vulkan, dx12, metal, and gl.
pub const BACKEND_VAR: &str = "LENSED_BACKEND";

// The backends named by LENSED_BACKEND, None when it is unset or empty.
pub fn env_backends() -> Result<Option<wgpu::Backends>, Error> {
    let Ok(value) = std::env::var(BACKEND_VAR) else { return Ok(None) };
    if value.trim().is_empty() {
        return Ok(None);
    }
    parse_backends(&value).map(Some)
}

// A comma separated list of backend names (vulkan or vk, dx12 or d3d12, metal or mtl, gl or gles or opengl) as wgpu backends.
pub fn parse_backends(list: &str) -> Result<wgpu::Backends, Error> {
    let mut backends = wgpu::Backends::empty();
    for name in list.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) {
        backends |= match name.as_str() {
            "vulkan" | "vk" => wgpu::Backends::VULKAN,
            "dx12" | "d3d12" => wgpu::Backends::DX12,
            "metal" | "mtl" => wgpu::Backends::METAL,
            "gl" | "gles" | "opengl" => wgpu::Backends::GL,
            _ => return Err(Error::new(format!("{BACKEND_VAR}: unknown backend '{name}', expected vulkan, dx12, metal, or gl"))),
        };
    }
    if backends.is_empty() {
        return Err(Error::new(format!("{BACKEND_VAR}: no backend named")));
    }
    Ok(backends)
}

// An instance on `backends`, with the DXC compiler for DirectX 12 when it is found and WGPU_DX12_COMPILER does not choose a compiler.
// FXC, the DirectX 12 default, cannot compile response.wgsl.
fn instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = backends;
    // A texture or buffer that would take the process past 95 percent of the memory the operating system budgets it fails with an out of memory error (DirectX 12, and Vulkan with VK_EXT_memory_budget), instead of paging; the engine's own budget (budget.rs) stays well under it.
    desc.memory_budget_thresholds = wgpu::MemoryBudgetThresholds { for_resource_creation: Some(95), for_device_loss: None };
    if std::env::var_os("WGPU_DX12_COMPILER").is_none() {
        if let Some(dxc) = find_dxc() {
            desc.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::DynamicDxc { dxc_path: dxc.to_string_lossy().into_owned() };
        }
    }
    wgpu::Instance::new(desc)
}

// The backends the engine may use: LENSED_BACKEND when set, else WGPU_BACKEND when set, else every backend in wgpu's adapter order.
pub fn allowed_backends() -> Result<wgpu::Backends, Error> {
    Ok(env_backends()?.or_else(wgpu::Backends::from_env).unwrap_or(wgpu::Backends::all()))
}

// Each of Vulkan, DirectX 12, and Metal that is allowed and has an adapter on this machine, for tests that run on every backend.
pub fn available_backends() -> Result<Vec<wgpu::Backends>, Error> {
    let allowed = allowed_backends()?;
    #[allow(unused_mut)]
    let mut found = Vec::new();
    for b in [wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::METAL] {
        #[cfg(not(target_family = "wasm"))]
        if allowed.contains(b) && !pollster::block_on(instance(b).enumerate_adapters(b)).is_empty() {
            found.push(b);
        }
        #[cfg(target_family = "wasm")]
        let _ = (b, allowed);
    }
    Ok(found)
}

impl Gpu {
    // Requests a high performance adapter and a device with the adapter's limits and float32-blendable when present.
    // The backend is the first in wgpu's adapter order among those LENSED_BACKEND (or WGPU_BACKEND) allows.
    #[cfg(not(target_family = "wasm"))]
    pub fn new(options: &DeviceOptions) -> Result<Gpu, Error> {
        Gpu::on_backends(options, None)
    }

    // The device engines share for these options and backends: an existing one while any engine holds it, else a new one made under the lock.
    #[cfg(not(target_family = "wasm"))]
    pub fn shared(options: &DeviceOptions, backends: Option<wgpu::Backends>) -> Result<std::sync::Arc<Gpu>, Error> {
        let backends = match backends {
            Some(b) => b,
            None => allowed_backends()?,
        };
        let key = (backends.bits(), options.force_f16, lensed_core::profile::enabled());
        let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        // A lost device is not handed out again: the engines that still hold it fail, and new engines get a new device.
        shared.retain(|(_, gpu)| gpu.upgrade().is_some_and(|g| !g.is_lost()));
        if let Some(gpu) = shared.iter().find(|(k, _)| *k == key).and_then(|(_, gpu)| gpu.upgrade()) {
            return Ok(gpu);
        }
        let gpu = std::sync::Arc::new(Gpu::on_backends(options, Some(backends))?);
        shared.push((key, std::sync::Arc::downgrade(&gpu)));
        Ok(gpu)
    }

    // As new, on one of `backends` when given.
    #[cfg(not(target_family = "wasm"))]
    pub fn on_backends(options: &DeviceOptions, backends: Option<wgpu::Backends>) -> Result<Gpu, Error> {
        pollster::block_on(Gpu::create(options, backends))
    }

    // Requests the adapter and the device, awaiting each, which a browser needs and a native backend answers at once.
    pub async fn create(options: &DeviceOptions, backends: Option<wgpu::Backends>) -> Result<Gpu, Error> {
        let backends = match backends {
            Some(b) => b,
            None => allowed_backends()?,
        };
        let instance = instance(backends);
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })
            .await
            .map_err(|e| Error::new(format!("no GPU adapter on {backends:?}: {e}")))?;
        let float32_blendable = !options.force_f16 && adapter.features().contains(wgpu::Features::FLOAT32_BLENDABLE);
        let mut features = if float32_blendable { wgpu::Features::FLOAT32_BLENDABLE } else { wgpu::Features::empty() };
        let stamps = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let timestamps = lensed_core::profile::enabled() && adapter.features().contains(stamps);
        if timestamps {
            features |= stamps;
        }
        let limits = adapter.limits();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("lensed"),
                required_features: features,
                required_limits: limits.clone(),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                // The allocator keeps the last block of each memory type when it empties; blocks of 8 to 64 MB (MemoryUsage) leave little held after a trim, where Performance kept up to 256 MB per type.
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|e| Error::new(format!("GPU device request failed: {e}")))?;
        let (layer_format, ghost_pre_scale) =
            if float32_blendable { (wgpu::TextureFormat::Rgba32Float, 1.0) } else { (wgpu::TextureFormat::Rgba16Float, FP16_GHOST_PRESCALE) };
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(not(target_family = "wasm"))]
        {
            let flag = lost.clone();
            device.set_device_lost_callback(move |_, _| flag.store(true, std::sync::atomic::Ordering::Release));
        }
        Ok(Gpu {
            adapter_info: adapter.get_info(),
            instance,
            adapter,
            device,
            queue,
            limits,
            float32_blendable,
            layer_format,
            ghost_pre_scale,
            timestamps,
            ledger: Ledger::default(),
            made: Default::default(),
            lost,
        })
    }

    // True when both are on one device; wgpu's own equality of devices compares ids that two wgpu instances can repeat, and each device here has an instance of its own.
    pub fn same_device(&self, other: &Gpu) -> bool {
        std::sync::Arc::ptr_eq(&self.lost, &other.lost)
    }

    // True once the device is lost (or destroyed); natively only, a browser host watches its device itself.
    pub fn is_lost(&self) -> bool {
        self.lost.load(std::sync::atomic::Ordering::Acquire)
    }

    // Marks the device lost, as its lost callback does; for tests of what engines do with a lost device.
    pub fn mark_lost(&self) {
        self.lost.store(true, std::sync::atomic::Ordering::Release);
    }

    // Runs `f` with an out of memory and a validation error scope pushed on this thread, and returns what `f` returned with the first error each scope caught.
    // Errors raised on other threads are not caught: wgpu keeps error scopes per thread.
    #[cfg(not(target_family = "wasm"))]
    pub fn catch_errors<T>(&self, f: impl FnOnce() -> T) -> (T, Caught) {
        let oom = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let out = f();
        let v = pollster::block_on(validation.pop());
        let o = pollster::block_on(oom.pop());
        (out, Caught { out_of_memory: o.map(|e| e.to_string()), validation: v.map(|e| e.to_string()) })
    }

    // A Gpu on the same device with a ledger of its own, for one engine of the several that share a device.
    pub fn with_own_ledger(&self) -> Gpu {
        Gpu {
            instance: self.instance.clone(),
            adapter: self.adapter.clone(),
            device: self.device.clone(),
            queue: self.queue.clone(),
            adapter_info: self.adapter_info.clone(),
            limits: self.limits.clone(),
            float32_blendable: self.float32_blendable,
            layer_format: self.layer_format,
            ghost_pre_scale: self.ghost_pre_scale,
            timestamps: self.timestamps,
            ledger: Ledger::default(),
            made: self.made.clone(),
            lost: self.lost.clone(),
        }
    }

    // The number of shader modules, bind group layouts, pipeline layouts, and pipelines made on this device so far.
    pub fn made_counts(&self) -> [usize; 5] {
        let m = &self.made;
        [m.modules.len(), m.layouts.len(), m.pipeline_layouts.len(), m.computes.len(), m.renders.len()]
    }

    // Destroys the textures and buffers of `resource`, made through this Gpu, once no command encoder that is still open uses them: work already submitted still reads them.
    pub fn release(&self, resource: &(impl Resource + ?Sized)) {
        resource.each(&mut |item| match item {
            Item::Texture(t) => {
                #[cfg(target_family = "wasm")]
                self.ledger.held.lock().unwrap_or_else(|e| e.into_inner()).0.remove(t);
                t.destroy();
            }
            Item::Buffer(b) => {
                #[cfg(target_family = "wasm")]
                self.ledger.held.lock().unwrap_or_else(|e| e.into_inner()).1.remove(b);
                b.destroy();
            }
        });
    }

    // Sets the textures and buffers of `resource` aside to be released by the next submit, for one that an open command encoder may still use.
    pub fn retire(&self, resource: &(impl Resource + ?Sized)) {
        let mut retired = self.ledger.retired.lock().unwrap_or_else(|e| e.into_inner());
        resource.each(&mut |item| match item {
            Item::Texture(t) => retired.0.push(t.clone()),
            Item::Buffer(b) => retired.1.push(b.clone()),
        });
    }

    // Submits command buffers to the queue and then releases what was retired.
    pub fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(&self, buffers: I) -> wgpu::SubmissionIndex {
        let index = self.queue_submit(buffers);
        let (textures, buffers) = std::mem::take(&mut *self.ledger.retired.lock().unwrap_or_else(|e| e.into_inner()));
        self.release(&textures);
        self.release(&buffers);
        index
    }

    // Submits command buffers to the queue and records the submission for the waits of this Gpu, releasing nothing.
    pub fn queue_submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(&self, buffers: I) -> wgpu::SubmissionIndex {
        let index = self.queue.submit(buffers);
        #[cfg(not(target_family = "wasm"))]
        {
            *self.ledger.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(index.clone());
        }
        index
    }

    // Blocks until the last submission made through this Gpu has finished and the map callbacks of the work before it have run.
    // Other engines on a shared device submit to the same queue; their later work is not waited for.
    // A Gpu that has submitted nothing waits for the most recent submission of the device, which covers queue writes not yet submitted.
    // In a browser polling does nothing, as before.
    pub fn wait_own(&self) -> Result<(), Error> {
        #[cfg(not(target_family = "wasm"))]
        let index = self.ledger.last.lock().unwrap_or_else(|e| e.into_inner()).clone();
        #[cfg(target_family = "wasm")]
        let index = None;
        self.device.poll(wgpu::PollType::Wait { submission_index: index, timeout: None }).map(|_| ()).map_err(|e| Error::new(format!("GPU wait failed: {e}")))
    }

    // Destroys every texture and buffer made through this Gpu that was not released, and what was retired; natively the ledger holds none, and only the retired ones are destroyed.
    pub fn release_all(&self) {
        let (textures, buffers) = std::mem::take(&mut *self.ledger.retired.lock().unwrap_or_else(|e| e.into_inner()));
        self.release(&textures);
        self.release(&buffers);
        #[cfg(target_family = "wasm")]
        {
            let (textures, buffers) = std::mem::take(&mut *self.ledger.held.lock().unwrap_or_else(|e| e.into_inner()));
            for t in textures {
                t.destroy();
            }
            for b in buffers {
                b.destroy();
            }
        }
    }

    // The textures and buffers made through this Gpu and not released, in a browser; 0 and 0 natively.
    pub fn held_resources(&self) -> (usize, usize) {
        #[cfg(target_family = "wasm")]
        {
            let held = self.ledger.held.lock().unwrap_or_else(|e| e.into_inner());
            (held.0.len(), held.1.len())
        }
        #[cfg(not(target_family = "wasm"))]
        {
            (0, 0)
        }
    }

    // Counts a creation of `bytes` and, while a strict budget is set, panics when the device's allocated bytes would pass it.
    fn account(&self, label: Option<&str>, bytes: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        self.ledger.made.fetch_add(1, Relaxed);
        self.ledger.made_bytes.fetch_add(bytes, Relaxed);
        let strict = self.ledger.strict.load(Relaxed);
        if strict > 0 {
            if let Some(allocated) = self.allocated_bytes() {
                if allocated + bytes > strict {
                    panic!("GPU budget: {} of {bytes} bytes would take the device to {} bytes, over the budget of {strict}", label.unwrap_or("a resource"), allocated + bytes);
                }
            }
        }
    }

    // Submits what `encoder` holds as one part of a frame and leaves it holding a fresh encoder; natively it then waits for the oldest part while more than the in flight limit are unfinished, so no single submission and no queue of them keeps the GPU busy for long.
    // The queue runs the parts in the order they were submitted, so a frame cut into parts draws the same picture.
    pub fn part(&self, encoder: &mut wgpu::CommandEncoder) -> Result<(), Error> {
        let done = std::mem::replace(encoder, self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame part") }));
        let _index = self.submit([done.finish()]);
        #[cfg(not(target_family = "wasm"))]
        {
            let limit = match self.ledger.in_flight.load(std::sync::atomic::Ordering::Relaxed) {
                0 => PARTS_IN_FLIGHT,
                n => n,
            };
            let mut q = self.ledger.parts.lock().unwrap_or_else(|e| e.into_inner());
            q.push_back(_index);
            while q.len() > limit {
                let oldest = q.pop_front().expect("a part");
                self.device.poll(wgpu::PollType::Wait { submission_index: Some(oldest), timeout: None }).map_err(|e| Error::new(format!("GPU wait failed: {e}")))?;
            }
        }
        Ok(())
    }

    // Sets how many parts of a frame the GPU may hold at once (Gpu::part).
    pub fn set_parts_in_flight(&self, n: usize) {
        self.ledger.in_flight.store(n.max(1), std::sync::atomic::Ordering::Relaxed);
    }

    // A scratch texture from the pool, made when no free one fits; give it back with give_scratch once its use is encoded.
    pub fn scratch(&self, label: &str, size: [u32; 2], format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
        let key = ([size[0].max(1), size[1].max(1)], format, usage);
        self.ledger.pool.lock().unwrap_or_else(|e| e.into_inner()).take(&key, || self.texture(label, size, format, usage))
    }

    // Gives a scratch texture back to the pool.
    pub fn give_scratch(&self, t: wgpu::Texture) {
        self.ledger.pool.lock().unwrap_or_else(|e| e.into_inner()).give(t);
    }

    // Releases the pool's free textures beyond `keep` bytes, the ones given back longest ago first, at the next submit.
    pub fn trim_scratch(&self, keep: u64) {
        let mut released = Vec::new();
        self.ledger.pool.lock().unwrap_or_else(|e| e.into_inner()).trim(keep, |t| released.push(t));
        self.retire(&released);
    }

    // The bytes of the pool's lent and free textures, and the textures it has made.
    pub fn scratch_bytes(&self) -> (u64, u64, u64) {
        let p = self.ledger.pool.lock().unwrap_or_else(|e| e.into_inner());
        (p.lent_bytes(), p.free_bytes(), p.made)
    }

    // The textures and buffers made through this Gpu since it was made, and their bytes.
    pub fn made(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.ledger.made.load(Relaxed), self.ledger.made_bytes.load(Relaxed))
    }

    // Holds every later creation through this Gpu to `bytes` of the device's allocated memory, or lifts the check with 0 (budget::STRICT_VAR).
    pub fn set_strict_budget(&self, bytes: u64) {
        self.ledger.strict.store(bytes, std::sync::atomic::Ordering::Relaxed);
    }

    // The device allocator's allocations summed by name (the label of the texture or buffer), largest first, where the backend reports them.
    pub fn allocations(&self) -> Vec<(String, u64)> {
        let Some(r) = self.device.generate_allocator_report() else { return Vec::new() };
        let mut by: Vec<(String, u64)> = Vec::new();
        for a in r.allocations {
            match by.iter_mut().find(|(n, _)| *n == a.name) {
                Some(e) => e.1 += a.size,
                None => by.push((a.name, a.size)),
            }
        }
        by.sort_by_key(|e| std::cmp::Reverse(e.1));
        by
    }

    // The bytes the device's allocator holds for textures and buffers, where the backend reports them (DirectX 12 and Vulkan), else None.
    pub fn allocated_bytes(&self) -> Option<u64> {
        self.device.generate_allocator_report().map(|r| r.total_allocated_bytes)
    }

    // The bytes of the memory blocks the device's allocator holds, allocated or free, where the backend reports them.
    pub fn reserved_bytes(&self) -> Option<u64> {
        self.device.generate_allocator_report().map(|r| r.total_reserved_bytes)
    }

    // The adapter's memory as its platform reports it: the DXGI budget of the local segment on DirectX 12, the largest device local heap on Vulkan, nothing in a browser or on Metal and OpenGL.
    pub fn adapter_memory(&self) -> crate::budget::AdapterMemory {
        let shared = matches!(self.adapter_info.device_type, wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::Cpu);
        #[allow(unused_mut)]
        let mut m = crate::budget::AdapterMemory { dedicated: None, available: None, shared, source: "none reported".into() };
        #[cfg(all(not(target_family = "wasm"), any(windows, target_os = "linux")))]
        if self.adapter_info.backend == wgpu::Backend::Vulkan {
            // SAFETY: the adapter outlives this call, and the memory properties query reads no state that the device changes.
            unsafe {
                if let Some(a) = self.adapter.as_hal::<wgpu::hal::api::Vulkan>() {
                    let props = a.shared_instance().raw_instance().get_physical_device_memory_properties(a.raw_physical_device());
                    let heaps = &props.memory_heaps[..props.memory_heap_count as usize];
                    // Bit 0 of a heap's flags is VK_MEMORY_HEAP_DEVICE_LOCAL_BIT.
                    if let Some(size) = heaps.iter().filter(|h| h.flags.as_raw() & 1 != 0).map(|h| h.size).max() {
                        m.dedicated = Some(size);
                        m.source = "the largest device local Vulkan heap".into();
                    }
                }
            }
        }
        #[cfg(all(not(target_family = "wasm"), windows))]
        if self.adapter_info.backend == wgpu::Backend::Dx12 {
            // SAFETY: the adapter outlives this call, and QueryVideoMemoryInfo only reads the operating system's accounting.
            unsafe {
                if let Some(a) = self.adapter.as_hal::<wgpu::hal::api::Dx12>() {
                    // The default segment group is DXGI_MEMORY_SEGMENT_GROUP_LOCAL, the adapter's dedicated memory.
                    if let Ok(info) = a.raw_adapter().query_video_memory_info(Default::default()) {
                        m.dedicated = Some(info.Budget);
                        m.source = "the DXGI budget of the local segment".into();
                    }
                }
            }
        }
        m
    }

    fn kept_texture(&self, t: wgpu::Texture) -> wgpu::Texture {
        #[cfg(target_family = "wasm")]
        self.ledger.held.lock().unwrap_or_else(|e| e.into_inner()).0.insert(t.clone());
        t
    }

    fn kept_buffer(&self, b: wgpu::Buffer) -> wgpu::Buffer {
        #[cfg(target_family = "wasm")]
        self.ledger.held.lock().unwrap_or_else(|e| e.into_inner()).1.insert(b.clone());
        b
    }

    // A texture of `desc`, held by the ledger.
    pub fn create_texture(&self, desc: &wgpu::TextureDescriptor) -> wgpu::Texture {
        let t = self.device.create_texture(desc);
        self.account(desc.label, texture_bytes(&t));
        self.kept_texture(t)
    }

    // A buffer holding the bytes of `desc`, held by the ledger.
    pub fn create_buffer_init(&self, desc: &wgpu::util::BufferInitDescriptor) -> wgpu::Buffer {
        self.account(desc.label, desc.contents.len() as u64);
        self.kept_buffer(self.device.create_buffer_init(desc))
    }

    // Maps the first `size` bytes of a MAP_READ buffer and resolves when they can be read.
    // A native device is polled until the map is done, so the future never yields there; a browser resolves it from the map promise.
    pub async fn map_wait(&self, buffer: &wgpu::Buffer, size: u64) -> Result<(), Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.map_async(wgpu::MapMode::Read, 0..size, move |r| {
                let _ = tx.send(r);
            });
            self.wait_own()?;
            rx.recv().map_err(|e| Error::new(format!("map failed: {e}")))?.map_err(|e| Error::new(format!("map failed: {e}")))
        }
        #[cfg(target_family = "wasm")]
        {
            let (tx, rx) = futures_channel::oneshot::channel();
            buffer.map_async(wgpu::MapMode::Read, 0..size, move |r| {
                let _ = tx.send(r);
            });
            yielding(true);
            let mapped = rx.await;
            yielding(false);
            mapped.map_err(|e| Error::new(format!("map failed: {e}")))?.map_err(|e| Error::new(format!("map failed: {e}")))
        }
    }

    // Resolves when the GPU has finished the submitted work.
    pub async fn done(&self) -> Result<(), Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.wait_own()
        }
        #[cfg(target_family = "wasm")]
        {
            let (tx, rx) = futures_channel::oneshot::channel();
            self.queue.on_submitted_work_done(move || {
                let _ = tx.send(());
            });
            yielding(true);
            let done = rx.await;
            yielding(false);
            done.map_err(|e| Error::new(format!("GPU wait failed: {e}")))
        }
    }

    // A buffer holding `bytes`, padded to a multiple of 16 bytes and at least 16, as createBufferWith in host/web/gpu/lensBuffers.js.
    pub fn buffer_with(&self, label: &str, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let size = (bytes.len().div_ceil(16) * 16).max(16);
        let mut padded = bytes.to_vec();
        padded.resize(size, 0);
        self.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &padded, usage: usage | wgpu::BufferUsages::COPY_DST })
    }

    pub fn buffer(&self, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.account(Some(label), size.max(16));
        self.kept_buffer(self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size.max(16), usage, mapped_at_creation: false }))
    }

    pub fn uniform(&self, label: &str, size: u64) -> wgpu::Buffer {
        self.buffer(label, size, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST)
    }

    pub fn texture(&self, label: &str, size: [u32; 2], format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }

    // A two dimensional texture holding `bytes`, rows of `bytes_per_texel` times width bytes.
    pub fn texture_with(&self, label: &str, size: [u32; 2], format: wgpu::TextureFormat, bytes_per_texel: u32, bytes: &[u8]) -> wgpu::Texture {
        let t = self.texture(label, size, format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        self.queue.write_texture(
            t.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size[0] * bytes_per_texel), rows_per_image: Some(size[1]) },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        t
    }

    // The shader module of `code`, compiled once per device.
    pub fn module(&self, label: &str, code: &str) -> wgpu::ShaderModule {
        self.made.modules.get((label.to_string(), code.to_string()), || {
            self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(code.into()) })
        })
    }

    // The bind group layout of `entries`, made once per device.
    pub fn layout(&self, label: &str, entries: &[wgpu::BindGroupLayoutEntry]) -> wgpu::BindGroupLayout {
        self.made.layouts.get((label.to_string(), entries.to_vec()), || {
            self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        })
    }

    // The pipeline layout of `groups`, made once per device.
    pub fn pipeline_layout(&self, label: &str, groups: &[&wgpu::BindGroupLayout]) -> wgpu::PipelineLayout {
        self.made.pipeline_layouts.get((label.to_string(), groups.iter().map(|g| (*g).clone()).collect()), || {
            let list: Vec<Option<&wgpu::BindGroupLayout>> = groups.iter().map(|g| Some(*g)).collect();
            self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &list, immediate_size: 0 })
        })
    }

    pub fn bind_group(&self, label: &str, layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry]) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries })
    }

    // The compute pipeline of `entry` of `module`, compiled once per device.
    pub fn compute(&self, label: &str, layout: Option<&wgpu::PipelineLayout>, module: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
        self.made.computes.get((label.to_string(), layout.cloned(), module.clone(), entry.to_string()), || {
            self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout,
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        })
    }

    // The render pipeline of `desc`, compiled once per device.
    pub fn render(&self, desc: RenderDesc) -> wgpu::RenderPipeline {
        let key: RenderKey = (
            desc.label.to_string(),
            desc.layout.cloned(),
            desc.module.clone(),
            desc.vs.to_string(),
            desc.fs.to_string(),
            desc.format,
            desc.blend,
            desc.topology,
            desc.constants.iter().map(|(name, v)| (name.to_string(), v.to_bits())).collect(),
        );
        self.made.renders.get(key, || self.make_render(&desc))
    }

    fn make_render(&self, desc: &RenderDesc) -> wgpu::RenderPipeline {
        let constants: Vec<(&str, f64)> = desc.constants.to_vec();
        let options = wgpu::PipelineCompilationOptions { constants: &constants, zero_initialize_workgroup_memory: true };
        let vertex_options = wgpu::PipelineCompilationOptions { constants: &[], zero_initialize_workgroup_memory: true };
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(desc.label),
            layout: desc.layout,
            vertex: wgpu::VertexState { module: desc.module, entry_point: Some(desc.vs), compilation_options: vertex_options, buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: desc.topology, cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: desc.module,
                entry_point: Some(desc.fs),
                compilation_options: options,
                targets: &[Some(wgpu::ColorTargetState { format: desc.format, blend: desc.blend, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    // Writes `bytes` to a buffer.
    pub fn write(&self, buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]) {
        self.queue.write_buffer(buffer, offset, bytes);
    }
}

// The DXC compiler library on Windows: LENSED_DXC, else dxcompiler.dll on the PATH, else the newest Windows SDK's x64 copy; None elsewhere.
pub fn find_dxc() -> Option<std::path::PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    if let Some(p) = std::env::var_os("LENSED_DXC") {
        return Some(p.into());
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let f = dir.join("dxcompiler.dll");
            if f.is_file() {
                return Some(f);
            }
        }
    }
    let root = std::path::Path::new("C:/Program Files (x86)/Windows Kits/10/bin");
    let mut versions: Vec<std::path::PathBuf> = std::fs::read_dir(root).ok()?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    versions.sort();
    versions.into_iter().rev().map(|v| v.join("x64").join("dxcompiler.dll")).find(|f| f.is_file())
}

// A render pipeline with one color target.
pub struct RenderDesc<'a> {
    pub label: &'a str,
    pub layout: Option<&'a wgpu::PipelineLayout>,
    pub module: &'a wgpu::ShaderModule,
    pub vs: &'a str,
    pub fs: &'a str,
    pub format: wgpu::TextureFormat,
    pub blend: Option<wgpu::BlendState>,
    pub topology: wgpu::PrimitiveTopology,
    // Override constants of the fragment stage only, since a browser may reject a constant the vertex entry point does not use.
    pub constants: &'a [(&'a str, f64)],
}

impl<'a> RenderDesc<'a> {
    pub fn new(
        label: &'a str,
        layout: &'a wgpu::PipelineLayout,
        module: &'a wgpu::ShaderModule,
        vs: &'a str,
        fs: &'a str,
        format: wgpu::TextureFormat,
    ) -> Self {
        RenderDesc { label, layout: Some(layout), module, vs, fs, format, blend: None, topology: wgpu::PrimitiveTopology::TriangleList, constants: &[] }
    }

    pub fn blend(mut self, blend: wgpu::BlendState) -> Self {
        self.blend = Some(blend);
        self
    }

    pub fn strip(mut self) -> Self {
        self.topology = wgpu::PrimitiveTopology::TriangleStrip;
        self
    }

    pub fn constants(mut self, constants: &'a [(&'a str, f64)]) -> Self {
        self.constants = constants;
        self
    }
}

fn component(src: wgpu::BlendFactor, dst: wgpu::BlendFactor, operation: wgpu::BlendOperation) -> wgpu::BlendComponent {
    wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation }
}

// dst + src on every channel.
pub fn additive() -> wgpu::BlendState {
    let c = component(wgpu::BlendFactor::One, wgpu::BlendFactor::One, wgpu::BlendOperation::Add);
    wgpu::BlendState { color: c, alpha: c }
}

// dst + src in rgb and max(dst, src) in alpha, the radiance cap blend of the ghost quads.
pub fn capped() -> wgpu::BlendState {
    wgpu::BlendState {
        color: component(wgpu::BlendFactor::One, wgpu::BlendFactor::One, wgpu::BlendOperation::Add),
        alpha: component(wgpu::BlendFactor::One, wgpu::BlendFactor::One, wgpu::BlendOperation::Max),
    }
}

// dst - src on every channel.
pub fn subtractive() -> wgpu::BlendState {
    let c = component(wgpu::BlendFactor::One, wgpu::BlendFactor::One, wgpu::BlendOperation::ReverseSubtract);
    wgpu::BlendState { color: c, alpha: c }
}

// dst * src in rgb, alpha kept: the blend that multiplies a layer by the sensor dust gain map.
pub fn multiply() -> wgpu::BlendState {
    wgpu::BlendState {
        color: component(wgpu::BlendFactor::Zero, wgpu::BlendFactor::Src, wgpu::BlendOperation::Add),
        alpha: component(wgpu::BlendFactor::Zero, wgpu::BlendFactor::One, wgpu::BlendOperation::Add),
    }
}

// Bind group layout entries.
pub mod entry {
    use wgpu::{BindGroupLayoutEntry as E, BindingType as B, ShaderStages as S};

    pub fn uniform(binding: u32, visibility: S, dynamic: bool) -> E {
        E { binding, visibility, ty: B::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: None }, count: None }
    }

    pub fn storage(binding: u32, visibility: S, read_only: bool, dynamic: bool) -> E {
        E {
            binding,
            visibility,
            ty: B::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: dynamic, min_binding_size: None },
            count: None,
        }
    }

    pub fn ro(binding: u32, visibility: S) -> E {
        storage(binding, visibility, true, false)
    }

    pub fn texture(binding: u32, visibility: S, filterable: bool, dim: wgpu::TextureViewDimension) -> E {
        E {
            binding,
            visibility,
            ty: B::Texture { sample_type: wgpu::TextureSampleType::Float { filterable }, view_dimension: dim, multisampled: false },
            count: None,
        }
    }

    // An unfilterable float 2D texture, read with textureLoad.
    pub fn layer(binding: u32, visibility: S) -> E {
        texture(binding, visibility, false, wgpu::TextureViewDimension::D2)
    }

    pub fn sampler(binding: u32, visibility: S) -> E {
        E { binding, visibility, ty: B::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
    }
}

// Bind group entries.
pub mod bind {
    pub fn buffer(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry { binding, resource: buffer.as_entire_binding() }
    }

    // A binding of the first `size` bytes, for buffers bound with a dynamic offset.
    pub fn sized(binding: u32, buffer: &wgpu::Buffer, size: u64) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: wgpu::BufferSize::new(size) }) }
    }

    pub fn view(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }
    }

    pub fn sampler(binding: u32, sampler: &wgpu::Sampler) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::Sampler(sampler) }
    }
}

// The default view of a texture.
// The bytes of a texture's texels over every mip level and array layer, for uncompressed formats.
pub fn texture_bytes(t: &wgpu::Texture) -> u64 {
    let texel = t.format().block_copy_size(None).unwrap_or(4) as u64;
    let layers = if t.dimension() == wgpu::TextureDimension::D3 { 1 } else { t.depth_or_array_layers() as u64 };
    (0..t.mip_level_count())
        .map(|l| {
            let d = if t.dimension() == wgpu::TextureDimension::D3 { (t.depth_or_array_layers() >> l).max(1) as u64 } else { 1 };
            (t.width() >> l).max(1) as u64 * (t.height() >> l).max(1) as u64 * d * layers * texel
        })
        .sum()
}

pub fn view(t: &wgpu::Texture) -> wgpu::TextureView {
    t.create_view(&wgpu::TextureViewDescriptor::default())
}

// Begins a render pass into one color target, cleared to `clear` or loaded when it is None.
pub fn pass<'e>(encoder: &'e mut wgpu::CommandEncoder, target: &wgpu::TextureView, clear: Option<[f64; 4]>) -> wgpu::RenderPass<'e> {
    let load = match clear {
        Some(c) => wgpu::LoadOp::Clear(wgpu::Color { r: c[0], g: c[1], b: c[2], a: c[3] }),
        None => wgpu::LoadOp::Load,
    };
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

// Clears a texture to zero in a pass of its own.
pub fn clear(encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture) {
    let v = view(target);
    drop(pass(encoder, &v, Some([0.0; 4])));
}

// Draws a full target triangle with one bind group into a loaded target.
pub fn full(encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture, pipeline: &wgpu::RenderPipeline, group: &wgpu::BindGroup) {
    let v = view(target);
    let mut p = pass(encoder, &v, None);
    p.set_pipeline(pipeline);
    p.set_bind_group(0, group, &[]);
    p.draw(0..3, 0..1);
}

// Copies a whole texture into another of the same size and format.
pub fn copy(encoder: &mut wgpu::CommandEncoder, src: &wgpu::Texture, dst: &wgpu::Texture) {
    encoder.copy_texture_to_texture(src.as_image_copy(), dst.as_image_copy(), src.size());
}

// Little endian words of a byte table, for reading and patching packed structs.
pub fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks(4)
        .map(|c| {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(w)
        })
        .collect()
}

pub fn bytes_of_words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

// Multiplies the float words at `fields` of every `stride` word record of a table by `k`.
pub fn scale_fields(bytes: &mut [u8], stride: usize, fields: &[usize], k: f32) {
    let n = bytes.len() / (stride * 4);
    for r in 0..n {
        for &f in fields {
            let o = (r * stride + f) * 4;
            let v = f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]) * k;
            bytes[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
}

pub fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
