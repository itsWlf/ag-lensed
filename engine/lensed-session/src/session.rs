// The session of one host: the GPU engine, the scene inputs the host set, and the layers of the last render.
// Everything here is safe Rust; engine/lensed-ffi turns it into the C ABI.

use crate::color::{self, Space};
use crate::exr_out::upsample_all;
use lensed_core::bands::for_rows;
use lensed_core::cutoff::FieldTable;
use lensed_core::profile;
use lensed_core::progress::{self, Progress};
use lensed_core::scene_lights::{emitters_from_scene_lights, SceneLights};
use lensed_core::sources::{from_entrance_pupil, merge_scene_sources};
use lensed_core::track::{backward_extras, rotate, track_emitters, TrackState, TrackedEmitter};
use lensed_core::{emitters_from_luminance, Emitter, ImageView, Rig, WorkingSpace};
use lensed_gpu::gpu::{allowed_backends, parse_backends};
use lensed_gpu::registry::{self, Role};
use lensed_gpu::{ghost_layer_name, DisplayFrame, Engine, EngineOptions, Gains, Image, LayerRequest, LayerSet, PackedScene, PerGhost, Stats, View};
use lensed_pack::draft::{drafted, DraftSettings};
use lensed_pack::plate::{read_plate, PlateOptions};
use lensed_pack::{pack_incremental, PackCache, PlateImage, SceneInput};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub type Result<T> = std::result::Result<T, String>;

// The backends tried in turn when neither LENSED_BACKEND nor WGPU_BACKEND is set: Vulkan (Metal on macOS) alone, and DirectX 12 where no adapter has it.
// A wgpu instance starts every backend it is made with, not only the one it draws on, and each starts in the host's process.
// DirectX 12 shares one device per adapter with the host: in After Effects, starting it beside the host's own interface crashed the host.
// OpenGL opens a hidden window and a context, and leaves the calling thread with no current context, which a plugin host may be using.
const DEFAULT_BACKENDS: &[&str] = if cfg!(windows) { &["vulkan", "dx12"] } else { &["vulkan,metal"] };

// The start of the error of lensed_gpu::gpu::Gpu::create when no adapter has one of the backends.
const NO_ADAPTER: &str = "no GPU adapter";

// What `open` gives for the first of `lists` a GPU adapter has, or the error of the last one.
// Any other error ends the search, since the adapter is there.
fn on_first_backend<T>(lists: &[&str], mut open: impl FnMut(&str) -> Result<T>) -> Result<T> {
    let mut last = Err(format!("{NO_ADAPTER}: no backend named"));
    for list in lists {
        last = open(list);
        if !matches!(&last, Err(e) if e.contains(NO_ADAPTER)) {
            return last;
        }
    }
    last
}

// An engine on the backends LENSED_BACKEND or WGPU_BACKEND names, and on the first of DEFAULT_BACKENDS the machine has when neither is set.
fn new_engine(options: EngineOptions) -> Result<Engine> {
    let allowed = allowed_backends().map_err(|e| e.to_string())?;
    if !allowed.is_all() {
        return Engine::on_backends(options, Some(allowed)).map_err(|e| e.to_string());
    }
    on_first_backend(DEFAULT_BACKENDS, |list| {
        let backends = parse_backends(list).map_err(|e| e.to_string())?;
        Engine::on_backends(options.clone(), Some(backends)).map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod backend_tests {
    use super::*;

    #[test]
    fn the_second_backend_opens_only_without_an_adapter_for_the_first() {
        let run = |answers: &[Result<u32>]| {
            let mut tried = Vec::new();
            let got = on_first_backend(&["vulkan", "dx12"], |list| {
                tried.push(list.to_string());
                answers[tried.len() - 1].clone()
            });
            (got, tried)
        };
        let none = || Err("no GPU adapter on Backends(VULKAN): not found".to_string());
        assert_eq!(run(&[Ok(1)]), (Ok(1), vec!["vulkan".into()]));
        assert_eq!(run(&[none(), Ok(2)]), (Ok(2), vec!["vulkan".into(), "dx12".into()]));
        let failed = Err("GPU device request failed: out of memory".to_string());
        assert_eq!(run(std::slice::from_ref(&failed)), (failed, vec!["vulkan".into()]));
        assert_eq!(run(&[none(), none()]).1.len(), 2);
    }

    #[test]
    fn every_default_names_backends_and_none_opens_opengl() {
        let gl = parse_backends("gl").unwrap();
        for list in DEFAULT_BACKENDS {
            assert!(!parse_backends(list).unwrap().intersects(gl));
        }
    }
}

// The tracker's state after one frame, and the key of the plate it was tracked on.
struct TrackedFrame {
    plate_key: u64,
    state: TrackState,
}

// A tracked source as a host displays it: its plate pixel position (rows top first, NaN when its direction is at or behind the lens plane), image radius in pixels, and pixel motion per frame.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackedSource {
    pub track_id: u64,
    pub carried: bool,
    pub backward: bool,
    pub carried_frames: f64,
    pub fade: f64,
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub vx: f64,
    pub vy: f64,
}

// An error of a scene lights call.
#[derive(Clone, Debug, PartialEq)]
pub enum LightsError {
    // The session has no rig to map the lights through.
    Rig(String),
    // The document does not map to emitters.
    Lights(String),
}

// The emitters of a scene lights document (the dict of host/py/lensed_host/usd.py lights_and_camera, docs/INPUTS.md) seen through `rig`: the rig's light selection, then the camera's center at the lens's entrance pupil (lensed_core::sources::from_entrance_pupil).
pub fn scene_light_emitters(scene: &SceneLights, rig: &Rig) -> Result<Vec<Emitter>> {
    let mut list = emitters_from_scene_lights(scene, rig).map_err(|e| e.0)?;
    from_entrance_pupil(&mut list, rig).map_err(|e| e.0)?;
    Ok(list)
}

// Name of the layer the session composites from the engine's layers with the view's gains.
pub const COMPOSITE: &str = "composite";

// Name of the engine's beauty frame.
pub const BEAUTY: &str = "beauty";

// The registry layers a host can ask for by name, in layered EXR order; the per ghost layers are named ghost_<id> and depend on the rig.
pub fn registry_layers() -> Vec<&'static str> {
    registry::exr_layers().into_iter().filter(|l| l.role != Role::Ghost).map(|l| l.name).collect()
}

// The settings of one render that change the composite but not the scene.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewSettings {
    // Stops on the light layers of the composite; render.exposure when None.
    pub exposure: Option<f64>,
    // Also read back every ghost_<id> layer.
    pub per_ghost: bool,
    // Gains of named layers in the composite; a layer not listed has gain 1.
    pub gains: HashMap<String, f32>,
    // The layers to read back ("beauty", "composite", or registry layers); None reads every layer.
    pub layers: Option<Vec<String>>,
}

impl ViewSettings {
    fn gain(&self, name: &str) -> f32 {
        self.gains.get(name).copied().unwrap_or(1.0)
    }

    // The engine's request for the layers asked for at `exposure` stops: a registry layer by its request key, and the composite by the request keys of every layer it sums with a nonzero gain.
    fn request(&self, exposure: f64) -> LayerRequest {
        let mut request = self.request_layers();
        request.response_gains = Some(self.response_gains(exposure));
        request
    }

    // The gains of the sensor response sum at `exposure` stops: the plate at its gain, and the primary, ghost, and pattern layers at 2^exposure, as the composite adds them.
    fn response_gains(&self, exposure: f64) -> Gains {
        let e = 2f64.powf(exposure) as f32;
        Gains { plate: self.gain("plate"), primary: e, ghost: e }
    }

    fn request_layers(&self) -> LayerRequest {
        let Some(names) = &self.layers else { return LayerRequest::all() };
        let mut keys: Vec<String> = Vec::new();
        let mut add = |key: &str| {
            if !keys.iter().any(|k| k == key) {
                keys.push(key.to_string());
            }
        };
        for name in names {
            match name.as_str() {
                BEAUTY => add(BEAUTY),
                COMPOSITE => {
                    for l in registry::exr_layers().iter().filter(|l| l.role != Role::Ghost && self.gain(l.name) != 0.0) {
                        add(l.request);
                    }
                }
                other => {
                    if let Some(l) = registry::exr_layers().iter().find(|l| l.name == other) {
                        add(l.request);
                    }
                }
            }
        }
        LayerRequest::only(&keys, false)
    }

    fn wants_composite(&self) -> bool {
        self.layers.as_ref().is_none_or(|names| names.iter().any(|n| n == COMPOSITE))
    }
}

// A read back layer at the sensor resolution, RGB interleaved, rows top first, in the output color space.
// empty is true when every value is +0.0.
pub struct LayerImage {
    pub name: String,
    pub data: Vec<f32>,
    pub empty: bool,
}

// What a session keeps after a render returns (Session::set_memory_policy); the default keeps everything, as before the policy existed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryPolicy {
    // Keeps only the layers the view names (and the per ghost layers when it asks for them), not the layers a composite was summed from.
    pub keep_requested_only: bool,
    // Releases the engine's readback pack and staging buffers after each render, which the next render makes again.
    pub release_readback: bool,
}

// The inputs a packed scene was made from, compared by value: equal inputs pack to the same bytes (lensed_pack::pack_scene of the same SceneInput).
// The plate is named by its generation, which set_plate advances whenever a value or the size changes, and the depth plate by its allocation, which a set replaces only when a value, the size, or the layer count changes.
#[derive(Clone)]
struct PackedFrom {
    rig: Rig,
    emitters: Vec<Emitter>,
    plate_generation: u64,
    depth_plate: Option<std::sync::Arc<lensed_pack::DepthPlateImage>>,
    frame: u32,
    source: serde_json::Value,
    texture_root: Option<PathBuf>,
    // The draft quality the pack drafted the rig with (set_draft), None for full quality.
    draft: Option<DraftSettings>,
}

impl PartialEq for PackedFrom {
    fn eq(&self, o: &PackedFrom) -> bool {
        let same_depth = match (&self.depth_plate, &o.depth_plate) {
            (None, None) => true,
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        };
        same_depth
            && self.plate_generation == o.plate_generation
            && self.frame == o.frame
            && self.texture_root == o.texture_root
            && self.draft == o.draft
            && self.source == o.source
            && self.emitters == o.emitters
            && self.rig == o.rig
    }
}

// What the layers of the last render were made from: the scene inputs, the plate's color space the layers were converted to, and the view.
#[derive(Clone, PartialEq)]
struct RenderedFrom {
    scene: PackedFrom,
    plate_space: Space,
    view: ViewSettings,
}

