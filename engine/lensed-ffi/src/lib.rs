//! C ABI of the Lensed engine for compositor plugins (docs/PLUGINS.md).
//! A host creates an engine, sets a rig document, a plate, and emitters (or extracts them from the plate), renders, and reads named float layers back.
//! The declarations are in include/lensed.h, written by hand; tests/header.rs checks that it matches this file.
//!
//! Every entry point catches panics, so none crosses the boundary; after a panic the engine refuses further calls and must be destroyed.
//! One engine is safe to use from one thread at a time, and separate engines are independent, so a host may run one engine per thread.

// The safety contract of every entry point (valid handles, buffer sizes, NUL terminated strings) is documented once in include/lensed.h.
#![allow(clippy::missing_safety_doc)]

pub mod rigfields;

// The session module under the name hosts written in Rust import it by (plugins/ae).
pub use lensed_session::session as state;

use lensed_core::scene_lights::SceneLights;
use lensed_core::Emitter;
use lensed_session::{layer_mix, registry_layers, LightsError, Session, Space, ViewSettings, BEAUTY, COMPOSITE, VIEW_ROWS};
use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Mutex;

/// Version of the ABI in include/lensed.h; it changes when a declaration changes.
pub const LENSED_ABI_VERSION: u32 = 13;

pub type LensedStatus = i32;
pub const LENSED_OK: LensedStatus = 0;
pub const LENSED_ERROR: LensedStatus = 1;
pub const LENSED_INVALID_ARGUMENT: LensedStatus = 2;
pub const LENSED_NO_SCENE: LensedStatus = 3;
pub const LENSED_NOT_FOUND: LensedStatus = 4;
pub const LENSED_BUFFER_TOO_SMALL: LensedStatus = 5;
pub const LENSED_PANIC: LensedStatus = 6;
pub const LENSED_CANCELLED: LensedStatus = 7;

pub type LensedColorspace = i32;
pub const LENSED_COLORSPACE_LINEAR_REC709: LensedColorspace = 0;
pub const LENSED_COLORSPACE_ACESCG: LensedColorspace = 1;
pub const LENSED_COLORSPACE_ACES2065_1: LensedColorspace = 2;

/// Options of lensed_engine_create; a null pointer takes the defaults.
#[repr(C)]
pub struct LensedEngineOptions {
    /// The kernels/ folder, UTF-8, or null for the default search (engine/lensed-gpu/README.md).
    pub kernels_dir: *const c_char,
    /// Nonzero accumulates in rgba16float even when the adapter has float32-blendable.
    pub force_f16: i32,
}

/// An emitter (docs/ENGINE.md, Scene).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LensedEmitter {
    /// Unit direction toward the source in the camera frame; scene points have negative z.
    pub dir: [f64; 3],
    /// Distance in millimeters; zero, negative, or infinite is a parallel bundle.
    pub distance_mm: f64,
    /// Linear radiance in the rig's working space, in pixel value units.
    pub radiance: [f64; 3],
    /// Angular radius in radians; zero takes the solid angle of one sensor pixel.
    pub angular_radius: f64,
}

/// A tracked source as a host displays it (lensed_scene_tracked_sources).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LensedTrackedSource {
    /// The track's id, the same from frame to frame.
    pub track_id: u64,
    /// 1 when the source is carried (not seen on the plate this frame), else 0.
    pub carried: i32,
    /// 1 when it is carried backward, to a frame before its source was first seen (sources.track.backward), else 0.
    pub backward: i32,
    /// Frames since the source was last seen; 0 when it is seen.
    pub carried_frames: f64,
    /// Gain of the fade on its radiance (sources.track.fadeStartFrames); 1 when it is seen.
    pub fade: f64,
    /// Plate pixel position, x right and y down from the top left corner, outside the plate for a source off it; NaN when the direction is at or behind the lens plane.
    pub x: f64,
    pub y: f64,
    /// Radius of its pinhole image in pixels.
    pub radius: f64,
    /// Motion of its image in pixels per frame; 0 for a track seen once.
    pub vx: f64,
    pub vy: f64,
}

/// The gain of one named layer in the composite.
#[repr(C)]
pub struct LensedLayerGain {
    pub name: *const c_char,
    pub gain: f32,
}

/// The settings of one render that change the composite but not the scene.
#[repr(C)]
pub struct LensedView {
    /// Stops on the light layers of the composite.
    pub exposure: f64,
    /// Nonzero takes render.exposure of the rig instead of `exposure`.
    pub use_rig_exposure: i32,
    /// Nonzero also reads back one ghost_<id> layer per enabled ghost.
    pub per_ghost: i32,
    /// Gains of named layers in the composite; a layer not listed has gain 1, and gain 0 leaves it out.
    pub gains: *const LensedLayerGain,
    pub gain_count: usize,
    /// Called between the steps of a render and between the depth of field stage's units of GPU work; returning nonzero cancels it with LENSED_CANCELLED. May be null.
    pub cancel: Option<extern "C" fn(user: *mut std::ffi::c_void) -> i32>,
    pub cancel_user: *mut std::ffi::c_void,
    /// Names of the layers to read back: "beauty", "composite", or registry layers; null with layer_count 0 reads every layer.
    pub layers: *const *const c_char,
    pub layer_count: usize,
}

/// An engine handle.
pub struct LensedEngine {
    state: Mutex<Session>,
    poisoned: std::sync::atomic::AtomicBool,
    // The engine pool a pooled engine renders on (lensed_engine_create_pooled), None for an engine that owns its GPU engine.
    pool: Option<std::sync::Arc<lensed_session::pool::Pool>>,
    // The id the pool knows this engine's session by, unique in the process.
    id: u64,
}

// A new engine id.
fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

// The kernels folder and float16 choice of engine options; null options take the defaults.
unsafe fn options_of(options: *const LensedEngineOptions) -> Result<(Option<PathBuf>, bool), Fail> {
    if options.is_null() {
        return Ok((None, false));
    }
    // SAFETY: options points to a LensedEngineOptions when not null.
    let o = unsafe { &*options };
    let k = if o.kernels_dir.is_null() { None } else { Some(PathBuf::from(utf8(o.kernels_dir, "kernels_dir")?)) };
    Ok((k, o.force_f16 != 0))
}

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

fn set_error(message: &str) {
    let text = CString::new(message.replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|e| *e.borrow_mut() = text);
}

fn clear_error() {
    LAST_ERROR.with(|e| *e.borrow_mut() = CString::default());
}

// An error of an entry point: its status and message.
struct Fail(LensedStatus, String);

impl From<String> for Fail {
    fn from(m: String) -> Fail {
        Fail(LENSED_ERROR, m)
    }
}

fn invalid(m: impl Into<String>) -> Fail {
    Fail(LENSED_INVALID_ARGUMENT, m.into())
}

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".into()
    }
}

// Runs one entry point: catches a panic, records the error message, and returns the status.
fn guard(f: impl FnOnce() -> Result<(), Fail>) -> LensedStatus {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => {
            clear_error();
            LENSED_OK
        }
        Ok(Err(Fail(status, message))) => {
            set_error(&message);
            status
        }
        Err(p) => {
            set_error(&format!("panic in the engine: {}", panic_message(p.as_ref())));
            LENSED_PANIC
        }
    }
}

// Runs an entry point on an engine's session; a panic marks the engine unusable.
fn with_state(engine: *mut LensedEngine, f: impl FnOnce(&mut Session) -> Result<(), Fail>) -> LensedStatus {
    if engine.is_null() {
        set_error("engine is null");
        return LENSED_INVALID_ARGUMENT;
    }
    // SAFETY: the host passes a handle returned by lensed_engine_create and not yet destroyed.
    let e = unsafe { &*engine };
    if e.poisoned.load(std::sync::atomic::Ordering::Acquire) {
        set_error("the engine stopped after an earlier panic: destroy it and create a new one");
        return LENSED_PANIC;
    }
    let status = guard(|| {
        let mut s = e.state.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut s)
    });
    if status == LENSED_PANIC {
        e.poisoned.store(true, std::sync::atomic::Ordering::Release);
    }
    status
}

// A UTF-8 string from a C string, or an error naming the argument.
fn utf8<'a>(p: *const c_char, what: &str) -> Result<&'a str, Fail> {
    if p.is_null() {
        return Err(invalid(format!("{what} is null")));
    }
    // SAFETY: the host passes a NUL terminated string that outlives the call.
    unsafe { CStr::from_ptr(p) }.to_str().map_err(|_| invalid(format!("{what} is not UTF-8")))
}

fn space_of(cs: LensedColorspace) -> Result<Space, Fail> {
    match cs {
        LENSED_COLORSPACE_LINEAR_REC709 => Ok(Space::Rec709),
        LENSED_COLORSPACE_ACESCG => Ok(Space::Acescg),
        LENSED_COLORSPACE_ACES2065_1 => Ok(Space::Aces2065),
        _ => Err(invalid(format!("unknown colorspace {cs}"))),
    }
}

// The status of a scene lights error: a session without a rig is LENSED_ERROR, a document that does not map is LENSED_INVALID_ARGUMENT.
fn lights_fail(e: LightsError) -> Fail {
    match e {
        LightsError::Rig(m) => Fail(LENSED_ERROR, m),
        LightsError::Lights(m) => invalid(m),
    }
}

fn emitter_from(v: &LensedEmitter) -> Result<Emitter, Fail> {
    let finite = v.dir.iter().chain(v.radiance.iter()).all(|x| x.is_finite()) && v.angular_radius.is_finite();
    let len = (v.dir[0] * v.dir[0] + v.dir[1] * v.dir[1] + v.dir[2] * v.dir[2]).sqrt();
    if !finite || len <= 0.0 || v.angular_radius < 0.0 {
        return Err(invalid("emitter: dir, radiance, and angularRadius must be finite, dir nonzero, angularRadius >= 0"));
    }
    Ok(Emitter {
        dir: [v.dir[0] / len, v.dir[1] / len, v.dir[2] / len],
        distance_mm: (v.distance_mm.is_finite() && v.distance_mm > 0.0).then_some(v.distance_mm),
        radiance: v.radiance,
        angular_radius: v.angular_radius,
        pixel: None,
        pixel_count: None,
        bbox: None,
        in_frame: None,
        edge: None,
        hidden_fraction: None,
        ..Default::default()
    })
}

fn emitter_to(e: &Emitter) -> LensedEmitter {
    LensedEmitter { dir: e.dir, distance_mm: e.distance_mm.unwrap_or(f64::INFINITY), radiance: e.radiance, angular_radius: e.angular_radius }
}

// Writes `text` with a terminating NUL into dst when it fits, and its length without the NUL to out_len.
fn write_text(text: &str, dst: *mut c_char, capacity: usize, out_len: *mut usize) -> Result<(), Fail> {
    if !out_len.is_null() {
        // SAFETY: out_len points to writable memory when not null.
        unsafe { *out_len = text.len() };
    }
    if dst.is_null() {
        return Ok(());
    }
    if capacity < text.len() + 1 {
        return Err(Fail(LENSED_BUFFER_TOO_SMALL, format!("buffer of {capacity} bytes is smaller than the {} bytes needed", text.len() + 1)));
    }
    // SAFETY: dst holds at least capacity bytes, checked above to fit the text and its NUL.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), dst as *mut u8, text.len());
        *dst.add(text.len()) = 0;
    }
    Ok(())
}

/// The version string, static: the crate version and LENSED_ABI_VERSION.
#[no_mangle]
pub extern "C" fn lensed_version() -> *const c_char {
    static VERSION: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    VERSION.get_or_init(|| CString::new(format!("lensed {} (lensed-ffi ABI {LENSED_ABI_VERSION})", env!("CARGO_PKG_VERSION"))).unwrap()).as_ptr()
}

/// LENSED_ABI_VERSION of this build.
#[no_mangle]
pub extern "C" fn lensed_abi_version() -> u32 {
    LENSED_ABI_VERSION
}

/// Checks the struct sizes a host was compiled with against this build; LENSED_OK when they agree.
#[no_mangle]
pub extern "C" fn lensed_abi_check(options_size: usize, emitter_size: usize, layer_gain_size: usize, view_size: usize) -> LensedStatus {
    guard(|| {
        let want = [
            ("LensedEngineOptions", options_size, std::mem::size_of::<LensedEngineOptions>()),
            ("LensedEmitter", emitter_size, std::mem::size_of::<LensedEmitter>()),
            ("LensedLayerGain", layer_gain_size, std::mem::size_of::<LensedLayerGain>()),
            ("LensedView", view_size, std::mem::size_of::<LensedView>()),
        ];
        for (name, got, size) in want {
            if got != size {
                return Err(invalid(format!("{name} is {got} bytes in the host and {size} bytes in the engine: rebuild against this lensed.h")));
            }
        }
        Ok(())
    })
}

/// The last error message of an entry point called on this thread, or "" after a success; valid until the next call on this thread.
#[no_mangle]
pub extern "C" fn lensed_last_error() -> *const c_char {
    LAST_ERROR.with(|e| e.borrow().as_ptr())
}

/// The number of registry layers lensed_registry_layer_name lists.
#[no_mangle]
pub extern "C" fn lensed_registry_layer_count() -> u32 {
    catch_unwind(|| registry_layers().len() as u32).unwrap_or(0)
}

/// The name of registry layer `index` in layered EXR order (the per ghost layers excepted), static; null past the end.
#[no_mangle]
pub extern "C" fn lensed_registry_layer_name(index: u32) -> *const c_char {
    static NAMES: std::sync::OnceLock<Vec<CString>> = std::sync::OnceLock::new();
    catch_unwind(|| {
        let names = NAMES.get_or_init(|| registry_layers().into_iter().map(|n| CString::new(n).unwrap()).collect());
        names.get(index as usize).map_or(std::ptr::null(), |n| n.as_ptr())
    })
    .unwrap_or(std::ptr::null())
}

/// How the composite takes registry layer `index`: "light", "difference", "plate", "mask", or "none" (lensed_session::layer_mix), static; null past the end.
#[no_mangle]
pub extern "C" fn lensed_registry_layer_mix(index: u32) -> *const c_char {
    catch_unwind(|| {
        let layers = registry_layers();
        match layers.get(index as usize).map(|n| layer_mix(n)) {
            Some("light") => c"light".as_ptr(),
            Some("difference") => c"difference".as_ptr(),
            Some("plate") => c"plate".as_ptr(),
            Some("mask") => c"mask".as_ptr(),
            Some(_) => c"none".as_ptr(),
            None => std::ptr::null(),
        }
    })
    .unwrap_or(std::ptr::null())
}