// A thread that frees the layers a render replaces, so the render does not wait for their memory to be returned; dropping it waits for the thread to finish.
#[derive(Default)]
struct LayerFreer {
    send: Option<std::sync::mpsc::SyncSender<Vec<LayerImage>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl LayerFreer {
    // Hands `layers` to the thread, starting it on first use; they are freed on the calling thread when it cannot start.
    fn free(&mut self, layers: Vec<LayerImage>) {
        if self.send.is_none() {
            let (send, receive) = std::sync::mpsc::sync_channel::<Vec<LayerImage>>(1);
            let Ok(thread) = std::thread::Builder::new().name("lensed layer free".into()).spawn(move || receive.into_iter().for_each(drop)) else { return };
            self.send = Some(send);
            self.thread = Some(thread);
        }
        if let Some(send) = &self.send {
            let _ = send.send(layers);
        }
    }
}

impl Drop for LayerFreer {
    fn drop(&mut self) {
        self.send = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// The field table of the tracker, built on the first tracked extraction of a rig.
struct TrackTable(Option<FieldTable>);

// SAFETY: the field table shares its probes and fits through Rc handles, which are not Send.
// Every Rc handle to those allocations is owned by the table: the tracker drops the ones it clones out of it before a call returns, and no other field of a session holds one.
// Sending the table therefore moves every handle together, and no two threads can touch a reference count at once (as lensed_pack::PackCache states for its own table).
unsafe impl Send for TrackTable {}

// The GPU engine of one or more sessions, made by Session::new, or by the first call that draws after Session::deferred, with `options`.
struct EngineSlot {
    engine: Option<Engine>,
    options: EngineOptions,
    // The adapter, backend, and layer format of the engine, empty while there is none.
    info: String,
    // Counts the scenes uploaded to the engine and the times it was dropped, so a session knows whether the engine still holds the scene it uploaded.
    epoch: u64,
}

// Sets the budget setting of a slot and of its engine, which plans the scene it holds again (lensed_gpu::Engine::set_budget).
// A scene that no longer fits is dropped by the engine, so the slot takes a new epoch and every session on it packs and uploads its scene again, which the plan then cuts or refuses.
fn set_slot_budget(slot: &mut EngineSlot, setting: lensed_gpu::BudgetSetting) {
    if slot.options.budget == setting {
        return;
    }
    slot.options.budget = setting;
    if let Some(e) = slot.engine.as_mut() {
        if !e.set_budget(setting) {
            slot.epoch = next_epoch();
        }
    }
}

// The next epoch of an engine slot, unique in the process, so an epoch a session recorded on one slot never matches another slot.
fn next_epoch() -> u64 {
    static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

// A GPU engine slot that sessions take turns on (crate::pool): Session::use_engine points a session at it, and the session uploads its scene when the slot holds another.
// The slot's lock is taken after any lock of the pool that hands it out, never before.
#[derive(Clone)]
pub struct EngineHandle(Arc<Mutex<EngineSlot>>);

impl EngineHandle {
    // A slot without an engine, which the first session that draws on it makes with these options.
    pub fn new(kernels: Option<PathBuf>, force_f16: bool) -> EngineHandle {
        let mut options = EngineOptions { kernels, ..Default::default() };
        options.device.force_f16 = force_f16;
        EngineHandle(Arc::new(Mutex::new(EngineSlot { engine: None, options, info: String::new(), epoch: 0 })))
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, EngineSlot> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    // Sets the GPU memory budget's setting of the slot's engine, now and for an engine made later; the same setting again changes nothing.
    pub fn set_budget(&self, setting: lensed_gpu::BudgetSetting) {
        set_slot_budget(&mut self.slot(), setting);
    }

    // True when the slot holds an engine.
    pub fn has_engine(&self) -> bool {
        self.slot().engine.is_some()
    }

    // Drops the slot's engine; the next session that draws on it makes a new one and uploads its scene.
    pub fn drop_engine(&self) {
        let mut slot = self.slot();
        slot.engine = None;
        slot.info.clear();
        slot.epoch = next_epoch();
    }

    // Runs `f` on the slot's engine when it has one.
    pub fn with_engine<T>(&self, f: impl FnOnce(&mut Engine) -> T) -> Option<T> {
        self.slot().engine.as_mut().map(f)
    }

    // The Gpu of the slot's engine, when it has one.
    pub fn gpu(&self) -> Option<std::sync::Arc<lensed_gpu::gpu::Gpu>> {
        self.slot().engine.as_ref().map(|e| e.gpu_handle())
    }

    // True when both handles name one slot.
    pub fn same(&self, other: &EngineHandle) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

pub struct Session {
    // The engine, shared with the sessions made from this one by Session::sharing.
    shared: Arc<Mutex<EngineSlot>>,
    // The engine's info as this session last saw it, kept here so a C string of it stays valid between calls.
    info: std::ffi::CString,
    // The engine's epoch after this session's last upload.
    uploaded: Option<u64>,
    // The rig document as the host set it, the merge patch on top of it, and the normalized result.
    rig_value: Option<serde_json::Value>,
    patch: serde_json::Value,
    // The view rows of the host's layer switches (VIEW_ROWS), {key: shown}, folded into the rig after the patch.
    // A JSON merge patch of rig fields a host's user set (the Nuke rig panel), applied on top of the rig document and under the host's own patch.
    overrides: serde_json::Value,
    view_rows: serde_json::Map<String, serde_json::Value>,
    // The host's inputs by name, which the input channels of the rig's animation section read (lensed_core::animation).
    inputs: serde_json::Map<String, serde_json::Value>,
    // The inputs of the camera of the last scene lights set (lensed_core::animation::camera_inputs), under the host's inputs.
    camera_inputs: serde_json::Map<String, serde_json::Value>,
    // The animated values written into the rig as it is normalized now: a frame or an input change that leaves them as they are leaves the rig as it is.
    animated: Vec<(String, f64)>,
    // The rig warnings of the rig as normalized now (rig_warnings).
    rig_warnings: Vec<String>,
    rig: Option<Rig>,
    sensor_size: Option<[u32; 2]>,
    // The plate in the rig's working space, and the color space the host gave it in.
    plate: Option<PlateImage>,
    plate_space: Space,
    // The layered plate of the depth of field stage in the working space, shared with the scene inputs packed from it.
    depth_plate: Option<std::sync::Arc<lensed_pack::DepthPlateImage>>,
    // A count that changes whenever the plate's size or values change, set_plate comparing the new values with the last ones while it copies them.
    plate_generation: u64,
    // The tracking key of the plate (plate_key_of) and the generation it was taken at.
    plate_key: Option<(u64, u64)>,
    // The plate generation of the last scene packed through the pack cache.
    packed_plate: Option<u64>,
    // The emitters of the last source extraction, with the plate generation and the rig it ran on.
    extracted: Option<(u64, Rig, Vec<Emitter>)>,
    emitters: Vec<Emitter>,
    frame: u32,
    // Recorded in the packed scene's `source` field.
    source: serde_json::Value,
    // The tracker's state after each frame tracked, keyed by frame number, with the key of the plate it was tracked on, so a frame tracks from the frame before it whatever order a host renders in (docs/PLUGINS.md, Tracking).
    // track_context keys what every frame's state depends on besides its plate (the rig's sources section with the threshold, and the sensor size); a change clears the history.
    // The field table (core/cutoff.js, lensed_core::cutoff) carrying needs to tell when a source's light no longer lands on the sensor is rebuilt lazily when the rig document changes; the history describes the scene, so it survives a rig change.
    track_history: BTreeMap<u32, TrackedFrame>,
    // The backward pass (sources.track.backward): the tracker's state after each frame tracked from back_last down, the frames it holds running from the earliest to back_last without a gap.
    back_history: BTreeMap<u32, TrackedFrame>,
    back_last: Option<u32>,
    track_context: Option<u64>,
    // The tracked emitters of the last tracked extraction, forward and backward carried together, for tracked_sources.
    tracked_list: Vec<TrackedEmitter>,
    track_table: TrackTable,
    // The frame whose tracked state the scene's emitters are, after a tracked extraction; None after an untracked one.
    tracked_frame: Option<u32>,
    // A packed scene file that stands in for the built scene until a scene input changes.
    packed_override: Option<PathBuf>,
    // True when the engine's scene no longer matches the inputs.
    dirty: bool,
    // The parts of the last packed scene that the next pack can reuse (lensed_pack::incremental), so a new plate or new emitters do not rebuild the lens tables.
    pack_cache: PackCache,
    // False packs every scene from nothing and keeps no parts between packs (set_pack_cache).
    keep_cache: bool,
    // True when the plate was set by set_plate_image since the last pack, so the pack cache compares its values itself.
    plate_unverified: bool,
    // The folder texture paths resolve against (set_texture_root), and the texture images read from it, by path.
    texture_root: Option<PathBuf>,
    images: lensed_pack::TextureImages,
    // Draft quality of the packs (set_draft), None for full quality.
    draft: Option<DraftSettings>,
    pub width: u32,
    pub height: u32,
    layers: Vec<LayerImage>,
    freer: LayerFreer,
    // True once a render has finished, even one that read back no layers (a requested layer whose section is off).
    pub rendered: bool,
    // What a render keeps after it returns.
    memory: MemoryPolicy,
    // The share of the adapter's memory the host lets its engines use (set_memory_share), None for the host kind's default.
    memory_share: Option<f64>,
    // The inputs of the last scene pack made, taken by the upload that follows it in sync_scene and render.
    packing_from: Option<PackedFrom>,
    // The inputs of the scene the engine holds from this session's last upload, None after an upload of a scene packed elsewhere.
    packed_from: Option<PackedFrom>,
    // What the layers of the last render were made from, None once they are released or after a render that failed.
    rendered_from: Option<RenderedFrom>,
    // The scenes this session uploaded and the renders it drew, for checks of what a render reused.
    counts: RenderCounts,
    // The progress of this session's frames: packing, uploading, and the engine's stages while it draws for this session (docs/ENGINE.md, Progress).
    progress: Progress,
}

// The scenes a session uploaded and the renders it drew (Session::counts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderCounts {
    pub uploads: u64,
    pub draws: u64,
}

// The layer switches of the app's quick panel (host/web/gpu/artifacts/registry.js panelRows, host/web/panes/layers.js applyToRig): a row key, the rig switches it sets, and whether showing the row can switch a section on.
// A row that can switch sections on sets them to whether it is shown; one that cannot (contamination, edge scatter, noise, grain) only switches off what the rig has on.
pub const VIEW_ROWS: [(&str, &[&str], bool); 15] = [
    ("lensBlur", &["lensBlur.enabled"], true),
    ("primary", &["render.primary"], true),
    ("ghosts", &["render.ghosts"], true),
    ("barrel", &["lens.barrel.enabled"], true),
    ("starburst", &["starburst.enabled"], true),
    ("glare", &["glare.enabled"], true),
    (
        "contamination",
        &[
            "contamination.front.dust.enabled",
            "contamination.front.scratches.enabled",
            "contamination.front.smudge.enabled",
            "contamination.front.haze.enabled",
            "contamination.front.drops.enabled",
            "contamination.rear.dust.enabled",
            "contamination.rear.scratches.enabled",
            "contamination.rear.smudge.enabled",
            "contamination.rear.haze.enabled",
            "contamination.rear.drops.enabled",
            "contamination.pane.dust.enabled",
            "contamination.pane.drops.enabled",
            "contamination.inner.dust.enabled",
        ],
        false,
    ),
    ("edgeScatter", &["edgeScatter.enabled"], false),
    ("bloom", &["sensor.bloom.enabled"], true),
    ("halation", &["sensor.halation.enabled"], true),
    ("dust", &["sensor.dust.enabled"], true),
    ("noise", &["sensor.noise.enabled"], false),
    ("grain", &["sensor.grain.enabled"], false),
    // The section switches of a host panel that are not layers: the hood can be previewed on, the rest of the sensor response only switched off.
    ("hood", &["lens.hood.enabled"], true),
    ("sensorResponse", &["sensor.olpf.enabled", "sensor.mosaic.enabled", "sensor.highlights.enabled"], false),
];

// Folds view rows into a rig document: each row given as a boolean sets the switches VIEW_ROWS lists for it.
// A row that can switch sections on writes its switches even where the document leaves them to the rig's defaults (a library rig often does), so the section is made; one that cannot only turns off switches the document has.
fn apply_view_rows(rig: &mut serde_json::Value, rows: &serde_json::Map<String, serde_json::Value>) {
    for (key, paths, can_enable) in VIEW_ROWS {
        let Some(shown) = rows.get(key).and_then(|v| v.as_bool()) else { continue };
        for path in paths {
            let parts: Vec<&str> = path.split('.').collect();
            let (last, parents) = parts.split_last().expect("a view row path is not empty");
            let obj = if can_enable { object_at(rig, parents) } else { rig.pointer_mut(&format!("/{}", parents.join("/"))).and_then(|n| n.as_object_mut()) };
            let Some(obj) = obj else { continue };
            let current = obj.get(*last).and_then(|v| v.as_bool());
            if !can_enable && current.is_none() {
                continue;
            }
            let value = if can_enable { shown } else { shown && current.unwrap_or(false) };
            obj.insert(last.to_string(), serde_json::Value::Bool(value));
        }
    }
}

// The object at a path of member names, making empty objects for members that are missing; None when a member on the way is not an object.
fn object_at<'a>(value: &'a mut serde_json::Value, parts: &[&str]) -> Option<&'a mut serde_json::Map<String, serde_json::Value>> {
    let mut node = value;
    for part in parts {
        node = node.as_object_mut()?.entry(part.to_string()).or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    }
    node.as_object_mut()
}

// The rig document a scene renders with: the rig under the rig overrides, the host's patch, and the view rows, in that order.
fn merge_rig(
    rig: &serde_json::Value,
    overrides: &serde_json::Value,
    patch: &serde_json::Value,
    view_rows: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Value {
    let mut merged = rig.clone();
    merge_patch(&mut merged, overrides);
    merge_patch(&mut merged, patch);
    // A lens without lens.zoom ignores a zoom position from the overrides or the patch, as a host's Zoom parameter is labeled (docs/PLUGINS.md).
    if rig.pointer("/lens/zoom").is_none() {
        if let Some(lens) = merged.get_mut("lens").and_then(|l| l.as_object_mut()) {
            lens.remove("zoom");
        }
    }
    apply_view_rows(&mut merged, view_rows);
    merged
}

/// The rig document a scene renders with, as JSON text: the rig file's text under the rig overrides, the host's patch, and the view rows, merged as a render merges them.
/// `overrides`, `patch`, and `view_rows` are each a JSON object or null; a host hands the result to the app as the rig of a host link (docs/SCENE.md).
pub fn merged_rig(rig: &str, overrides: &str, patch: &str, view_rows: &str) -> Result<String> {
    let read = |text: &str, what: &str| -> Result<serde_json::Value> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("{what}: invalid JSON: {e}"))?;
        if value.is_object() || value.is_null() {
            Ok(value)
        } else {
            Err(format!("{what}: must be a JSON object or null"))
        }
    };
    let rig: serde_json::Value = serde_json::from_str(rig).map_err(|e| format!("rig: invalid JSON: {e}"))?;
    let rows = match read(view_rows, "view rows")? {
        serde_json::Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    Ok(merge_rig(&rig, &read(overrides, "rig overrides")?, &read(patch, "patch")?, &rows).to_string())
}

// Applies a JSON merge patch (RFC 7386): objects merge member by member, null removes a member, and any other value replaces it.
fn merge_patch(target: &mut serde_json::Value, patch: &serde_json::Value) {
    let serde_json::Value::Object(p) = patch else {
        if !patch.is_null() {
            *target = patch.clone();
        }
        return;
    };
    if !target.is_object() {
        *target = serde_json::Value::Object(Default::default());
    }
    let t = target.as_object_mut().unwrap();
    for (k, v) in p {
        if v.is_null() {
            t.remove(k);
        } else {
            merge_patch(t.entry(k.clone()).or_insert(serde_json::Value::Null), v);
        }
    }
}

// The RGB of the first `n` pixels of `channels` interleaved floats (fewer when `data` ends before them), rows of `width` pixels, converted by `m`; None when a value is not finite.
// With `previous`, also whether the result has the bits of `previous` in every value and the same length.
// Rows are copied, checked, converted, and compared across the available cores; each value depends only on its own pixel.
fn plate_rgb(data: &[f32], width: usize, channels: usize, n: usize, m: Option<&[f32; 9]>, previous: Option<&[f32]>) -> Option<(Vec<f32>, bool)> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let pixels = n.min(data.len() / channels);
    let mut rgb = vec![0f32; pixels * 3];
    let finite = AtomicBool::new(true);
    let same = AtomicBool::new(previous.is_some_and(|p| p.len() == pixels * 3));
    let row_len = width * 3;
    for_rows(&mut rgb, row_len, |y, row| {
        let src = &data[y * width * channels..];
        for (o, px) in row.as_chunks_mut::<3>().0.iter_mut().zip(src.chunks_exact(channels)) {
            o.copy_from_slice(&px[..3]);
        }
        if row.iter().any(|v| !v.is_finite()) {
            finite.store(false, Ordering::Relaxed);
            return;
        }
        color::apply(m, row);
        if same.load(Ordering::Relaxed) {
            let before = &previous.expect("a previous plate")[y * row_len..y * row_len + row.len()];
            if !row.iter().zip(before).all(|(a, b)| a.to_bits() == b.to_bits()) {
                same.store(false, Ordering::Relaxed);
            }
        }
    });
    finite.into_inner().then(|| (rgb, same.into_inner()))
}

// True when two depth plates are one image or have the same size, layer count, and the bits of every RGBA and depth value.
// The host's depth unit, inverse flag, and color space are applied before a plate is made, so plates that differ in any of them differ in their values.
// Rows are compared across the available cores.
fn same_depth_plate(a: &std::sync::Arc<lensed_pack::DepthPlateImage>, b: &std::sync::Arc<lensed_pack::DepthPlateImage>) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    if std::sync::Arc::ptr_eq(a, b) {
        return true;
    }
    if (a.width, a.height, a.layers) != (b.width, b.height, b.layers) || a.rgba.len() != b.rgba.len() || a.depth_mm.len() != b.depth_mm.len() {
        return false;
    }
    let bits_equal = |x: &[f32], y: &[f32]| x.iter().zip(y).all(|(p, q)| p.to_bits() == q.to_bits());
    let row = (a.width as usize).max(1);
    let rows = a.depth_mm.len().div_ceil(row);
    let same = AtomicBool::new(true);
    let mut flags = vec![0u8; rows];
    for_rows(&mut flags, 1, |y, _| {
        if !same.load(Ordering::Relaxed) {
            return;
        }
        let (d0, d1) = (y * row, ((y + 1) * row).min(a.depth_mm.len()));
        if !bits_equal(&a.depth_mm[d0..d1], &b.depth_mm[d0..d1]) || !bits_equal(&a.rgba[4 * d0..4 * d1], &b.rgba[4 * d0..4 * d1]) {
            same.store(false, Ordering::Relaxed);
        }
    });
    same.into_inner()
}

// A key of a plate's size and every value: SipHash of each row's value bits, then of the size and the row keys in order.
// Rows are hashed across the available cores; the key does not depend on the split.
fn plate_key_of(plate: &PlateImage) -> u64 {
    let row_len = plate.width as usize * 3;
    let mut rows = vec![0u64; plate.data.len().div_ceil(row_len.max(1))];
    for_rows(&mut rows, 1, |y, key| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for v in &plate.data[y * row_len..((y + 1) * row_len).min(plate.data.len())] {
            v.to_bits().hash(&mut h);
        }
        key[0] = h.finish();
    });
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (plate.width, plate.height).hash(&mut h);
    rows.hash(&mut h);
    h.finish()
}