/// The number of view rows lensed_view_row_name lists: the layer switches of the app's quick panel (lensed_session::VIEW_ROWS).
#[no_mangle]
pub extern "C" fn lensed_view_row_count() -> u32 {
    VIEW_ROWS.len() as u32
}

/// The key of view row `index`, static; null past the end.
/// Most keys are registry layer names; lensBlur and contamination are not.
#[no_mangle]
pub extern "C" fn lensed_view_row_name(index: u32) -> *const c_char {
    static NAMES: std::sync::OnceLock<Vec<CString>> = std::sync::OnceLock::new();
    catch_unwind(|| {
        let names = NAMES.get_or_init(|| VIEW_ROWS.iter().map(|(k, _, _)| CString::new(*k).unwrap()).collect());
        names.get(index as usize).map_or(std::ptr::null(), |n| n.as_ptr())
    })
    .unwrap_or(std::ptr::null())
}

/// Creates an engine: the GPU device and every kernel; null on failure, with lensed_last_error set.
#[no_mangle]
pub unsafe extern "C" fn lensed_engine_create(options: *const LensedEngineOptions) -> *mut LensedEngine {
    let mut out: *mut LensedEngine = std::ptr::null_mut();
    guard(|| {
        // SAFETY: the host passes null or a valid LensedEngineOptions.
        let (kernels, f16) = unsafe { options_of(options) }?;
        let mut state = Session::new(kernels, f16)?;
        // The hosts of the C ABI are compositors, which own most of the device.
        state.set_budget(lensed_session::BudgetSetting { host: lensed_session::HostKind::Plugin, ..Default::default() });
        out = Box::into_raw(Box::new(LensedEngine { state: Mutex::new(state), poisoned: Default::default(), pool: None, id: next_id() }));
        Ok(())
    });
    out
}

/// Creates an engine that renders on the process's engine pool for these options instead of a GPU engine of its own; null on failure.
/// The pool holds LENSED_ENGINES GPU engines (2 when unset); a render takes one, uploads this engine's scene when it holds another, and gives it back.
/// No GPU device is made here; the first render makes it.
#[no_mangle]
pub unsafe extern "C" fn lensed_engine_create_pooled(options: *const LensedEngineOptions) -> *mut LensedEngine {
    let mut out: *mut LensedEngine = std::ptr::null_mut();
    guard(|| {
        // SAFETY: the host passes null or a valid LensedEngineOptions.
        let (kernels, f16) = unsafe { options_of(options) }?;
        let pool = lensed_session::pool::Pool::shared(kernels.clone(), f16);
        let state = Session::deferred(kernels, f16);
        out = Box::into_raw(Box::new(LensedEngine { state: Mutex::new(state), poisoned: Default::default(), pool: Some(pool), id: next_id() }));
        Ok(())
    });
    out
}

/// Destroys an engine; null is ignored.
#[no_mangle]
pub unsafe extern "C" fn lensed_engine_destroy(engine: *mut LensedEngine) {
    if engine.is_null() {
        return;
    }
    guard(|| {
        // SAFETY: the handle came from lensed_engine_create and is destroyed once.
        drop(unsafe { Box::from_raw(engine) });
        Ok(())
    });
}

/// The adapter, backend, and layer format of an engine, valid until it is destroyed; "" for a null engine.
#[no_mangle]
pub unsafe extern "C" fn lensed_engine_info(engine: *const LensedEngine) -> *const c_char {
    if engine.is_null() {
        return c"".as_ptr();
    }
    // SAFETY: the handle came from lensed_engine_create and is alive.
    let e = unsafe { &*engine };
    let s = e.state.lock().unwrap_or_else(|p| p.into_inner());
    s.info().as_ptr()
}

/// Sets the rig document (docs/ARCHITECTURE.md, Rig schema) as JSON text; it is migrated and normalized.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_rig_json(engine: *mut LensedEngine, json: *const c_char) -> LensedStatus {
    with_state(engine, |s| {
        let text = utf8(json, "json")?;
        s.set_rig_json(text).map_err(invalid)
    })
}

/// Sets a JSON merge patch (RFC 7386) applied on top of the rig document, such as {"render": {"ghostScale": 0.5}}; "null" removes it.
/// The patch is kept when the rig is set again.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_patch_rig(engine: *mut LensedEngine, patch_json: *const c_char) -> LensedStatus {
    with_state(engine, |s| {
        let text = utf8(patch_json, "patch_json")?;
        s.patch_rig(text).map_err(invalid)
    })
}

/// Sets the view rows, a JSON object {key: shown} over the keys lensed_view_row_name lists, folded into the rig after the patch the way the app's quick panel switches sections; "null" clears them.
/// A row that can switch sections on sets them to whether it is shown; contamination, noise, and grain only switch off what the rig has on.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_view_rows(engine: *mut LensedEngine, rows_json: *const c_char) -> LensedStatus {
    with_state(engine, |s| {
        let text = utf8(rows_json, "rows_json")?;
        s.set_view_rows(text).map_err(invalid)
    })
}

/// Overrides sensor.cols and sensor.rows of the rig, the resolution of every layer; 0 and 0 go back to the rig's.
/// sensor.height follows them (lensed_core::sensor::frame_sensor_height): sensor.width times rows over cols, times the lens's nominal squeeze for a desqueezed plate.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_sensor_size(engine: *mut LensedEngine, cols: u32, rows: u32) -> LensedStatus {
    with_state(engine, |s| {
        s.set_sensor_size(cols, rows);
        Ok(())
    })
}

/// Sets the plate: width times height pixels of `channels` floats (3 or 4, alpha ignored), rows top first, linear in `colorspace`; null data clears it.
/// Layers come back in the plate's colorspace.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_plate(
    engine: *mut LensedEngine,
    width: u32,
    height: u32,
    channels: u32,
    data: *const f32,
    colorspace: LensedColorspace,
) -> LensedStatus {
    with_state(engine, |s| {
        let space = space_of(colorspace)?;
        if data.is_null() {
            return s.set_plate(0, 0, 0, None, space).map_err(invalid);
        }
        let n = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(channels as usize)).ok_or_else(|| invalid("plate size overflows"))?;
        // SAFETY: data holds width * height * channels floats, as the header documents.
        let slice = unsafe { std::slice::from_raw_parts(data, n) };
        s.set_plate(width, height, channels, Some(slice), space).map_err(invalid)
    })
}

/// Sets the layered plate of the depth of field stage (docs/schema/depthoffield.md): `layers` layers (1 to 3) nearest first, each width times height pixels of premultiplied RGBA floats linear in `colorspace` and of depth floats along the optical axis in mm, rows top first, the layers one after another in each buffer.
/// A depth that is not finite or not positive is infinity; null rgba clears the depth plate.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_depth_plate(
    engine: *mut LensedEngine,
    width: u32,
    height: u32,
    layers: u32,
    rgba: *const f32,
    depth_mm: *const f32,
    colorspace: LensedColorspace,
) -> LensedStatus {
    with_state(engine, |s| {
        let space = space_of(colorspace)?;
        if rgba.is_null() {
            return s.set_depth_plate_from(0, 0, 0, None, space).map_err(invalid);
        }
        if depth_mm.is_null() {
            return Err(invalid("lensed_scene_set_depth_plate: depth_mm is null"));
        }
        let n = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(layers as usize)).ok_or_else(|| invalid("depth plate size overflows"))?;
        let four = n.checked_mul(4).ok_or_else(|| invalid("depth plate size overflows"))?;
        // SAFETY: rgba holds width * height * layers * 4 floats and depth_mm width * height * layers floats, as the header documents.
        let (c, z) = unsafe { (std::slice::from_raw_parts(rgba, four), std::slice::from_raw_parts(depth_mm, n)) };
        s.set_depth_plate_from(width, height, layers, Some((c, z)), space).map_err(invalid)
    })
}

/// Appends a manual source to the scene's emitters, keeping those already set (the plate's tracked sources among them): a disk of `radius_px` pixels around continuous pixel (x, y) of the host's frame, x right and y down from its top left corner, of linear radiance (r, g, b) in the rig's working space; `index` names it for its flicker (manual:<index>).
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_add_manual_source(
    engine: *mut LensedEngine,
    x: f64,
    y: f64,
    radius_px: f64,
    r: f64,
    g: f64,
    b: f64,
    index: u32,
) -> LensedStatus {
    with_state(engine, |s| {
        if ![x, y, radius_px, r, g, b].iter().all(|v| v.is_finite()) || radius_px <= 0.0 {
            return Err(invalid("the position, a radius > 0, and the radiance must be finite"));
        }
        s.add_manual_source(x, y, radius_px, [r, g, b], index as usize).map_err(Fail::from)
    })
}

/// Sets the rig overrides: a JSON merge patch (RFC 7386) of rig fields a host's user set, applied on top of the rig document and under the patch of lensed_scene_patch_rig; "null" or "{}" removes them.
/// Overrides the rig cannot read (a field of the wrong type) are LENSED_ERROR, and the overrides before the call stay; ranges are not checked, as for a rig document.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_rig_overrides(engine: *mut LensedEngine, json: *const c_char) -> LensedStatus {
    with_state(engine, |s| {
        let text = utf8(json, "json")?;
        s.set_rig_overrides(text).map_err(Fail::from)
    })
}

/// Sets the emitters, copied.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_emitters(engine: *mut LensedEngine, emitters: *const LensedEmitter, count: usize) -> LensedStatus {
    with_state(engine, |s| {
        let list = if count == 0 {
            Vec::new()
        } else {
            if emitters.is_null() {
                return Err(invalid("emitters is null"));
            }
            // SAFETY: emitters holds count entries.
            let src = unsafe { std::slice::from_raw_parts(emitters, count) };
            src.iter().map(emitter_from).collect::<Result<Vec<_>, _>>()?
        };
        s.set_emitters(list);
        Ok(())
    })
}

/// Extracts emitters from the plate with the engine's source extraction (core/sources.js emittersFromLuminance) and makes them the scene's emitters.
/// `threshold` replaces sources.threshold when it is >= 0; nonzero `track` matches them to the tracked sources of the frame before (lensed_scene_set_frame) and carries lost ones (docs/PLUGINS.md, Tracking).
/// Up to `capacity` emitters are copied to `out` when it is not null; `out_count` receives the number found.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_extract_emitters(
    engine: *mut LensedEngine,
    threshold: f64,
    track: i32,
    out: *mut LensedEmitter,
    capacity: usize,
    out_count: *mut usize,
) -> LensedStatus {
    with_state(engine, |s| {
        if !threshold.is_finite() {
            return Err(invalid("threshold must be finite"));
        }
        s.extract_emitters(threshold, track != 0).map_err(Fail::from)?;
        let list = s.emitters();
        if !out_count.is_null() {
            // SAFETY: out_count points to writable memory when not null.
            unsafe { *out_count = list.len() };
        }
        if !out.is_null() {
            for (k, e) in list.iter().take(capacity).enumerate() {
                // SAFETY: out holds capacity entries.
                unsafe { *out.add(k) = emitter_to(e) };
            }
        }
        Ok(())
    })
}

/// Writes to `out_frame` the latest frame before `frame` the tracker holds a state for, or -1, for extraction at `threshold` (as lensed_scene_extract_emitters takes it).
/// A host tracks each frame from that one up to `frame` before extracting `frame` itself, so a frame gives the same sources whatever order it is rendered in (docs/PLUGINS.md, Tracking).
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_track_latest_before(engine: *mut LensedEngine, threshold: f64, frame: u32, out_frame: *mut i64) -> LensedStatus {
    with_state(engine, |s| {
        if out_frame.is_null() {
            return Err(invalid("out_frame is null"));
        }
        let latest = s.track_latest_before(threshold, frame).map_err(Fail::from)?;
        // SAFETY: out_frame is not null and points to writable memory.
        unsafe { *out_frame = latest.map_or(-1, i64::from) };
        Ok(())
    })
}

/// Writes to `out_frame` the earliest frame after `frame` the backward pass from `last_frame` holds a state for, or -1, for extraction at `threshold`.
/// A host steps the backward pass (lensed_scene_track_backward) on each frame from the one before it, or from `last_frame`, down to `frame` before extracting `frame` (docs/PLUGINS.md, Tracking).
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_track_backward_earliest_after(
    engine: *mut LensedEngine,
    threshold: f64,
    frame: u32,
    last_frame: u32,
    out_frame: *mut i64,
) -> LensedStatus {
    with_state(engine, |s| {
        if out_frame.is_null() {
            return Err(invalid("out_frame is null"));
        }
        let earliest = s.track_backward_earliest_after(threshold, frame, last_frame).map_err(Fail::from)?;
        // SAFETY: out_frame is not null and points to writable memory.
        unsafe { *out_frame = earliest.map_or(-1, i64::from) };
        Ok(())
    })
}

/// Steps the backward pass of the tracker (sources.track.backward) from `last_frame` to the frame and plate set now, at `threshold`; a tracked extraction of the frame then adds the sources it carries back.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_track_backward(engine: *mut LensedEngine, threshold: f64, last_frame: u32) -> LensedStatus {
    with_state(engine, |s| s.track_backward(threshold, last_frame).map_err(Fail::from))
}

/// Forgets every tracked frame, so tracking starts again from the next frames extracted.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_track_clear(engine: *mut LensedEngine) -> LensedStatus {
    with_state(engine, |s| {
        s.track_clear();
        Ok(())
    })
}

/// Copies up to `capacity` tracked sources of the last tracked extraction to `out` (none after an untracked one); `out_count`, when not null, receives their number.
/// `struct_size` is sizeof(LensedTrackedSource) as the host compiled it.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_tracked_sources(
    engine: *mut LensedEngine,
    struct_size: usize,
    out: *mut LensedTrackedSource,
    capacity: usize,
    out_count: *mut usize,
) -> LensedStatus {
    with_state(engine, |s| {
        if struct_size != std::mem::size_of::<LensedTrackedSource>() {
            return Err(invalid("LensedTrackedSource size does not match this library"));
        }
        let list = s.tracked_sources().map_err(Fail::from)?;
        if !out_count.is_null() {
            // SAFETY: out_count points to writable memory when not null.
            unsafe { *out_count = list.len() };
        }
        if !out.is_null() {
            for (k, t) in list.iter().take(capacity).enumerate() {
                let v = LensedTrackedSource {
                    track_id: t.track_id,
                    carried: t.carried as i32,
                    backward: t.backward as i32,
                    carried_frames: t.carried_frames,
                    fade: t.fade,
                    x: t.x,
                    y: t.y,
                    radius: t.radius,
                    vx: t.vx,
                    vy: t.vy,
                };
                // SAFETY: out holds capacity entries.
                unsafe { *out.add(k) = v };
            }
        }
        Ok(())
    })
}