impl Session {
    // A session with its GPU engine made: the device and every kernel.
    pub fn new(kernels: Option<PathBuf>, force_f16: bool) -> Result<Session> {
        let mut session = Session::deferred(kernels, force_f16);
        session.engine()?;
        Ok(session)
    }

    // A session whose GPU engine is made by the first call that draws; setting inputs, extraction, tracking, and packing need none.
    pub fn deferred(kernels: Option<PathBuf>, force_f16: bool) -> Session {
        let mut options = EngineOptions { kernels, ..Default::default() };
        options.device.force_f16 = force_f16;
        Session::on(Arc::new(Mutex::new(EngineSlot { engine: None, options, info: String::new(), epoch: 0 })))
    }

    // A session with inputs, tracker, pack cache, and layers of its own on the GPU engine of this one, and its texture root.
    // Each of the two packs and uploads its scene again after the other uploaded one.
    pub fn sharing(&self) -> Session {
        let mut s = Session::on(self.shared.clone());
        s.texture_root = self.texture_root.clone();
        s
    }

    // Sets the folder the texture paths of a rig resolve against (the repository, or the packaged resources that hold the page's files), or None.
    // With a folder, a pack reads each texture image the rig names from it once (lensed_pack::textures::read_gray); with None, a rig that names one is an error.
    pub fn set_texture_root(&mut self, root: Option<PathBuf>) {
        if root != self.texture_root {
            self.images = Default::default();
        }
        self.texture_root = root;
    }

    fn on(shared: Arc<Mutex<EngineSlot>>) -> Session {
        Session {
            shared,
            info: std::ffi::CString::default(),
            uploaded: None,
            rig_value: None,
            patch: serde_json::Value::Null,
            overrides: serde_json::Value::Null,
            view_rows: serde_json::Map::new(),
            inputs: serde_json::Map::new(),
            camera_inputs: serde_json::Map::new(),
            animated: Vec::new(),
            rig_warnings: Vec::new(),
            rig: None,
            sensor_size: None,
            plate: None,
            plate_space: Space::Rec709,
            plate_generation: 0,
            plate_key: None,
            packed_plate: None,
            extracted: None,
            emitters: Vec::new(),
            frame: 0,
            source: serde_json::json!({ "generator": "lensed-ffi" }),
            track_history: BTreeMap::new(),
            back_history: BTreeMap::new(),
            back_last: None,
            tracked_list: Vec::new(),
            track_context: None,
            track_table: TrackTable(None),
            tracked_frame: None,
            packed_override: None,
            dirty: true,
            pack_cache: PackCache::default(),
            keep_cache: true,
            plate_unverified: false,
            depth_plate: None,
            texture_root: None,
            images: Default::default(),
            draft: None,
            width: 0,
            height: 0,
            layers: Vec::new(),
            freer: LayerFreer::default(),
            rendered: false,
            memory: MemoryPolicy::default(),
            memory_share: None,
            packing_from: None,
            packed_from: None,
            rendered_from: None,
            counts: RenderCounts::default(),
            progress: Progress::default(),
        }
    }

    // The handle this session reports its frames' progress to; a host reads it from another thread while a frame is drawn.
    pub fn progress(&self) -> Progress {
        self.progress.clone()
    }

    // Reports this session's frames to `progress` from now on.
    pub fn set_progress(&mut self, progress: Progress) {
        self.progress = progress;
    }

    // Runs `f` on the GPU engine with this session's progress handle set on it, so the engine reports its stages to this session's host.
    fn with_progress<T>(&mut self, f: impl FnOnce(&mut Engine) -> Result<T>) -> Result<T> {
        let progress = self.progress.clone();
        self.with_engine(|e| {
            if !e.progress().same(&progress) {
                e.set_progress(progress);
            }
            f(e)
        })
    }

    // Sets what a render keeps after it returns.
    pub fn set_memory_policy(&mut self, policy: MemoryPolicy) {
        if policy != self.memory {
            self.rendered_from = None;
        }
        self.memory = policy;
    }

    pub fn memory_policy(&self) -> MemoryPolicy {
        self.memory
    }

    // Sets the GPU memory budget's setting (lensed_gpu::budget) of the engine this session draws on: the engine it holds takes it now and the next scene set is cut to it, and an engine made later takes it too.
    pub fn set_budget(&mut self, setting: lensed_gpu::BudgetSetting) {
        set_slot_budget(&mut self.slot(), setting);
    }

    // Sets the share of the adapter's memory a compositor host lets its engines use (lensed_gpu::HostKind::Plugin's by default); the engines of a pool split it (crate::pool).
    pub fn set_memory_share(&mut self, share: Option<f64>) {
        self.memory_share = share;
    }

    pub fn memory_share(&self) -> Option<f64> {
        self.memory_share
    }

    // Releases what the engine does not need to draw its scene again (lensed_gpu::Trim); the next draw makes again what it uses and draws the same picture.
    pub fn trim(&mut self, level: lensed_gpu::Trim) {
        if let Some(e) = self.slot().engine.as_mut() {
            e.trim(level);
        }
    }

    // The times each stage was encoded since the engine was made (lensed_gpu::Engine::stage_runs), empty without an engine.
    pub fn stage_runs(&self) -> Vec<(&'static str, u64)> {
        self.slot().engine.as_ref().map_or_else(Vec::new, |e| e.stage_runs())
    }

    // What the engine holds on the GPU and what the memory model predicts for its scene, None without an engine.
    pub fn memory(&self) -> Option<lensed_gpu::MemoryReport> {
        self.slot().engine.as_ref().map(|e| e.memory())
    }