/// Maps a scene lights document (the dict of host/py/lensed_host/usd.py lights_and_camera, docs/INPUTS.md) to emitters with lensed_core::scene_lights against the engine's rig and makes them the scene's emitters, as lensed_scene_set_emitters does.
/// The rig's sources.usd.lights selects and scales the lights, sources.usd.includeDome includes dome lights, and the stage's metersPerUnit, when authored, replaces camera.sceneUnitToMm.
/// The camera's center is put at the lens's entrance pupil (lensed_core::sources::from_entrance_pupil).
/// `out_count`, when not null, receives the number of emitters.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_scene_lights(engine: *mut LensedEngine, scene_lights_json: *const c_char, out_count: *mut usize) -> LensedStatus {
    with_state(engine, |s| {
        let text = utf8(scene_lights_json, "scene_lights_json")?;
        let scene = SceneLights::from_json(text).map_err(|e| invalid(e.0))?;
        let count = s.set_scene_lights(&scene).map_err(lights_fail)?;
        if !out_count.is_null() {
            // SAFETY: out_count points to writable memory when not null.
            unsafe { *out_count = count };
        }
        Ok(())
    })
}

/// Maps a scene lights document to emitters as lensed_scene_set_scene_lights does and adds them to the scene's emitters, for a host's Plate + 3D choice.
/// The emitters already set (the plate's, tracked or not) that lie within the rig's sources.track.matchRadiusDeg beyond the disk of a scene light are dropped, so a light that is in the plate and the scene draws once, from the scene (lensed_core::sources::merge_scene_sources).
/// `out_count`, when not null, receives the number of emitters added from the scene.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_add_scene_lights(engine: *mut LensedEngine, scene_lights_json: *const c_char, out_count: *mut usize) -> LensedStatus {
    with_state(engine, |s| {
        let text = utf8(scene_lights_json, "scene_lights_json")?;
        let scene = SceneLights::from_json(text).map_err(|e| invalid(e.0))?;
        let count = s.add_scene_lights(&scene).map_err(lights_fail)?;
        if !out_count.is_null() {
            // SAFETY: out_count points to writable memory when not null.
            unsafe { *out_count = count };
        }
        Ok(())
    })
}

/// Writes the sensor width in mm that sees what a spherical camera of horizontal aperture aperture_mm and focal length focal_mm sees through the rig's lens: the aperture times the rig's across image scale over focal_mm, or over the lens's nominal anamorphic squeeze (nominal_squeeze) when focal_mm is 0 or the rig's camera.fit is "physical" (lensed_core::sensor::rig_camera_sensor_width).
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_camera_sensor_width(engine: *mut LensedEngine, aperture_mm: f64, focal_mm: f64, out_width_mm: *mut f64) -> LensedStatus {
    with_state(engine, |s| {
        if out_width_mm.is_null() {
            return Err(invalid("lensed_scene_camera_sensor_width: out_width_mm is null"));
        }
        // The negated comparison refuses NaN as well.
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(aperture_mm > 0.0) {
            return Err(invalid("lensed_scene_camera_sensor_width: aperture_mm must be > 0"));
        }
        let rig = s.scene_rig().map_err(Fail::from)?;
        // SAFETY: out_width_mm points to writable memory, checked not null above.
        unsafe { *out_width_mm = lensed_core::sensor::rig_camera_sensor_width(aperture_mm, focal_mm.max(0.0), &rig) };
        Ok(())
    })
}

/// Writes the horizontal aperture and focal length in mm of the camera of a scene lights document (the dict of lights_and_camera), so a host takes them from the scene it renders, frame by frame.
/// `out_focal_mm` receives 0 when the camera has no focal length; either output may be null.
/// A document without a camera, or whose camera has no horizontal aperture, is LENSED_NOT_FOUND.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_lights_camera(scene_lights_json: *const c_char, out_aperture_mm: *mut f64, out_focal_mm: *mut f64) -> LensedStatus {
    guard(|| {
        let text = utf8(scene_lights_json, "scene_lights_json")?;
        let scene = SceneLights::from_json(text).map_err(|e| invalid(e.0))?;
        let camera = scene.camera.as_ref().ok_or_else(|| Fail(LENSED_NOT_FOUND, "the scene lights have no camera".into()))?;
        let aperture =
            camera.horizontal_aperture_mm.filter(|a| *a > 0.0).ok_or_else(|| Fail(LENSED_NOT_FOUND, "the scene's camera has no horizontal aperture".into()))?;
        // SAFETY: each output points to writable memory when not null.
        unsafe {
            if !out_aperture_mm.is_null() {
                *out_aperture_mm = aperture;
            }
            if !out_focal_mm.is_null() {
                *out_focal_mm = camera.focal_length_mm.filter(|f| *f > 0.0).unwrap_or(0.0);
            }
        }
        Ok(())
    })
}

/// Writes the focus distance in mm (sensor.focusDistanceMm, from the first surface vertex) that focuses a rig on a depth of the depth of field plate (from the plate camera center, docs/schema/depthoffield.md), so a host can set the focus from a depth it reads off its depth input.
/// rig_json is the rig document before normalization, a sensor.z of "auto" moving with the focus; a depth that is not finite or not positive gives 1e9.
#[no_mangle]
pub unsafe extern "C" fn lensed_focus_for_depth(rig_json: *const c_char, depth_mm: f64, out_focus_mm: *mut f64) -> LensedStatus {
    guard(|| {
        let doc: serde_json::Value = serde_json::from_str(utf8(rig_json, "rig_json")?).map_err(|e| invalid(format!("rig_json: invalid JSON: {e}")))?;
        let focus = lensed_pack::stages::depth_of_field::focus_for_depth(&doc, depth_mm).map_err(|e| invalid(e.to_string()))?;
        if out_focus_mm.is_null() {
            return Err(invalid("out_focus_mm is null".to_string()));
        }
        // SAFETY: out_focus_mm points to writable memory.
        unsafe {
            *out_focus_mm = focus;
        }
        Ok(())
    })
}

/// Writes the focal lengths in mm that relate a rig's frame to directions from the plate camera center (frame_focal, docs/schema/depthoffield.md): the lens's efl focused at infinity, the magnification at the focus distance times that distance, and the plate camera's.
/// rig_json is the rig document before normalization, a sensor.z of "auto" moving with the focus; any output may be null.
#[no_mangle]
pub unsafe extern "C" fn lensed_frame_focal(rig_json: *const c_char, out_efl_mm: *mut f64, out_focus_mm: *mut f64, out_plate_mm: *mut f64) -> LensedStatus {
    guard(|| {
        let doc: serde_json::Value = serde_json::from_str(utf8(rig_json, "rig_json")?).map_err(|e| invalid(format!("rig_json: invalid JSON: {e}")))?;
        let f = lensed_pack::stages::depth_of_field::frame_focal(&doc).map_err(|e| invalid(e.to_string()))?;
        // SAFETY: each output is null or points to writable memory.
        unsafe {
            if !out_efl_mm.is_null() {
                *out_efl_mm = f.efl_mm;
            }
            if !out_focus_mm.is_null() {
                *out_focus_mm = f.focus_mm;
            }
            if !out_plate_mm.is_null() {
                *out_plate_mm = f.plate_mm;
            }
        }
        Ok(())
    })
}

/// Writes the sensor height in mm a host's frame of cols by rows pixels sets on a rig, as lensed_scene_set_sensor_size does (lensed_core::sensor::frame_sensor_height).
/// rig_json is the rig document before normalization; its sources.plateSqueeze says whether the frame holds a desqueezed plate.
#[no_mangle]
pub unsafe extern "C" fn lensed_frame_sensor_height(rig_json: *const c_char, cols: u32, rows: u32, out_height_mm: *mut f64) -> LensedStatus {
    guard(|| {
        if out_height_mm.is_null() {
            return Err(invalid("lensed_frame_sensor_height: out_height_mm is null"));
        }
        if cols == 0 || rows == 0 {
            return Err(invalid("lensed_frame_sensor_height: cols and rows must be above 0"));
        }
        let doc: serde_json::Value = serde_json::from_str(utf8(rig_json, "rig_json")?).map_err(|e| invalid(format!("rig_json: invalid JSON: {e}")))?;
        let rig = lensed_core::Rig::from_value(&doc).map_err(|e| invalid(e.to_string()))?;
        // SAFETY: out_height_mm points to writable memory, checked not null above.
        unsafe { *out_height_mm = lensed_core::sensor::frame_sensor_height(&rig, cols as f64, rows as f64, true) };
        Ok(())
    })
}

/// Writes the nominal anamorphic squeeze of a rig's lens (lensed_core::sensor::nominal_squeeze): lens.squeeze when the rig states it, else the squeeze of its prescription without focus travel, 1 for a spherical lens.
/// rig_json is the rig document before normalization.
#[no_mangle]
pub unsafe extern "C" fn lensed_lens_squeeze(rig_json: *const c_char, out_squeeze: *mut f64) -> LensedStatus {
    guard(|| {
        if out_squeeze.is_null() {
            return Err(invalid("lensed_lens_squeeze: out_squeeze is null"));
        }
        let doc: serde_json::Value = serde_json::from_str(utf8(rig_json, "rig_json")?).map_err(|e| invalid(format!("rig_json: invalid JSON: {e}")))?;
        let rig = lensed_core::Rig::from_value(&doc).map_err(|e| invalid(e.to_string()))?;
        // SAFETY: out_squeeze points to writable memory, checked not null above.
        unsafe { *out_squeeze = lensed_core::sensor::nominal_squeeze(&rig.lens) };
        Ok(())
    })
}

/// Writes the value each rig field renders with, one line per path of `paths` (newline separated): the override, else the rig file's value, else the section default (plugins/nuke/lensed_rig.py value), as JSON, `null` when there is none.
/// depthOfField.quality and the fields its rungs set take the values normalization gives them: a quality that names a rung shows the rung's values.
/// rig_json is the raw rig file and overrides_json the rig overrides; null or empty text is an empty document.
/// dst may be null to ask for the length.
#[no_mangle]
pub unsafe extern "C" fn lensed_rig_field_values(
    rig_json: *const c_char,
    overrides_json: *const c_char,
    paths: *const c_char,
    dst: *mut c_char,
    capacity: usize,
    out_len: *mut usize,
) -> LensedStatus {
    guard(|| {
        let rig = rigfields::parse(optional_text(rig_json, "rig_json")?, "rig_json").map_err(invalid)?;
        let overrides = rigfields::parse(optional_text(overrides_json, "overrides_json")?, "overrides_json").map_err(invalid)?;
        let defaults = rigfields::section_defaults();
        let lines: Vec<String> = utf8(paths, "paths")?
            .split('\n')
            .map(|p| p.trim_end_matches('\r'))
            .map(|p| rigfields::field_value(&rig, &overrides, &defaults, p).map_or_else(|| "null".to_string(), |v| v.to_string()))
            .collect();
        write_text(&lines.join("\n"), dst, capacity, out_len)
    })
}

/// Writes whether each effect row of the rig file under the rig overrides is on (rowOn of core/switches.js), "true" or "false" per line of rows, by the rules of rigfields::rows_on.
/// Each line of rows is "key\tkind\tswitches\tcomponents", the paths separated by spaces; rig_json and overrides_json may be null or empty; dst may be null to ask for the length.
#[no_mangle]
pub unsafe extern "C" fn lensed_rig_rows_on(
    rig_json: *const c_char,
    overrides_json: *const c_char,
    rows: *const c_char,
    dst: *mut c_char,
    capacity: usize,
    out_len: *mut usize,
) -> LensedStatus {
    guard(|| {
        let rig = rigfields::parse(optional_text(rig_json, "rig_json")?, "rig_json").map_err(invalid)?;
        let overrides = rigfields::parse(optional_text(overrides_json, "overrides_json")?, "overrides_json").map_err(invalid)?;
        let on = rigfields::rows_on(&rig, &overrides, utf8(rows, "rows")?).map_err(invalid)?;
        let lines: Vec<&str> = on.iter().map(|&b| if b { "true" } else { "false" }).collect();
        write_text(&lines.join("\n"), dst, capacity, out_len)
    })
}

/// Writes the rig overrides with a JSON merge patch of rig fields merged in, by the rules of plugins/nuke/lensed_rig.py set_value and clear_value, as compact JSON with sorted keys, "" when none are left.
/// A null in the patch removes that override and the objects it leaves empty; a field set under lens.barrel sets lens.walls to null when the rig file lists walls of its own; lens.barrel.throat.enabled set to true gives each throat field that neither the overrides nor the rig file set the barrel's value; sensor.focusDistanceMm set while sensor.z is a number sets sensor.z to "auto".
/// depthOfField.quality and the fields its rungs set follow the rules of rigfields::merge_overrides: a rung chosen shows its values, and a field edited by hand makes the quality "custom".
/// rig_json and overrides_json may be null or empty; dst may be null to ask for the length.
#[no_mangle]
pub unsafe extern "C" fn lensed_rig_overrides_merge(
    rig_json: *const c_char,
    overrides_json: *const c_char,
    patch_json: *const c_char,
    dst: *mut c_char,
    capacity: usize,
    out_len: *mut usize,
) -> LensedStatus {
    guard(|| {
        let rig = rigfields::parse(optional_text(rig_json, "rig_json")?, "rig_json").map_err(invalid)?;
        let overrides = rigfields::parse(optional_text(overrides_json, "overrides_json")?, "overrides_json").map_err(invalid)?;
        let patch = rigfields::parse(utf8(patch_json, "patch_json")?, "patch_json").map_err(invalid)?;
        let text = rigfields::merge_overrides(&rig, &overrides, &patch).map_err(invalid)?;
        write_text(&text, dst, capacity, out_len)
    })
}

/// Writes the rigs of the lens library under `dir`, one line per rig, `<path under dir><TAB><menu label>`, in the order and with the labels of the Nuke node's Lens menu (plugins/nuke/lensed_nuke.py library).
/// dst may be null to ask for the length; a folder that cannot be read lists nothing.
#[no_mangle]
pub unsafe extern "C" fn lensed_lens_library(dir: *const c_char, dst: *mut c_char, capacity: usize, out_len: *mut usize) -> LensedStatus {
    guard(|| {
        let dir = utf8(dir, "dir")?;
        let lines: Vec<String> = rigfields::library(std::path::Path::new(dir)).into_iter().map(|e| format!("{}\t{}", e.rel, e.label)).collect();
        write_text(&lines.join("\n"), dst, capacity, out_len)
    })
}