    // Drops the layers of the last render; layer and layer_names then find none, and the next render reads them back again.
    pub fn release_layers(&mut self) {
        self.rendered_from = None;
        let replaced = std::mem::take(&mut self.layers);
        self.freer.free(replaced);
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, EngineSlot> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner())
    }

    // Runs `f` on the GPU engine, which is made first when there is none.
    // An engine whose device was lost is dropped first, so every session on the slot uploads its scene to a new engine on a new device.
    pub fn with_engine<T>(&mut self, f: impl FnOnce(&mut Engine) -> Result<T>) -> Result<T> {
        let mut slot = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        if slot.engine.as_ref().is_some_and(|e| e.gpu().is_lost()) {
            slot.engine = None;
            slot.info.clear();
            slot.epoch = next_epoch();
        }
        if slot.engine.is_none() {
            let engine = new_engine(slot.options.clone())?;
            let s = engine.stats();
            slot.info = format!("{} ({}, {})", s.adapter, s.backend, s.layer_format);
            slot.engine = Some(engine);
        }
        if self.info.as_bytes() != slot.info.as_bytes() {
            self.info = std::ffi::CString::new(slot.info.clone()).unwrap_or_default();
        }
        f(slot.engine.as_mut().expect("the engine was made above"))
    }

    // Makes the GPU engine when there is none.
    fn engine(&mut self) -> Result<()> {
        self.with_engine(|_| Ok(()))
    }

    // True once the GPU engine is made.
    pub fn has_engine(&self) -> bool {
        self.slot().engine.is_some()
    }

    // Points the session at an engine slot of a pool; epochs are unique in the process, so the session uploads its scene again unless the slot still holds its last upload.
    pub fn use_engine(&mut self, handle: &EngineHandle) {
        if !Arc::ptr_eq(&self.shared, &handle.0) {
            self.shared = handle.0.clone();
            self.info = std::ffi::CString::default();
        }
    }

    // The engine slot the session draws on now.
    pub fn engine_handle(&self) -> EngineHandle {
        EngineHandle(self.shared.clone())
    }

    // Drops the GPU engine, for every session that shares it; the next call that draws makes a new one, and each session uploads its scene again.
    pub fn drop_engine(&mut self) {
        let mut slot = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        slot.engine = None;
        slot.info.clear();
        slot.epoch = next_epoch();
        self.info = std::ffi::CString::default();
    }

    // The engine's counters and the names of its adapter and backend; makes the engine when there is none yet.
    pub fn engine_stats(&mut self) -> Result<Stats> {
        self.with_engine(|e| Ok(e.stats()))
    }

    pub fn info(&self) -> &std::ffi::CStr {
        &self.info
    }

    fn touch(&mut self) {
        self.dirty = true;
        self.packed_override = None;
    }

    // Marks the scene as changed, so the next call that draws packs and uploads it again.
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    // Keeps (the default) or drops the parts of a packed scene between packs; without them every scene is packed from nothing, to the same bytes.
    pub fn set_pack_cache(&mut self, keep: bool) {
        self.keep_cache = keep;
        if !keep {
            self.pack_cache = PackCache::default();
            self.packed_plate = None;
        }
    }

    pub fn set_rig_json(&mut self, text: &str) -> Result<()> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("rig: invalid JSON: {e}"))?;
        self.apply_rig(value, self.patch.clone())
    }

    // Sets a JSON merge patch (RFC 7386) applied on top of the rig document, such as {"render": {"ghostScale": 0.5}}; null removes it.
    pub fn patch_rig(&mut self, text: &str) -> Result<()> {
        let patch: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("patch: invalid JSON: {e}"))?;
        if !(patch.is_object() || patch.is_null()) {
            return Err("patch: must be a JSON object or null".into());
        }
        match self.rig_value.clone() {
            Some(v) => self.apply_rig(v, patch),
            None => {
                self.patch = patch;
                Ok(())
            }
        }
    }

    // Sets the rig overrides, a JSON merge patch (RFC 7386) of rig fields applied on top of the rig document and under the host's patch; null removes them.
    pub fn set_rig_overrides(&mut self, text: &str) -> Result<()> {
        let overrides: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("rig overrides: invalid JSON: {e}"))?;
        if !(overrides.is_object() || overrides.is_null()) {
            return Err("rig overrides: must be a JSON object or null".into());
        }
        if overrides == self.overrides {
            return Ok(());
        }
        let previous = std::mem::replace(&mut self.overrides, overrides);
        match self.rig_value.clone() {
            Some(v) => self.apply_rig(v, self.patch.clone()).inspect_err(|_| self.overrides = previous),
            None => Ok(()),
        }
    }

    // Sets the view rows, {key: shown} for keys of VIEW_ROWS (other keys are ignored), folded into the rig after the patch: the layer switches of the app's quick panel (host/web/panes/layers.js applyToRig).
    pub fn set_view_rows(&mut self, text: &str) -> Result<()> {
        let rows: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("view rows: invalid JSON: {e}"))?;
        let rows = match rows {
            serde_json::Value::Object(m) => m,
            serde_json::Value::Null => serde_json::Map::new(),
            _ => return Err("view rows: must be a JSON object or null".into()),
        };
        if rows == self.view_rows {
            return Ok(());
        }
        self.view_rows = rows;
        match self.rig_value.clone() {
            Some(v) => self.apply_rig(v, self.patch.clone()),
            None => Ok(()),
        }
    }

    fn apply_rig(&mut self, value: serde_json::Value, patch: serde_json::Value) -> Result<()> {
        let mut merged = merge_rig(&value, &self.overrides, &patch, &self.view_rows);
        // The animated values of the frame are written into the document before it is normalized, so the prescription is solved from them.
        let animated = lensed_core::animation::values_at(&merged, self.frame as f64, &self.all_inputs())?;
        lensed_core::animation::write_values(&mut merged, &animated)?;
        let normalized = lensed_core::normalize_rig_value(&merged).map_err(|e| e.to_string())?;
        let rig = Rig::from_normalized_value(&normalized).map_err(|e| e.to_string())?;
        self.patch = patch;
        self.animated = animated;
        // The warnings of the document as it renders: the fields this build does not know and a focus clamped to the closest focus (lensed_core validate_rig).
        self.rig_warnings = lensed_core::validate_rig(&normalized).warnings;
        self.install_rig(Some(value), rig, true);
        Ok(())
    }

    // Sets draft quality (docs/RENDERING.md, Draft quality) for the packs that follow, or full quality with None; returns whether it changed.
    // A pack drafts the rig with lensed_pack::draft::drafted, as the browser engine's packer does, so the draft keeps the full rig's starburst wavelengths.
    pub fn set_draft(&mut self, draft: Option<DraftSettings>) -> bool {
        if self.draft == draft {
            return false;
        }
        self.draft = draft;
        self.touch();
        true
    }

    // Sets a rig that is normalized already, as a rig file or a scene document gives it.
    // The rig overrides, the patch, and the view rows apply to a rig set as JSON text (set_rig_json) and not to this one.
    // A plate the session holds is left as it is when the working space changes: the caller sets the plate of the new space.
    pub fn set_rig(&mut self, rig: Rig) {
        self.rig_warnings = rig.validate().warnings;
        self.install_rig(None, rig, false);
    }

    // The focus distance in mm from the first surface vertex that focuses the rig the session renders on a depth in mm from the plate camera center (lensed_pack focus_for_depth), from the rig document under the overrides, the patch, the view rows, and the frame's animated values.
    // A depth that is not finite or not positive, or at 1e9 mm or beyond, gives 1e9.
    pub fn focus_for_depth(&self, depth_mm: f64) -> Result<f64> {
        let Some(value) = self.rig_value.as_ref() else { return Err("focus for depth: no rig set as JSON text".into()) };
        let mut merged = merge_rig(value, &self.overrides, &self.patch, &self.view_rows);
        lensed_core::animation::write_values(&mut merged, &self.animated)?;
        lensed_pack::stages::depth_of_field::focus_for_depth(&merged, depth_mm).map_err(|e| e.to_string())
    }

    // The rig warnings of the rig the session renders, one line each: the fields this build does not know and a focus clamped to the closest focus (docs/schema/motion.md).
    pub fn rig_warnings(&self) -> &[String] {
        &self.rig_warnings
    }

    // Makes `rig` the session's rig, with the document it was normalized from when there is one; `convert` converts the held plate when the working space changes.
    fn install_rig(&mut self, value: Option<serde_json::Value>, rig: Rig, convert: bool) {
        let space_changed = convert && self.rig.as_ref().is_some_and(|r| r.working_space() != rig.working_space());
        if space_changed {
            // The plate is held in the working space, so a change of working space converts it.
            if let Some(p) = self.plate.as_mut() {
                let m = color::conversion(self.rig.as_ref().unwrap().working_space().into(), rig.working_space().into());
                color::apply(m.as_ref(), &mut p.data);
                self.plate_generation += 1;
            }
        }
        let same = self.rig.as_ref() == Some(&rig);
        self.rig_value = value;
        self.rig = Some(rig);
        if !same {
            // A track describes the scene, not the glass, so it survives a rig change.
            // The field table depends on the lens and is rebuilt on the next extraction.
            self.track_table.0 = None;
            self.touch();
        }
    }

    // The normalized rig, before the host's sensor size is applied (scene_rig applies it).
    pub fn rig(&self) -> Option<&Rig> {
        self.rig.as_ref()
    }

    pub fn set_sensor_size(&mut self, cols: u32, rows: u32) {
        let size = if cols == 0 || rows == 0 { None } else { Some([cols, rows]) };
        if size != self.sensor_size {
            self.sensor_size = size;
            self.touch();
        }
    }

    pub fn working_space(&self) -> WorkingSpace {
        self.rig.as_ref().map_or(WorkingSpace::Rec709, |r| r.working_space())
    }

    // Sets the plate from interleaved floats with `channels` per pixel (3 or 4, alpha ignored), rows top first, in `space`.
    pub fn set_plate(&mut self, width: u32, height: u32, channels: u32, data: Option<&[f32]>, space: Space) -> Result<()> {
        let Some(data) = data else {
            if self.plate.take().is_some() {
                self.plate_generation += 1;
            }
            self.touch();
            return Ok(());
        };
        if width == 0 || height == 0 {
            return Err("lensed_scene_set_plate: width and height must be > 0".into());
        }
        if channels != 3 && channels != 4 {
            return Err("lensed_scene_set_plate: channels must be 3 or 4".into());
        }
        let n = width as usize * height as usize;
        let m = color::conversion(space, self.working_space().into());
        let previous = self.plate.as_ref().filter(|p| (p.width, p.height) == (width, height)).map(|p| p.data.as_slice());
        let (rgb, same) = plate_rgb(data, width as usize, channels as usize, n, m.as_ref(), previous)
            .ok_or("lensed_scene_set_plate: the plate holds a value that is not finite")?;
        if !same {
            self.plate_generation += 1;
        }
        self.plate = Some(PlateImage { width, height, data: rgb });
        self.plate_space = space;
        self.touch();
        Ok(())
    }

    // Sets a plate that is in the rig's working space already, or clears it with None; layers of render come back in the working space.
    // The values are taken as they are: alpha was applied or dropped by whoever made the image, and values that are not finite are not refused.
    // The next pack compares the plate with the last packed one, as lensed_pack::pack_incremental does without a hint.
    pub fn set_plate_image(&mut self, plate: Option<PlateImage>) {
        if plate.is_some() || self.plate.is_some() {
            self.plate_generation += 1;
        }
        self.plate_unverified = true;
        self.plate = plate;
        self.plate_space = self.working_space().into();
        self.touch();
    }

    // Reads a plate file (EXR, PNG, or JPEG) into the rig's working space with lensed_pack::plate::read_plate and makes it the plate; returns the input color space id it was read as.
    pub fn read_plate(&mut self, path: &Path, options: &PlateOptions) -> Result<String> {
        let file = read_plate(path, options, self.working_space()).map_err(|e| e.to_string())?;
        self.set_plate_image(Some(file.image));
        Ok(file.colorspace)
    }

    // Sets or clears the layered plate of the depth of field stage (docs/schema/depthoffield.md), in the working space.
    pub fn set_depth_plate(&mut self, plate: Option<lensed_pack::DepthPlateImage>) {
        self.set_shared_depth_plate(plate.map(std::sync::Arc::new));
    }

    // Sets or clears the depth plate as a shared image, which a scene input can hold too.
    // A plate equal to the one held in its size, layer count, and the bits of every value (same_depth_plate) keeps the held one, so the scene packed from it stays the scene the engine holds.
    pub fn set_shared_depth_plate(&mut self, plate: Option<std::sync::Arc<lensed_pack::DepthPlateImage>>) {
        let same = match (&self.depth_plate, &plate) {
            (None, None) => true,
            (Some(a), Some(b)) => same_depth_plate(a, b),
            _ => false,
        };
        if !same {
            self.depth_plate = plate;
        }
        self.touch();
    }

    // Reads the layers of a depth plate (lensed_pack::plate::read_depth_plate) into the working space and makes them the depth plate.
    pub fn read_depth_plate(&mut self, files: &[lensed_pack::plate::DepthLayerFile], options: &lensed_pack::plate::DepthPlateOptions) -> Result<()> {
        let plate = lensed_pack::plate::read_depth_plate(files, options, self.working_space()).map_err(|e| e.to_string())?;
        self.set_depth_plate(Some(plate));
        Ok(())
    }

    // Sets the depth plate from a host's buffers: `layers` layers nearest first of width times height pixels, premultiplied RGBA linear in `space` and depth along the axis in mm, rows top first; None clears it.
    // The RGB is converted to the working space and the edge depths are filled (lensed_pack::plate::fill_edge_depth).
    pub fn set_depth_plate_from(&mut self, width: u32, height: u32, layers: u32, data: Option<(&[f32], &[f32])>, space: Space) -> Result<()> {
        let Some((rgba, depth_mm)) = data else {
            self.set_depth_plate(None);
            return Ok(());
        };
        if width == 0 || height == 0 || !(1..=3).contains(&layers) {
            return Err("lensed_scene_set_depth_plate: width and height must be > 0 and layers 1 to 3".into());
        }
        let n = width as usize * height as usize * layers as usize;
        if rgba.len() != 4 * n || depth_mm.len() != n {
            return Err("lensed_scene_set_depth_plate: the buffers do not match the size and layers".into());
        }
        let m = color::conversion(space, self.working_space().into());
        let mut rgba = rgba.to_vec();
        if let Some(m) = &m {
            for px in rgba.as_chunks_mut::<4>().0 {
                let mut c = [px[0], px[1], px[2]];
                color::apply(Some(m), &mut c);
                px[..3].copy_from_slice(&c);
            }
        }
        let mut plate = lensed_pack::DepthPlateImage { width, height, layers, rgba, depth_mm: depth_mm.to_vec() };
        lensed_pack::plate::fill_edge_depth(&mut plate);
        self.set_depth_plate(Some(plate));
        Ok(())
    }

    pub fn depth_plate(&self) -> Option<&lensed_pack::DepthPlateImage> {
        self.depth_plate.as_deref()
    }

    pub fn plate(&self) -> Option<&PlateImage> {
        self.plate.as_ref()
    }

    pub fn set_emitters(&mut self, list: Vec<Emitter>) {
        self.emitters = list;
        self.touch();
    }

    pub fn emitters(&self) -> &[Emitter] {
        &self.emitters
    }

    // Appends a manual source to the scene's emitters: a disk of `radius_px` pixels around continuous pixel (col, row) of the host's frame (the sensor size), of linear `radiance` (lensed_core::sources::plate_pixel_emitter), named manual:<index> for its flicker.
    // Its direction is the one whose direct path image lands on the pixel (lensed_pack::optics::image_direction, imageDirection in core/starburst.js), as the app places its manual source.
    // The emitters already set, the tracked ones of a plate among them, are kept as they are; the source draws its flares and not a disk of its own.
    pub fn add_manual_source(&mut self, col: f64, row: f64, radius_px: f64, radiance: [f64; 3], index: usize) -> Result<()> {
        let rig = self.scene_rig()?;
        let mut e = lensed_core::sources::plate_pixel_emitter(&rig, rig.sensor.cols as usize, rig.sensor.rows as usize, col, row, radius_px, radiance)
            .map_err(|e| e.to_string())?;
        let [x, y] = lensed_core::sensor::pixel_to_sensor(&rig, col, row);
        e.dir = lensed_pack::optics::image_direction(&rig, x, y).map_err(|e| e.to_string())?;
        e.manual_index = Some(index);
        // The manual source adds its flares and not a disk of its own, as the disk drawn on black and extracted did before: it counts as a source on the frame (lensed_pack's from_plate).
        e.pixel_count = Some(((std::f64::consts::PI * radius_px * radius_px).round() as usize).max(1));
        self.emitters.push(e);
        self.touch();
        Ok(())
    }

    // Makes the emitters of a scene lights document the scene's emitters, and returns their number.
    pub fn set_scene_lights(&mut self, scene: &SceneLights) -> std::result::Result<usize, LightsError> {
        let rig = self.scene_rig().map_err(LightsError::Rig)?;
        let list = scene_light_emitters(scene, &rig).map_err(LightsError::Lights)?;
        let count = list.len();
        self.set_emitters(list);
        self.take_camera_inputs(scene, &rig)?;
        Ok(count)
    }

    // Adds the emitters of a scene lights document to the scene's emitters, and returns the number added.
    // The emitters already set that lie within the rig's sources.track.matchRadiusDeg beyond the disk of a scene light are dropped (lensed_core::sources::merge_scene_sources).
    pub fn add_scene_lights(&mut self, scene: &SceneLights) -> std::result::Result<usize, LightsError> {
        let rig = self.scene_rig().map_err(LightsError::Rig)?;
        let list = scene_light_emitters(scene, &rig).map_err(LightsError::Lights)?;
        let count = list.len();
        let plate = std::mem::take(&mut self.emitters);
        self.set_emitters(merge_scene_sources(plate, list, rig.sources.track.match_radius_deg));
        self.take_camera_inputs(scene, &rig)?;
        Ok(count)
    }

    // Sets the frame number: the frame of the rig's animated values, the flicker, and the sensor noise and grain.
    // A frame whose animated values the rig cannot take is an error, and the rig of the frame before stays.
    pub fn set_frame(&mut self, frame: u32) -> Result<()> {
        if frame != self.frame {
            self.frame = frame;
            self.touch();
            self.animate()?;
        }
        Ok(())
    }

    // Sets the host's inputs, a JSON object of numbers by name ({"focalLength": 50, "focusDistance": 2000}) that the input channels of the rig's animation section read; null removes them.
    pub fn set_inputs(&mut self, text: &str) -> Result<()> {
        let inputs: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("inputs: invalid JSON: {e}"))?;
        let inputs = match inputs {
            serde_json::Value::Object(m) => m,
            serde_json::Value::Null => serde_json::Map::new(),
            _ => return Err("inputs: must be a JSON object or null".into()),
        };
        if inputs == self.inputs {
            return Ok(());
        }
        let previous = std::mem::replace(&mut self.inputs, inputs);
        self.animate().inspect_err(|_| self.inputs = previous)
    }

    // Normalizes the rig document again when its animated values at the session's frame and inputs differ from the ones the rig holds.
    fn animate(&mut self) -> Result<()> {
        let Some(value) = self.rig_value.clone() else { return Ok(()) };
        let merged = merge_rig(&value, &self.overrides, &self.patch, &self.view_rows);
        if lensed_core::animation::values_at(&merged, self.frame as f64, &self.all_inputs())? == self.animated {
            return Ok(());
        }
        self.apply_rig(value, self.patch.clone())
    }

    // The inputs the input channels read: the scene camera's, with the host's on top.
    fn all_inputs(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut all = self.camera_inputs.clone();
        for (k, v) in &self.inputs {
            all.insert(k.clone(), v.clone());
        }
        all
    }

    // Takes the camera inputs of a scene lights document, and normalizes the rig again when they change its animated values.
    fn take_camera_inputs(&mut self, scene: &SceneLights, rig: &Rig) -> std::result::Result<(), LightsError> {
        let inputs = lensed_core::animation::camera_inputs(scene, rig);
        if inputs == self.camera_inputs {
            return Ok(());
        }
        let previous = std::mem::replace(&mut self.camera_inputs, inputs);
        self.animate().map_err(|e| {
            self.camera_inputs = previous;
            LightsError::Rig(e)
        })
    }

    // The animated values written into the rig: each channel's path and its value at the session's frame and inputs.
    pub fn animated(&self) -> &[(String, f64)] {
        &self.animated
    }

    pub fn frame(&self) -> u32 {
        self.frame
    }

    // Sets the value recorded in the `source` field of the scenes packed from here on.
    pub fn set_source(&mut self, source: serde_json::Value) {
        self.source = source;
        self.touch();
    }

    pub fn load_packed(&mut self, path: &Path) -> Result<()> {
        if !path.is_file() {
            return Err(format!("lensed_scene_load_packed: {} is not a file", path.display()));
        }
        self.packed_override = Some(path.to_path_buf());
        self.dirty = true;
        Ok(())
    }

    // The rig with the host's sensor size applied.
    // The host's frame sets the sensor height as a plate loaded in the app does (frame_sensor_height in lensed-core): square pixels, or the lens's nominal squeeze for a desqueezed plate.
    pub fn scene_rig(&self) -> Result<Rig> {
        let mut rig = self.rig.clone().ok_or("no rig set: call lensed_scene_set_rig_json first")?;
        if let Some([cols, rows]) = self.sensor_size {
            rig.sensor.cols = cols;
            rig.sensor.rows = rows;
            rig.sensor.height = lensed_core::sensor::frame_sensor_height(&rig, cols as f64, rows as f64, true);
        }
        Ok(rig)
    }

    // The rig extraction and tracking use: the scene rig with `threshold` (the rig's sources.threshold when negative).
    fn extraction_rig(&self, threshold: f64) -> Result<Rig> {
        let mut rig = self.scene_rig()?;
        if threshold >= 0.0 {
            rig.sources.threshold = threshold;
        }
        Ok(rig)
    }

    // Brings the tracker history in line with what every tracked frame depends on besides its plate, clearing it when that changed.
    fn sync_track_context(&mut self, rig: &Rig) -> Result<()> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut sources = rig.sources.clone();
        // The host's request to track overrides the rig's own switch, and the backward switch only says whether the backward pass is added, so neither is part of the key.
        sources.track.enabled = true;
        sources.track.backward = true;
        serde_json::to_string(&sources).map_err(|e| e.to_string())?.hash(&mut h);
        (rig.sensor.cols, rig.sensor.rows).hash(&mut h);
        let key = h.finish();
        if self.track_context != Some(key) {
            self.track_history.clear();
            self.back_history.clear();
            self.track_context = Some(key);
        }
        Ok(())
    }

    // Key of the plate set now: its size and every value (plate_key_of), taken once per plate generation.
    fn plate_key(&mut self) -> Result<u64> {
        let plate = self.plate.as_ref().ok_or("no plate set")?;
        match self.plate_key {
            Some((generation, key)) if generation == self.plate_generation => Ok(key),
            _ => {
                let key = plate_key_of(plate);
                self.plate_key = Some((self.plate_generation, key));
                Ok(key)
            }
        }
    }

    // The emitters source extraction (emitters_from_luminance) finds on the plate set now with `rig`, kept for the plate generation and the rig they were found with.
    fn luminance_emitters(&mut self, rig: &Rig) -> Result<Vec<Emitter>> {
        if let Some((generation, r, found)) = &self.extracted {
            if *generation == self.plate_generation && r == rig {
                return Ok(found.clone());
            }
        }
        let plate = self.plate.as_ref().ok_or("no plate set")?;
        let view = ImageView { width: plate.width as usize, height: plate.height as usize, data: &plate.data };
        let found = emitters_from_luminance(&view, rig).map_err(|e| e.to_string())?;
        self.extracted = Some((self.plate_generation, rig.clone(), found.clone()));
        Ok(found)
    }

    // The earliest frame after `frame` the backward pass from `last` holds a state for, for the extraction `threshold`; a host steps the backward pass from the frame before it (or from `last`) down to `frame` (docs/PLUGINS.md, Tracking).
    pub fn track_backward_earliest_after(&mut self, threshold: f64, frame: u32, last: u32) -> Result<Option<u32>> {
        let rig = self.extraction_rig(threshold)?;
        self.sync_track_context(&rig)?;
        if self.back_last != Some(last) {
            self.back_history.clear();
            self.back_last = Some(last);
        }
        Ok(self.back_history.range(frame.saturating_add(1)..).next().map(|(f, _)| *f))
    }

    // Steps the backward pass from `last` to the frame set now, on the plate set now: from the state of the frame after it, or from no tracks at `last` or when the pass holds no state after it.
    // A frame stepped before on the same plate keeps its state; one stepped on another plate drops the frames before it, since they were tracked from what it was.
    pub fn track_backward(&mut self, threshold: f64, last: u32) -> Result<()> {
        let mut rig = self.extraction_rig(threshold)?;
        rig.sources.track.enabled = true;
        self.sync_track_context(&rig)?;
        if self.back_last != Some(last) {
            self.back_history.clear();
            self.back_last = Some(last);
        }
        let frame = self.frame;
        let plate_key = self.plate_key()?;
        if self.back_history.get(&frame).is_some_and(|t| t.plate_key == plate_key) {
            return Ok(());
        }
        self.plate.as_ref().ok_or("lensed_scene_track_backward: no plate set")?;
        let found = self.luminance_emitters(&rig)?;
        if self.track_table.0.is_none() {
            self.track_table.0 = Some(FieldTable::for_rig(&rig).map_err(|e| e.to_string())?);
        }
        let previous = if frame >= last { None } else { self.back_history.get(&(frame + 1)).map(|t| t.state.clone()) };
        let state = track_emitters(&previous.unwrap_or_default(), found, &rig, 1.0, self.track_table.0.as_mut()).map_err(|e| e.to_string())?;
        self.back_history = self.back_history.split_off(&frame);
        self.back_history.insert(frame, TrackedFrame { plate_key, state });
        Ok(())
    }

    // The latest frame before `frame` the tracker holds a state for, for the extraction `threshold`; a host tracks the frames from the one after it up to `frame` before `frame` itself (docs/PLUGINS.md, Tracking).
    pub fn track_latest_before(&mut self, threshold: f64, frame: u32) -> Result<Option<u32>> {
        let rig = self.extraction_rig(threshold)?;
        self.sync_track_context(&rig)?;
        Ok(self.track_history.range(..frame).next_back().map(|(f, _)| *f))
    }

    // Forgets every tracked frame.
    pub fn track_clear(&mut self) {
        self.track_history.clear();
        self.back_history.clear();
    }

    // Runs source extraction on the plate with `threshold` (the rig's sources.threshold when negative), optionally through the tracker (lensed_core::track, core/track.js), and makes the result the scene's emitters.
    // A tracked frame starts from the state of the frame before it when the history holds one, else from no tracks; a frame tracked before on the same plate gives the same state again.
    // Tracking a frame on a plate it was not tracked on drops the frames after it, since they were tracked from what it was.
    pub fn extract_emitters(&mut self, threshold: f64, track: bool) -> Result<()> {
        let mut rig = self.extraction_rig(threshold)?;
        self.plate.as_ref().ok_or("lensed_scene_extract_emitters: no plate set")?;
        if !track {
            let span = profile::span("extract.luminance");
            let found = self.luminance_emitters(&rig)?;
            span.end();
            self.tracked_frame = None;
            self.set_emitters(found);
            return Ok(());
        }
        let span = profile::span("extract.plateKey");
        let plate_key = self.plate_key()?;
        span.end();
        // The ABI flag is the host's request to track, so it overrides the rig's own switch.
        rig.sources.track.enabled = true;
        self.sync_track_context(&rig)?;
        let frame = self.frame;
        let reuse = self.track_history.get(&frame).filter(|t| t.plate_key == plate_key).map(|t| t.state.clone());
        let state = match reuse {
            Some(state) => state,
            None => {
                self.plate.as_ref().ok_or("lensed_scene_extract_emitters: no plate set")?;
                let span = profile::span("extract.luminance");
                let found = self.luminance_emitters(&rig)?;
                span.end();
                let span = profile::span("extract.fieldTable");
                if self.track_table.0.is_none() {
                    self.track_table.0 = Some(FieldTable::for_rig(&rig).map_err(|e| e.to_string())?);
                }
                span.end();
                let span = profile::span("extract.track");
                let previous = frame.checked_sub(1).and_then(|p| self.track_history.get(&p)).map(|t| t.state.clone()).unwrap_or_default();
                let state = track_emitters(&previous, found, &rig, 1.0, self.track_table.0.as_mut()).map_err(|e| e.to_string())?;
                span.end();
                let _ = self.track_history.split_off(&frame.saturating_add(1));
                self.track_history.insert(frame, TrackedFrame { plate_key, state: state.clone() });
                state
            }
        };
        // With sources.track.backward, the frame also takes the sources the backward pass carries to it from after it (backward_extras, core/track.js trackSequence), when the pass holds the frame.
        let mut list = state.emitters.clone();
        if rig.sources.track.backward {
            if let Some(back) = self.back_history.get(&frame) {
                list.extend(backward_extras(&state.emitters, &back.state.emitters, &rig));
            }
        }
        // The track id keys each source's flicker (lensed_core::flicker::flicker_source_key), so the gain follows the source from frame to frame.
        // The carried flag keeps a carried source from drawing a disk of its own (lensed_pack's from_plate).
        let out: Vec<Emitter> = list.iter().map(|te| Emitter { track_id: Some(te.track_id), carried: te.carried, ..te.emitter.clone() }).collect();
        self.tracked_frame = Some(frame);
        self.tracked_list = list;
        self.set_emitters(out);
        Ok(())
    }

    // Where the tracked sources of the last tracked extraction fall on the plate, for a host's display (TrackedSource); empty after an untracked extraction.
    pub fn tracked_sources(&self) -> Result<Vec<TrackedSource>> {
        if self.tracked_frame.is_none() {
            return Ok(Vec::new());
        }
        let rig = self.scene_rig()?;
        let cols = rig.sensor.cols as f64;
        let rows = rig.sensor.rows as f64;
        let pitch = rig.sensor.width / cols;
        // The image scale [across, down] of each source's distance (lensed_core::sensor::image_scale), kept for the last distance.
        let mut scales: Option<(Option<f64>, [f64; 2])> = None;
        let mut scale_at = |distance: Option<f64>| -> Result<[f64; 2]> {
            if let Some((d, k)) = scales {
                if d == distance {
                    return Ok(k);
                }
            }
            let k = lensed_core::sensor::image_scale(&rig, distance).map_err(|e| e.to_string())?;
            let k = [k[0].abs(), k[1].abs()];
            scales = Some((distance, k));
            Ok(k)
        };
        // Plate pixel of a direction at the image scale, rows top first, or None at or behind the lens plane; the sensor image is inverted (core/sources.js fieldPosition).
        let pixel = |dir: &[f64; 3], [across, down]: [f64; 2]| {
            lensed_core::sources::field_position(dir, &rig, down, across)
                .sensor
                .map(|[x, y]| [(0.5 - x / rig.sensor.width) * cols, (y / rig.sensor.height + 0.5) * rows])
        };
        let mut out = Vec::with_capacity(self.tracked_list.len());
        for te in &self.tracked_list {
            let k = scale_at(te.emitter.distance_mm)?;
            out.push((te, k));
        }
        Ok(out
            .into_iter()
            .map(|(te, k)| {
                let at = pixel(&te.emitter.dir, k);
                let next = te.velocity.and_then(|v| pixel(&rotate(te.emitter.dir, v), k));
                let [x, y] = at.unwrap_or([f64::NAN, f64::NAN]);
                let [vx, vy] = match (at, next) {
                    (Some(a), Some(b)) => [b[0] - a[0], b[1] - a[1]],
                    _ => [0.0, 0.0],
                };
                TrackedSource {
                    track_id: te.track_id,
                    carried: te.carried,
                    backward: te.carried_backward,
                    carried_frames: te.carried_frames,
                    fade: te.carry_fade,
                    x,
                    y,
                    radius: te.emitter.angular_radius.tan() * k[1] / pitch,
                    vx,
                    vy,
                }
            })
            .collect())
    }

    // Packs the scene of the inputs set now (or loads the packed scene file of load_packed), without drawing it; needs no GPU engine.
    pub fn pack(&mut self) -> Result<PackedScene> {
        self.packing_from = None;
        self.progress.phase(progress::PACKING, "");
        if let Some(p) = &self.packed_override {
            return PackedScene::load(p).map_err(|e| e.to_string());
        }
        let from = self.packed_inputs();
        let span = profile::span("render.pack.input");
        let (rig, options) = drafted(&self.scene_rig()?, self.draft.as_ref(), Default::default()).map_err(|e| e.to_string())?;
        // Each texture image the rig names is read from the texture root once; without a root, a rig that names one is an error rather than a frame without that component.
        for path in lensed_pack::textures::texture_paths(&rig) {
            if self.images.get(&path).is_some() {
                continue;
            }
            let Some(root) = &self.texture_root else { return Err(format!("texture images are not decoded by this host (the rig names {path})")) };
            let image = lensed_pack::textures::read_gray(&root.join(&path)).map_err(|e| e.to_string())?;
            self.images.insert(&path, image);
        }
        // The plate and the emitters move into the scene input for the pack and back into the state after it.
        let mut input = SceneInput {
            depth_plate: self.depth_plate.clone(),
            rig,
            emitters: std::mem::take(&mut self.emitters),
            plate: self.plate.take(),
            frame: self.frame,
            source: self.source.clone(),
            options,
            images: self.images.clone(),
        };
        span.end();
        // The cache skips its own comparison of the plate: the plate generation tells whether the plate is the one of the last pack.
        // A plate set by set_plate_image was not compared with the one before it, so the cache compares that one.
        if !self.plate_unverified {
            self.pack_cache.next_plate_same(self.packed_plate == Some(self.plate_generation));
        }
        let scene = pack_incremental(&mut self.pack_cache, &input).map_err(|e| e.to_string());
        self.emitters = std::mem::take(&mut input.emitters);
        self.plate = input.plate.take();
        if scene.is_ok() {
            self.packed_plate = Some(self.plate_generation);
            self.plate_unverified = false;
            self.packing_from = from;
        }
        if !self.keep_cache {
            self.pack_cache = PackCache::default();
            self.packed_plate = None;
        }
        scene
    }

    // Uploads a packed scene to the engine, which draws it until a scene input changes.
    // The session does not know which inputs a scene handed in here was packed from, so the next call that draws packs again when an input was set meanwhile.
    pub fn set_scene(&mut self, scene: PackedScene) -> Result<()> {
        self.upload(scene, None)
    }

    // Uploads a scene packed from `from` (None when not known).
    fn upload(&mut self, scene: PackedScene, from: Option<PackedFrom>) -> Result<()> {
        self.packed_from = None;
        self.progress.phase(progress::UPLOADING, "");
        self.with_progress(|e| e.set_scene(scene).map_err(|e| e.to_string()))?;
        let mut slot = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        slot.epoch = next_epoch();
        self.uploaded = Some(slot.epoch);
        self.dirty = false;
        self.packed_from = from;
        self.counts.uploads += 1;
        Ok(())
    }

    // The inputs a pack of the scene set now would read, or None when they cannot be compared (no rig, or a packed scene file stands in).
    fn packed_inputs(&self) -> Option<PackedFrom> {
        if self.packed_override.is_some() {
            return None;
        }
        Some(PackedFrom {
            rig: self.scene_rig().ok()?,
            emitters: self.emitters.clone(),
            plate_generation: self.plate_generation,
            depth_plate: self.depth_plate.clone(),
            frame: self.frame,
            source: self.source.clone(),
            texture_root: self.texture_root.clone(),
            draft: self.draft.clone(),
        })
    }

    // What a render of `view` would make its layers from, or None when that cannot be compared.
    fn render_inputs(&self, view: &ViewSettings) -> Option<RenderedFrom> {
        Some(RenderedFrom { scene: self.packed_inputs()?, plate_space: self.plate_space, view: view.clone() })
    }

    // The scenes this session uploaded and the renders it drew.
    pub fn counts(&self) -> RenderCounts {
        self.counts
    }

    // True when the layers the session holds are those a render of `view` would make now: every scene input, the plate's color space, and the view equal those of the last render, and its layers were not released.
    // A render of such a view returns at once with the layers it holds.
    pub fn has_render(&self, view: &ViewSettings) -> bool {
        self.rendered && self.rendered_from.is_some() && self.rendered_from == self.render_inputs(view)
    }

    // True when the engine holds a scene, this session's or another's.
    pub fn has_scene(&self) -> bool {
        self.slot().engine.as_ref().is_some_and(|e| e.scene().is_some())
    }

    // The size in pixels of the layers of the scene the engine holds.
    pub fn layer_size(&self) -> Option<[u32; 2]> {
        self.slot().engine.as_ref().and_then(|e| e.scene()).map(|s| s.layer_size())
    }

    // True when the engine holds another scene or none, or an input was set since this session's last upload to a value other than the one that scene was packed from.
    // Inputs set again to the values of the uploaded scene (a host that sets every input before each render) leave the scene as it is.
    fn needs_scene(&mut self) -> bool {
        // An engine on a lost device is dropped here, before the epoch is read, so the scene is uploaded to the engine that replaces it.
        {
            let mut slot = self.slot();
            if slot.engine.as_ref().is_some_and(|e| e.gpu().is_lost()) {
                slot.engine = None;
                slot.info.clear();
                slot.epoch = next_epoch();
            }
        }
        if self.uploaded != Some(self.slot().epoch) {
            return true;
        }
        if !self.dirty {
            return false;
        }
        if self.packed_from.is_some() && self.packed_from == self.packed_inputs() {
            self.dirty = false;
            return false;
        }
        true
    }

    // Packs and uploads the scene when the engine does not hold it.
    // A frame canceled before its scene is packed (Progress::canceled) returns the CANCELED error at once.
    fn sync_scene(&mut self) -> Result<()> {
        if self.progress.canceled() {
            return Err(progress::CANCELED.into());
        }
        if self.needs_scene() {
            let scene = self.pack()?;
            let from = self.packing_from.take();
            self.upload(scene, from)?;
        }
        Ok(())
    }

    // Reads back the layers of `request` as the engine gives them: each at its own resolution, in the working space, as float32 or float16, with nothing upsampled or composited.
    // The layers of the last render (layer, layer_names) are left as they are.
    pub fn read_layers(&mut self, request: &LayerRequest) -> Result<LayerSet> {
        self.sync_scene()?;
        self.with_progress(|e| e.read_layers(request).map_err(|e| e.to_string()))
    }

    // Draws the frame of `view` without reading it back.
    pub fn draw(&mut self, view: &View) -> Result<()> {
        self.sync_scene()?;
        self.with_progress(|e| e.render(view).map_err(|e| e.to_string()))
    }

    // Waits until the GPU has finished the work submitted to it.
    pub fn wait(&mut self) -> Result<()> {
        self.with_engine(|e| e.wait().map_err(|e| e.to_string()))
    }

    // Draws the frame of `view` display encoded as RGBA8 at `size` pixels (Engine::display), and reads those bytes back.
    pub fn display(&mut self, view: &View, size: [u32; 2]) -> Result<DisplayFrame> {
        self.sync_scene()?;
        self.with_progress(|e| e.display(view, size).map_err(|e| e.to_string()))
    }

    // Reads back the linear composite of `view` at `exposure` stops, at the sensor resolution.
    pub fn readback(&mut self, view: &View, exposure: f64) -> Result<Image> {
        self.sync_scene()?;
        self.with_progress(|e| {
            e.set_view(view);
            e.readback(exposure).map_err(|e| e.to_string())
        })
    }

    // Draws the scene once, reads back the view's layers (every layer when it names none) at the sensor resolution, and composites them with the view's gains when the composite is asked for.
    // A view and inputs equal to those of the last render return at once with its layers (has_render).
    // `cancelled` is asked between the steps and, through lensed_core::progress::with_cancel_check, between the engine's units of GPU work.
    pub fn render(&mut self, view: &ViewSettings, cancelled: &dyn Fn() -> bool) -> Result<()> {
        progress::with_cancel_check(cancelled, || self.render_checked(view, cancelled))
    }

    fn render_checked(&mut self, view: &ViewSettings, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let wanted = self.render_inputs(view);
        if self.rendered && wanted.is_some() && self.rendered_from == wanted {
            return Ok(());
        }
        self.rendered_from = None;
        if self.needs_scene() {
            let span = profile::span("render.pack");
            let scene = self.pack()?;
            let from = self.packing_from.take();
            span.end();
            if cancelled() {
                return Err("render cancelled".into());
            }
            let span = profile::span("render.upload");
            self.upload(scene, from)?;
            span.end();
        }
        let tint = self.tint_matrix();
        let (relensed, scene_exposure) = self.with_engine(|e| {
            let scene = e.scene().ok_or("no scene")?;
            Ok((scene.relensed(), scene.render.exposure))
        })?;
        let exposure = view.exposure.unwrap_or(scene_exposure);
        let mut request = view.request(exposure);
        request.per_ghost = if view.per_ghost { PerGhost::All } else { PerGhost::None };
        let span = profile::span("render.readLayers");
        let release_readback = self.memory.release_readback;
        let set = self.with_progress(|e| {
            let set = e.read_layers(&request).map_err(|e| e.to_string());
            if release_readback {
                e.release_readback();
            }
            set
        })?;
        span.end();
        if cancelled() {
            return Err("render cancelled".into());
        }
        let (w, h) = (set.width as usize, set.height as usize);
        let span = profile::span("render.convert");
        let mut layers: Vec<LayerImage> = set
            .layers
            .into_iter()
            .map(|l| {
                let name = match (l.key.as_str(), &l.id) {
                    ("ghost", Some(id)) => ghost_layer_name(id),
                    (k, _) => k.to_string(),
                };
                let (lw, lh, empty) = (l.width as usize, l.height as usize, l.empty);
                let floats = l.into_floats();
                // A layer read back with every bit zero upsamples to zeros.
                if empty {
                    let data = if (lw, lh) == (w, h) { floats } else { vec![0f32; w * h * 3] };
                    return LayerImage { name, data, empty };
                }
                let _span = profile::span("render.convert.upsample");
                LayerImage { name, data: upsample_all(floats, lw, lh, w, h), empty }
            })
            .collect();
        span.end();
        if view.wants_composite() {
            let _span = profile::span("render.composite");
            let composite = composite(&layers, view, exposure, relensed, tint, w * h * 3, w * 3);
            layers.push(LayerImage { name: COMPOSITE.into(), data: composite, empty: false });
        }
        // Layers come back in the plate's color space; the dust layer is a gain and stays as it is.
        let span = profile::span("render.color");
        if let Some(m) = color::conversion(self.working_space().into(), self.plate_space) {
            // An empty layer is left alone when the conversion takes a +0.0 pixel to +0.0 in every channel.
            let mut zero = [0f32; 3];
            color::apply(Some(&m), &mut zero);
            let keeps_zero = zero.iter().all(|v| v.to_bits() == 0);
            for l in layers.iter_mut().filter(|l| l.name != "dust" && !(l.empty && keeps_zero)) {
                for_rows(&mut l.data, w * 3, |_, row| color::apply(Some(&m), row));
                l.empty = false;
            }
        }
        span.end();
        if self.memory.keep_requested_only {
            if let Some(names) = &view.layers {
                layers.retain(|l| names.contains(&l.name) || (view.per_ghost && l.name.starts_with("ghost_")));
            }
        }
        self.width = set.width;
        self.height = set.height;
        let replaced = std::mem::replace(&mut self.layers, layers);
        self.freer.free(replaced);
        self.rendered = true;
        self.rendered_from = wanted;
        self.counts.draws += 1;
        Ok(())
    }

    // The flare tint (render.flareTint) as a matrix on working space RGB: the tint multiplies each channel of the plate's color space, the host's, so in the working space it is that diagonal conjugated by the conversion (identity while the tint is off).
    fn tint_matrix(&self) -> [f32; 9] {
        let t = self.rig.as_ref().map_or([1.0; 3], |r| r.render.flare_tint.factor()).map(|c| c as f32);
        let diag = [t[0], 0.0, 0.0, 0.0, t[1], 0.0, 0.0, 0.0, t[2]];
        let (Some(to_plate), Some(from_plate)) =
            (color::conversion(self.working_space().into(), self.plate_space), color::conversion(self.plate_space, self.working_space().into()))
        else {
            return diag;
        };
        mul3(&from_plate, &mul3(&diag, &to_plate))
    }

    pub fn layer(&self, name: &str) -> Option<&LayerImage> {
        self.layers.iter().find(|l| l.name == name)
    }

    pub fn layer_names(&self) -> Vec<&str> {
        self.layers.iter().map(|l| l.name.as_str()).collect()
    }
}