/// Writes the lenses of the installed lens packs and of the user's own lenses (docs/PACKS.md), one line per lens, `<reference><TAB><menu label><TAB><file>`, each pack by name and then "My lenses".
/// The roots are the studio folders of LENSED_LENS_PATH and the user folder; `builtin_dir` (may be null) is the host's own lenses/ folder, which lensed_lens_library lists.
/// dst may be null to ask for the length; with no pack and no user lens the text is empty.
#[no_mangle]
pub unsafe extern "C" fn lensed_lens_menu(builtin_dir: *const c_char, dst: *mut c_char, capacity: usize, out_len: *mut usize) -> LensedStatus {
    guard(|| {
        let builtin = optional_text(builtin_dir, "builtin_dir")?;
        let library = lensed_library::Library::from_env((!builtin.is_empty()).then(|| std::path::PathBuf::from(builtin)));
        let lines: Vec<String> = library.menu().into_iter().map(|e| format!("{}	{}	{}", e.reference, e.label, e.path)).collect();
        write_text(&lines.join("
"), dst, capacity, out_len)
    })
}

/// Writes the file a lens reference names (docs/PACKS.md, References) with forward slashes: a pack or user reference, or a path under `builtin_dir` (may be null).
/// A reference whose pack is not installed, or whose lens the installed pack does not have, is LENSED_NOT_FOUND with the message of docs/PACKS.md in lensed_last_error; a refused reference is LENSED_INVALID_ARGUMENT.
/// dst may be null to ask for the length.
#[no_mangle]
pub unsafe extern "C" fn lensed_lens_resolve(builtin_dir: *const c_char, reference: *const c_char, dst: *mut c_char, capacity: usize, out_len: *mut usize) -> LensedStatus {
    guard(|| {
        let builtin = optional_text(builtin_dir, "builtin_dir")?;
        let reference = utf8(reference, "reference")?;
        let library = lensed_library::Library::from_env((!builtin.is_empty()).then(|| std::path::PathBuf::from(builtin)));
        let resolved = library.resolve(reference).map_err(|e| match e {
            lensed_library::LibraryError::BadReference { .. } => invalid(e.to_string()),
            other => Fail(LENSED_NOT_FOUND, other.to_string()),
        })?;
        write_text(&lensed_library::shown(&resolved.path), dst, capacity, out_len)
    })
}

// A UTF-8 string from a C string that may be null, which is empty text.
fn optional_text<'a>(p: *const c_char, what: &str) -> Result<&'a str, Fail> {
    if p.is_null() {
        return Ok("");
    }
    utf8(p, what)
}

/// Sets the frame number: the frame of the rig's animated values (docs/schema/animation.md) and of the flicker, and the seed of the sensor noise and grain.
/// The rig is normalized again only when an animated value differs from the frame before; animated values the rig cannot take are LENSED_ERROR, and the rig of the frame before stays.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_frame(engine: *mut LensedEngine, frame: u32) -> LensedStatus {
    with_state(engine, |s| s.set_frame(frame).map_err(Fail::from))
}

/// Sets the host's inputs: a JSON object of numbers by name, such as {"focalLength": 50, "focusDistance": 2000, "fNumber": 2.8}, which the input channels of the rig's animation section read; "null" or "{}" removes them.
/// The rig is normalized again only when an animated value changes; values the rig cannot take are LENSED_ERROR, and the inputs before the call stay.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_set_inputs(engine: *mut LensedEngine, json: *const c_char) -> LensedStatus {
    with_state(engine, |s| {
        let text = utf8(json, "json")?;
        s.set_inputs(text).map_err(Fail::from)
    })
}

/// Draws a packed scene file (engine/lensed-gpu/README.md, Packed scene) in place of the scene built from the rig, until a scene input changes; for checks against a scene of `lensed pack`.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_load_packed(engine: *mut LensedEngine, path: *const c_char) -> LensedStatus {
    with_state(engine, |s| {
        let p = utf8(path, "path")?;
        s.load_packed(std::path::Path::new(p)).map_err(invalid)
    })
}

/// Draws the scene and reads back every layer; `view` may be null for render.exposure and unit gains.
#[no_mangle]
pub unsafe extern "C" fn lensed_render(engine: *mut LensedEngine, view: *const LensedView) -> LensedStatus {
    // SAFETY: the host passes a handle returned by lensed_engine_create or lensed_engine_create_pooled and not yet destroyed; with_state checks null.
    let (pool, id) = if engine.is_null() { (None, 0) } else { unsafe { ((*engine).pool.clone(), (*engine).id) } };
    with_state(engine, |s| {
        let mut settings = ViewSettings::default();
        let mut cancel: Option<(extern "C" fn(*mut std::ffi::c_void) -> i32, *mut std::ffi::c_void)> = None;
        if !view.is_null() {
            // SAFETY: view points to a LensedView when not null.
            let v = unsafe { &*view };
            if v.use_rig_exposure == 0 {
                if !v.exposure.is_finite() {
                    return Err(invalid("view.exposure must be finite"));
                }
                settings.exposure = Some(v.exposure);
            }
            settings.per_ghost = v.per_ghost != 0;
            if v.gain_count > 0 {
                if v.gains.is_null() {
                    return Err(invalid("view.gains is null"));
                }
                // SAFETY: gains holds gain_count entries.
                for g in unsafe { std::slice::from_raw_parts(v.gains, v.gain_count) } {
                    let name = utf8(g.name, "view.gains name")?;
                    if !g.gain.is_finite() {
                        return Err(invalid(format!("gain of {name} must be finite")));
                    }
                    settings.gains.insert(name.to_string(), g.gain);
                }
            }
            cancel = v.cancel.map(|f| (f, v.cancel_user));
            if v.layer_count > 0 {
                if v.layers.is_null() {
                    return Err(invalid("view.layers is null"));
                }
                let registry = registry_layers();
                let mut names = Vec::with_capacity(v.layer_count);
                // SAFETY: layers holds layer_count entries.
                for &p in unsafe { std::slice::from_raw_parts(v.layers, v.layer_count) } {
                    let name = utf8(p, "view.layers name")?;
                    if name != BEAUTY && name != COMPOSITE && !registry.contains(&name) {
                        return Err(invalid(format!("view.layers: unknown layer {name}")));
                    }
                    names.push(name.to_string());
                }
                settings.layers = Some(names);
            }
        }
        // The host is asked once per check and the answer is kept, since a host that reports a cancel once reports no cancel afterwards, and the render's error is read after the last check.
        let asked = std::cell::Cell::new(false);
        let cancelled = || {
            if !asked.get() && cancel.is_some_and(|(f, user)| f(user) != 0) {
                asked.set(true);
            }
            asked.get()
        };
        if cancelled() {
            return Err(Fail(LENSED_CANCELLED, "render cancelled".into()));
        }
        let fail = |m: String| if cancelled() { Fail(LENSED_CANCELLED, m) } else { Fail(LENSED_ERROR, m) };
        match &pool {
            // A pooled engine whose last render is still the answer needs no GPU engine.
            Some(pool) if !s.has_render(&settings) => pool.render(id, s, &settings, &cancelled).map_err(fail),
            _ => s.render(&settings, &cancelled).map_err(fail),
        }
    })
}

/// Writes the names of the layers of the last render, one per line, with a terminating NUL, into dst when it holds `capacity` bytes; `out_len` receives the length without the NUL.
#[no_mangle]
pub unsafe extern "C" fn lensed_layer_names(engine: *mut LensedEngine, dst: *mut c_char, capacity: usize, out_len: *mut usize) -> LensedStatus {
    with_state(engine, |s| {
        let text = s.layer_names().join("\n");
        write_text(&text, dst, capacity, out_len)
    })
}

/// Writes the focus distance in mm from the first surface vertex that focuses the engine's rig (the rig set as JSON text under the overrides, the patch, the view rows, and the frame's animated values) on a depth in mm from the plate camera center.
/// A depth that is not finite or not positive, or at 1e9 mm or beyond, gives 1e9; a distance closer than the lens focuses is clamped when the rig renders.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_focus_for_depth(engine: *mut LensedEngine, depth_mm: f64, out_focus_mm: *mut f64) -> LensedStatus {
    with_state(engine, |s| {
        if out_focus_mm.is_null() {
            return Err(invalid("lensed_scene_focus_for_depth: out_focus_mm is null"));
        }
        let focus = s.focus_for_depth(depth_mm).map_err(invalid)?;
        // SAFETY: the caller passes a writable double.
        unsafe { *out_focus_mm = focus };
        Ok(())
    })
}

/// The rig warnings of the rig the engine renders with, one per line, NUL terminated, into dst of capacity bytes; out_len receives the length without the NUL; "" when there are none.
/// They are the fields of the merged rig document this build does not know and a focus distance clamped to the lens's closest focus (docs/schema/motion.md); dst may be null to ask for the length.
#[no_mangle]
pub unsafe extern "C" fn lensed_scene_rig_warnings(engine: *mut LensedEngine, dst: *mut c_char, capacity: usize, out_len: *mut usize) -> LensedStatus {
    with_state(engine, |s| {
        let text = s.rig_warnings().join("
");
        write_text(&text, dst, capacity, out_len)
    })
}

/// Flags of lensed_engine_set_memory_policy: keep only the layers a render's view names (and its per ghost layers), not the layers a composite was summed from.
pub const LENSED_MEMORY_KEEP_REQUESTED_LAYERS: u32 = 1;
/// Flags of lensed_engine_set_memory_policy: release the engine's readback buffers after each render.
pub const LENSED_MEMORY_RELEASE_READBACK: u32 = 2;

/// Sets what a render keeps after it returns, a combination of the LENSED_MEMORY_ flags; 0, the default, keeps every layer read back and the readback buffers.
#[no_mangle]
pub unsafe extern "C" fn lensed_engine_set_memory_policy(engine: *mut LensedEngine, flags: u32) -> LensedStatus {
    with_state(engine, |s| {
        if flags & !(LENSED_MEMORY_KEEP_REQUESTED_LAYERS | LENSED_MEMORY_RELEASE_READBACK) != 0 {
            return Err(invalid(format!("unknown memory policy flags {flags:#x}")));
        }
        s.set_memory_policy(lensed_session::MemoryPolicy {
            keep_requested_only: flags & LENSED_MEMORY_KEEP_REQUESTED_LAYERS != 0,
            release_readback: flags & LENSED_MEMORY_RELEASE_READBACK != 0,
        });
        Ok(())
    })
}

/// The least and the most GPU memory share lensed_engine_set_memory_share takes.
pub const LENSED_MEMORY_SHARE_MIN: f64 = 0.05;
pub const LENSED_MEMORY_SHARE_MAX: f64 = 1.0;

/// Sets the share of the adapter's memory the engine may use (lensed_gpu::HostKind::Plugin's when never set); the engines of a pool split it, and each render takes the share of the engine it renders for.
/// The scene the GPU engine holds is planned again at the next render: which caches are kept and whether a frame is refused may change, the picture does not.
/// A share outside LENSED_MEMORY_SHARE_MIN to LENSED_MEMORY_SHARE_MAX, or one that is not finite, is LENSED_INVALID_ARGUMENT; LENSED_GPU_BUDGET overrides it.
#[no_mangle]
pub unsafe extern "C" fn lensed_engine_set_memory_share(engine: *mut LensedEngine, share: f64) -> LensedStatus {
    let pooled = !engine.is_null() && unsafe { (*engine).pool.is_some() };
    with_state(engine, |s| {
        if !(LENSED_MEMORY_SHARE_MIN..=LENSED_MEMORY_SHARE_MAX).contains(&share) {
            return Err(invalid(format!("memory share {share} is outside {LENSED_MEMORY_SHARE_MIN} to {LENSED_MEMORY_SHARE_MAX}")));
        }
        s.set_memory_share(Some(share));
        // An engine of its own takes the share now; a pooled one takes it when a render leases a GPU engine (lensed_session::pool).
        if !pooled {
            s.set_budget(lensed_session::BudgetSetting { bytes: None, fraction: Some(share), host: lensed_session::HostKind::Plugin });
        }
        Ok(())
    })
}

/// Drops the layers of the last render, for a host that has copied what it needs; lensed_layer_get then finds none until the next render.
#[no_mangle]
pub unsafe extern "C" fn lensed_layers_release(engine: *mut LensedEngine) -> LensedStatus {
    with_state(engine, |s| {
        s.release_layers();
        Ok(())
    })
}

/// Releases the GPU side of an engine and the layers of its last render, keeping its inputs, pack cache, and tracker history; the next render makes a GPU engine again and uploads the scene.
/// For a pooled engine this drops every GPU engine of its pool that no render holds now.
#[no_mangle]
pub unsafe extern "C" fn lensed_engine_release_gpu(engine: *mut LensedEngine) -> LensedStatus {
    // SAFETY: the host passes a handle returned by lensed_engine_create or lensed_engine_create_pooled and not yet destroyed; with_state checks null.
    let pool = if engine.is_null() { None } else { unsafe { (*engine).pool.clone() } };
    with_state(engine, |s| {
        s.release_layers();
        match &pool {
            Some(pool) => pool.trim(),
            None => s.drop_engine(),
        }
        Ok(())
    })
}

/// Copies one layer of the last render: RGB floats at the sensor resolution, rows top first.
/// `name` is "beauty", "composite", a registry layer, or ghost_<id>; dst may be null to ask for the size, else it holds `capacity` floats.
#[no_mangle]
pub unsafe extern "C" fn lensed_layer_get(
    engine: *mut LensedEngine,
    name: *const c_char,
    out_width: *mut u32,
    out_height: *mut u32,
    out_channels: *mut u32,
    dst: *mut f32,
    capacity: usize,
) -> LensedStatus {
    with_state(engine, |s| {
        let name = utf8(name, "name")?;
        if !s.rendered {
            return Err(Fail(LENSED_NO_SCENE, "no render yet: call lensed_render first".into()));
        }
        let l = s.layer(name).ok_or_else(|| Fail(LENSED_NOT_FOUND, format!("no layer named {name} in the last render (lensed_layer_names lists them)")))?;
        // SAFETY: each out pointer is writable when not null.
        unsafe {
            if !out_width.is_null() {
                *out_width = s.width;
            }
            if !out_height.is_null() {
                *out_height = s.height;
            }
            if !out_channels.is_null() {
                *out_channels = 3;
            }
        }
        if dst.is_null() {
            return Ok(());
        }
        if capacity < l.data.len() {
            return Err(Fail(LENSED_BUFFER_TOO_SMALL, format!("layer {name} needs {} floats, the buffer holds {capacity}", l.data.len())));
        }
        // SAFETY: dst holds capacity floats, checked above to fit the layer.
        unsafe { std::ptr::copy_nonoverlapping(l.data.as_ptr(), dst, l.data.len()) };
        Ok(())
    })
}