// How the composite takes a registry layer: "light" (times its gain and 2^exposure), "difference" (times its gain), "plate" (times its gain), "mask" (multiplies the rest), or "none".
pub fn layer_mix(name: &str) -> &'static str {
    if SUM_LAYERS.contains(&name) {
        "light"
    } else if DIFFERENCE_LAYERS.contains(&name) {
        "difference"
    } else if name == "plate" {
        "plate"
    } else if name == "dust" {
        "mask"
    } else {
        "none"
    }
}

// The sum layers that add to the beauty frame (docs/ENGINE.md, Layers).
const SUM_LAYERS: [&str; 9] = ["primary", "ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation"];

// The difference layers of the sensor response.
const DIFFERENCE_LAYERS: [&str; 3] = ["response", "noise", "grain"];

// The product of two row major 3 by 3 matrices.
fn mul3(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    let mut out = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            out[r * 3 + c] = (0..3).map(|k| a[r * 3 + k] * b[k * 3 + c]).sum();
        }
    }
    out
}

// The sum layers the flare tint (render.flareTint) multiplies: the layers the app draws into its ghost and pattern layers (kernels/composite.wgsl).
const TINTED_LAYERS: [&str; 6] = ["ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter"];

// The composite of docs/PLUGINS.md: (2^exposure times the gained sum layers plus the gained plate) times the gained dust map, plus the gained difference layers.
// The tinted layers also take `tint`, a row major matrix on RGB (Session::tint_matrix).
// In relensed mode the plate is already in the primary layer, so the plate term is left out.
// An empty layer (every value +0.0) with finite factors adds a signed zero to every value, which leaves the value as it is unless it is -0.0.
// Before the dust term no value is -0.0, since the sum starts at +0.0 and a sum of floats is -0.0 only when both terms are, so empty sum layers and an empty plate are left out.
// The dust term can make -0.0, so after it an empty difference layer is left out only when there is no dust layer.
// Rows of `row_len` values are composited across the available cores; every value takes the terms in the same order, so the result does not depend on the split.
fn composite(layers: &[LayerImage], view: &ViewSettings, exposure: f64, relensed: bool, tint: [f32; 9], len: usize, row_len: usize) -> Vec<f32> {
    // One term of the composite, applied to every value in order.
    enum Term<'a> {
        // out += g times the matrix t on the layer's RGB.
        Sum(&'a [f32], f32, [f32; 9]),
        // out += g times the layer.
        Add(&'a [f32], f32),
        // out *= 1 + g times (the layer minus 1).
        Mask(&'a [f32], f32),
    }
    let gain = |name: &str| view.gains.get(name).copied().unwrap_or(1.0);
    let find = |name: &str| layers.iter().find(|l| l.name == name);
    let e = 2f64.powf(exposure) as f32;
    let mut terms: Vec<Term> = Vec::new();
    for name in SUM_LAYERS {
        if let Some(l) = find(name) {
            let g = gain(name) * e;
            let t = if TINTED_LAYERS.contains(&name) { tint } else { [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] };
            if l.empty && g.is_finite() && t.iter().all(|v| v.is_finite()) {
                continue;
            }
            if g != 0.0 {
                terms.push(Term::Sum(&l.data, g, t));
            }
        }
    }
    if !relensed {
        if let Some(l) = find("plate") {
            let g = gain("plate");
            if g != 0.0 && !(l.empty && g.is_finite()) {
                terms.push(Term::Add(&l.data, g));
            }
        }
    }
    let dust = find("dust");
    if let Some(l) = dust {
        terms.push(Term::Mask(&l.data, gain("dust")));
    }
    for name in DIFFERENCE_LAYERS {
        if let Some(l) = find(name) {
            let g = gain(name);
            if g != 0.0 && !(l.empty && g.is_finite() && dust.is_none()) {
                terms.push(Term::Add(&l.data, g));
            }
        }
    }
    let mut out = vec![0f32; len];
    if terms.is_empty() {
        return out;
    }
    for_rows(&mut out, row_len, |y, row| {
        let (start, end) = (y * row_len, y * row_len + row.len());
        // The layer values under this row; a layer shorter than the composite stops where it ends.
        fn span_of(d: &[f32], start: usize, end: usize) -> &[f32] {
            &d[start.min(d.len())..end.min(d.len())]
        }
        let under = |d| span_of(d, start, end);
        for term in &terms {
            match *term {
                Term::Sum(d, g, t) => row.as_chunks_mut::<3>().0.iter_mut().zip(under(d).as_chunks::<3>().0.iter()).for_each(|(o, v)| {
                    for c in 0..3 {
                        o[c] += g * (t[c * 3] * v[0] + t[c * 3 + 1] * v[1] + t[c * 3 + 2] * v[2]);
                    }
                }),
                Term::Add(d, g) => row.iter_mut().zip(under(d)).for_each(|(o, v)| *o += g * v),
                Term::Mask(d, g) => row.iter_mut().zip(under(d)).for_each(|(o, d)| *o *= 1.0 + g * (d - 1.0)),
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_rig_applies_overrides_then_the_patch_then_the_view_rows() {
        let rig = r#"{"render":{"ghosts":true,"exposure":0},"glare":{"enabled":true},"iris":{"fNumber":2}}"#;
        let merged = merged_rig(rig, r#"{"iris":{"fNumber":4},"render":{"exposure":1}}"#, r#"{"render":{"exposure":2}}"#, r#"{"glare":false}"#).unwrap();
        let v: serde_json::Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(v["iris"]["fNumber"], 4);
        assert_eq!(v["render"]["exposure"], 2);
        assert_eq!(v["glare"]["enabled"], false);
        assert_eq!(v["render"]["ghosts"], true);
        // Nulls leave the rig as it is, and text that is not an object or null is refused.
        let same: serde_json::Value = serde_json::from_str(&merged_rig(rig, "null", "null", "null").unwrap()).unwrap();
        assert_eq!(same, serde_json::from_str::<serde_json::Value>(rig).unwrap());
        assert!(merged_rig(rig, "3", "null", "null").is_err());
    }

    #[test]
    fn a_lens_without_zoom_ignores_a_zoom_position() {
        let zoomless = r#"{"lens":{"surfaces":[]},"iris":{"fNumber":2}}"#;
        let v: serde_json::Value = serde_json::from_str(&merged_rig(zoomless, r#"{"lens":{"zoom":{"position":0.5}}}"#, "null", "null").unwrap()).unwrap();
        assert!(v["lens"].get("zoom").is_none());
        assert!(v["lens"]["surfaces"].is_array());
        let zoom = r#"{"lens":{"surfaces":[],"zoom":{"position":0,"gaps":[]}}}"#;
        let v: serde_json::Value = serde_json::from_str(&merged_rig(zoom, r#"{"lens":{"zoom":{"position":0.5}}}"#, "null", "null").unwrap()).unwrap();
        assert_eq!(v["lens"]["zoom"]["position"], 0.5);
    }

    #[test]
    fn merge_patch_follows_rfc_7386() {
        let mut v = serde_json::json!({ "render": { "ghostScale": 0.25, "exposure": 0 }, "name": "a" });
        merge_patch(&mut v, &serde_json::json!({ "render": { "ghostScale": 0.5 }, "name": null }));
        assert_eq!(v, serde_json::json!({ "render": { "ghostScale": 0.5, "exposure": 0 } }));
    }

    #[test]
    fn view_rows_switch_sections_like_the_quick_panel() {
        let mut rig = serde_json::json!({
            "render": { "primary": true, "ghosts": true },
            "sensor": { "halation": { "enabled": false }, "noise": { "enabled": false }, "grain": { "enabled": true } },
            "contamination": { "front": { "dust": { "enabled": true }, "haze": { "enabled": false } } }
        });
        let rows = serde_json::json!({ "halation": true, "ghosts": false, "noise": true, "grain": false, "contamination": true, "plate": false });
        apply_view_rows(&mut rig, rows.as_object().unwrap());
        assert_eq!(rig["sensor"]["halation"]["enabled"], true, "a row that can switch on previews a section the rig has off");
        assert_eq!(rig["render"]["ghosts"], false);
        assert_eq!(rig["sensor"]["noise"]["enabled"], false, "noise cannot be switched on from its row");
        assert_eq!(rig["sensor"]["grain"]["enabled"], false);
        assert_eq!(rig["contamination"]["front"]["dust"]["enabled"], true, "contamination keeps what the rig has on");
        assert_eq!(rig["contamination"]["front"]["haze"]["enabled"], false);
        assert!(rig.get("lensBlur").is_none(), "a row not given leaves the rig alone");
        let mut bare = serde_json::json!({ "render": {} });
        let rows = serde_json::json!({ "halation": true, "noise": true });
        apply_view_rows(&mut bare, rows.as_object().unwrap());
        assert_eq!(bare["sensor"]["halation"]["enabled"], true, "a section the document leaves to the defaults is made");
        assert!(bare["sensor"].get("noise").is_none(), "a row that cannot switch on makes nothing");
    }

    // Values per row of the composite tests.
    const ROW: usize = 24;

    // The composite on one thread with every layer taken, term after term over the whole image.
    fn serial_composite(layers: &[LayerImage], view: &ViewSettings, exposure: f64, tint: [f32; 9], len: usize) -> Vec<f32> {
        let gain = |name: &str| view.gains.get(name).copied().unwrap_or(1.0);
        let find = |name: &str| layers.iter().find(|l| l.name == name);
        let e = 2f64.powf(exposure) as f32;
        let mut out = vec![0f32; len];
        for name in SUM_LAYERS {
            if let Some(l) = find(name) {
                let g = gain(name) * e;
                if g != 0.0 {
                    let t = if TINTED_LAYERS.contains(&name) { tint } else { [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] };
                    out.as_chunks_mut::<3>().0.iter_mut().zip(l.data.as_chunks::<3>().0.iter()).for_each(|(o, v)| {
                        for c in 0..3 {
                            o[c] += g * (t[c * 3] * v[0] + t[c * 3 + 1] * v[1] + t[c * 3 + 2] * v[2]);
                        }
                    });
                }
            }
        }
        if let Some(l) = find("plate") {
            let g = gain("plate");
            out.iter_mut().zip(&l.data).for_each(|(o, v)| *o += g * v);
        }
        if let Some(l) = find("dust") {
            let g = gain("dust");
            out.iter_mut().zip(&l.data).for_each(|(o, d)| *o *= 1.0 + g * (d - 1.0));
        }
        for name in DIFFERENCE_LAYERS {
            if let Some(l) = find(name) {
                let g = gain(name);
                out.iter_mut().zip(&l.data).for_each(|(o, v)| *o += g * v);
            }
        }
        out
    }

    #[test]
    fn composite_leaves_out_empty_layers_bit_for_bit() {
        let n = 400 * ROW;
        let wave = |k: f32| (0..n).map(|i| ((i as f32 * k).sin() * 3.0).max(0.0)).collect::<Vec<f32>>();
        let image = |name: &str, data: Vec<f32>| LayerImage { name: name.into(), data, empty: false };
        let tint = [1.1, -0.2, 0.0, 0.05, 0.9, -0.1, 0.0, -0.3, 1.2];
        let mut view = ViewSettings::default();
        view.gains.insert("dust".into(), 1.7);
        for with_dust in [false, true] {
            let mut layers = vec![
                image("primary", vec![0.0; n]),
                image("ghosts", wave(0.37)),
                image("starburst", vec![0.0; n]),
                image("plate", wave(0.11)),
                image("noise", vec![0.0; n]),
            ];
            if with_dust {
                layers.push(image("dust", vec![0.25; n]));
            }
            let full = composite(&layers, &view, 1.5, false, tint, n, ROW);
            let serial = serial_composite(&layers, &view, 1.5, tint, n);
            assert!(full.iter().zip(&serial).all(|(a, b)| a.to_bits() == b.to_bits()), "rows across cores, dust {with_dust}");
            for l in layers.iter_mut() {
                l.empty = l.data.iter().all(|v| v.to_bits() == 0);
            }
            let skipped = composite(&layers, &view, 1.5, false, tint, n, ROW);
            assert!(full.iter().zip(&skipped).all(|(a, b)| a.to_bits() == b.to_bits()), "dust {with_dust}");
            // With dust, leaving the empty noise layer out would keep a -0.0 that its +0.0 term turns into +0.0.
            let without_noise = composite(
                &layers.iter().filter(|l| l.name != "noise").map(|l| image(&l.name, l.data.clone())).collect::<Vec<_>>(),
                &view,
                1.5,
                false,
                tint,
                n,
                ROW,
            );
            let differs = without_noise.iter().zip(&full).any(|(a, b)| a.to_bits() != b.to_bits());
            assert_eq!(differs, with_dust, "dust {with_dust}");
        }
    }

    // The plate copy on one thread: the first n pixels, the finite check, then the conversion.
    fn serial_plate_rgb(data: &[f32], channels: usize, n: usize, m: Option<&[f32; 9]>) -> Option<Vec<f32>> {
        let mut rgb = Vec::with_capacity(n * 3);
        for px in data.chunks_exact(channels).take(n) {
            rgb.extend_from_slice(&px[..3]);
        }
        if rgb.iter().any(|v| !v.is_finite()) {
            return None;
        }
        color::apply(m, &mut rgb);
        Some(rgb)
    }

    #[test]
    fn plate_rgb_matches_the_serial_copy_bit_for_bit() {
        let (w, h) = (97, 61);
        let m = color::conversion(Space::Acescg, Space::Rec709);
        for channels in [3, 4] {
            let mut data: Vec<f32> = (0..w * h * channels).map(|i| (i as f32 * 0.173).sin() * 50.0).collect();
            data[5] = -0.0;
            for (len, conv) in [(data.len(), None), (data.len(), m.as_ref()), (data.len() - channels * 40 - 1, m.as_ref())] {
                let want = serial_plate_rgb(&data[..len], channels, w * h, conv).expect("finite");
                let (got, same) = plate_rgb(&data[..len], w, channels, w * h, conv, None).expect("finite");
                assert!(!same);
                assert!(got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| a.to_bits() == b.to_bits()), "{channels} channels, {len} values");
                // The comparison with the previous plate is bit for bit and covers the length.
                assert!(plate_rgb(&data[..len], w, channels, w * h, conv, Some(&want)).expect("finite").1);
                for i in [0, want.len() / 2, want.len() - 1] {
                    let mut other = want.clone();
                    other[i] = if other[i] == 0.0 { -other[i] } else { f32::from_bits(other[i].to_bits() ^ 1) };
                    assert!(!plate_rgb(&data[..len], w, channels, w * h, conv, Some(&other)).expect("finite").1, "value {i}");
                }
                assert!(!plate_rgb(&data[..len], w, channels, w * h, conv, Some(&want[..want.len() - 3])).expect("finite").1);
            }
            // Alpha is not checked; a color value that is not finite is.
            if channels == 4 {
                data[w * 4 * 30 + 3] = f32::NAN;
                assert!(plate_rgb(&data, w, channels, w * h, None, None).is_some());
            }
            data[w * channels * 50 + 1] = f32::INFINITY;
            assert!(plate_rgb(&data, w, channels, w * h, m.as_ref(), None).is_none());
        }
    }

    #[test]
    fn plate_key_follows_every_bit_and_the_size() {
        let data: Vec<f32> = (0..40 * 30 * 3).map(|i| (i as f32 * 0.311).cos() * 7.0).collect();
        let plate = PlateImage { width: 40, height: 30, data };
        let key = plate_key_of(&plate);
        assert_eq!(key, plate_key_of(&plate.clone()));
        for i in [0, 1799, 3599] {
            let mut p = plate.clone();
            p.data[i] = f32::from_bits(p.data[i].to_bits() ^ 1);
            assert_ne!(key, plate_key_of(&p), "value {i}");
        }
        assert_ne!(key, plate_key_of(&PlateImage { width: 30, height: 40, data: plate.data.clone() }));
    }

    #[test]
    fn a_depth_plate_set_again_with_its_values_keeps_the_one_held() {
        let (w, h) = (40u32, 30u32);
        let n = (w * h) as usize;
        let rgba: Vec<f32> = (0..4 * n).map(|i| (i as f32 * 0.173).sin().abs() * 3.0).collect();
        // Depth in meters as a host holds it, given to the session in mm at a unit, or as an inverse depth.
        let meters: Vec<f32> = (0..n).map(|i| 1.5 + (i % 97) as f32 * 0.05).collect();
        let to_mm = |unit: f64, inverse: bool| -> Vec<f32> { meters.iter().map(|z| if inverse { (unit / *z as f64) as f32 } else { (*z as f64 * unit) as f32 }).collect() };
        let mut s = Session::deferred(None, false);
        let held = |s: &Session| s.depth_plate().map(|p| p as *const lensed_pack::DepthPlateImage);
        let mm = to_mm(1000.0, false);
        s.set_depth_plate_from(w, h, 1, Some((&rgba, &mm)), Space::Rec709).unwrap();
        let first = held(&s);
        // The same values from new buffers keep the plate the scene was packed from.
        s.set_depth_plate_from(w, h, 1, Some((&rgba.clone(), &mm.clone())), Space::Rec709).unwrap();
        assert_eq!(held(&s), first, "the same values");
        // A change to the depth plate: its name and the call that sets the changed plate.
        type Change = (&'static str, Box<dyn Fn(&mut Session)>);
        let mut changed: Vec<Change> = Vec::new();
        for i in [0, n / 2, n - 1] {
            let (rgba, mut mm) = (rgba.clone(), mm.clone());
            mm[i] = f32::from_bits(mm[i].to_bits() + 1);
            changed.push(("one depth sample", Box::new(move |s| s.set_depth_plate_from(w, h, 1, Some((&rgba, &mm)), Space::Rec709).unwrap())));
        }
        for i in [3, 2 * n + 1, 4 * n - 2] {
            let (mut rgba, mm) = (rgba.clone(), mm.clone());
            rgba[i] = f32::from_bits(rgba[i].to_bits() ^ 1);
            changed.push(("one color sample", Box::new(move |s| s.set_depth_plate_from(w, h, 1, Some((&rgba, &mm)), Space::Rec709).unwrap())));
        }
        let (r, m) = (rgba.clone(), to_mm(10.0, false));
        changed.push(("the unit", Box::new(move |s| s.set_depth_plate_from(w, h, 1, Some((&r, &m)), Space::Rec709).unwrap())));
        let (r, m) = (rgba.clone(), to_mm(1000.0, true));
        changed.push(("the inverse flag", Box::new(move |s| s.set_depth_plate_from(w, h, 1, Some((&r, &m)), Space::Rec709).unwrap())));
        let (r, m) = (rgba.clone(), mm.clone());
        changed.push(("the color space", Box::new(move |s| s.set_depth_plate_from(w, h, 1, Some((&r, &m)), Space::Acescg).unwrap())));
        let (r, m) = (rgba.clone(), mm.clone());
        changed.push(("the size", Box::new(move |s| s.set_depth_plate_from(h, w, 1, Some((&r, &m)), Space::Rec709).unwrap())));
        let (r, m) = (rgba.clone(), mm.clone());
        changed.push(("the layer count", Box::new(move |s| s.set_depth_plate_from(w, h / 2, 2, Some((&r, &m)), Space::Rec709).unwrap())));
        for (what, set) in &changed {
            s.set_depth_plate_from(w, h, 1, Some((&rgba, &mm)), Space::Rec709).unwrap();
            let before = held(&s);
            set(&mut s);
            assert_ne!(held(&s), before, "{what}");
            let after = held(&s);
            set(&mut s);
            assert_eq!(held(&s), after, "{what} set again");
        }
        s.set_depth_plate_from(w, h, 1, None, Space::Rec709).unwrap();
        assert_eq!(held(&s), None);
        s.set_depth_plate_from(w, h, 1, Some((&rgba, &mm)), Space::Rec709).unwrap();
        assert!(held(&s).is_some());
        // A plate read from files goes through the same comparison.
        let plate = s.depth_plate().cloned().unwrap();
        let before = held(&s);
        s.set_depth_plate(Some(plate));
        assert_eq!(held(&s), before, "a plate image with the values held");
    }

    #[test]
    fn registry_lists_every_layer_but_the_ghosts() {
        let names = registry_layers();
        assert!(names.contains(&"primary") && names.contains(&"dust") && names.contains(&"grain"));
        assert!(!names.contains(&"ghost"));
    }

    #[test]
    fn the_request_carries_the_response_gains_of_the_exposure() {
        let mut view = ViewSettings::default();
        for exposure in [-4.0, -1.5, 0.0, 2.0, 4.0] {
            let g = view.request(exposure).response_gains.expect("response gains");
            let e = 2f64.powf(exposure) as f32;
            assert_eq!((g.plate, g.primary, g.ghost), (1.0, e, e), "exposure {exposure}");
        }
        view.gains.insert("plate".into(), 0.0);
        view.layers = Some(vec![COMPOSITE.into()]);
        let g = view.request(-2.0).response_gains.expect("response gains");
        assert_eq!((g.plate, g.primary, g.ghost), (0.0, 0.25, 0.25));
    }

    // A sensor response that clips at a full well of `well`, applied to the sum of the plate, primary, and ghost layers at `g` as kernels/response.wgsl sums them, returned as its difference layer.
    fn clipped_response(plate: &[f32], primary: &[f32], ghosts: &[f32], g: Gains, well: f32) -> Vec<f32> {
        (0..plate.len())
            .map(|i| {
                let sum = g.plate * plate[i] + g.primary * primary[i] + g.ghost * ghosts[i];
                sum.min(well) - sum
            })
            .collect()
    }

    #[test]
    fn the_composite_is_the_response_of_its_own_sum_at_every_exposure() {
        let n = 30 * ROW;
        let ramp = |k: f32| (0..n).map(|i| (i as f32 * k).fract() * 40.0).collect::<Vec<f32>>();
        let (plate, primary, ghosts) = (ramp(0.013), ramp(0.031), ramp(0.007));
        let image = |name: &str, data: &[f32]| LayerImage { name: name.into(), data: data.to_vec(), empty: false };
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let well = 30.0;
        let view = ViewSettings::default();
        for exposure in [-4.0, -2.0, 0.0, 2.0, 4.0] {
            let g = view.request(exposure).response_gains.expect("response gains");
            let layers = [
                image("primary", &primary),
                image("ghosts", &ghosts),
                image("plate", &plate),
                image("response", &clipped_response(&plate, &primary, &ghosts, g, well)),
            ];
            let out = composite(&layers, &view, exposure, false, identity, n, ROW);
            let e = 2f64.powf(exposure) as f32;
            for (i, v) in out.iter().enumerate() {
                let recorded = (plate[i] + e * (primary[i] + ghosts[i])).min(well);
                assert!((v - recorded).abs() <= 1e-5 * well.max(recorded), "exposure {exposure}, value {i}: {v} against {recorded}");
                assert!(*v >= 0.0, "exposure {exposure}, value {i}: {v}");
            }
        }
        // The response of the unit sum added to a composite at -4 stops takes away more light than the composite holds.
        let unit = clipped_response(&plate, &primary, &ghosts, Gains::UNIT, well);
        let layers = [image("primary", &primary), image("ghosts", &ghosts), image("plate", &plate), image("response", &unit)];
        assert!(composite(&layers, &view, -4.0, false, identity, n, ROW).iter().any(|v| *v < 0.0));
    }
}
