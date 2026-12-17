// After Effects effect of Lensed: the layer is the plate, sources are extracted from it, and the engine draws the lens artifacts through the C ABI of engine/lensed-ffi.
// docs/PLUGINS.md (After Effects plugin) lists the parameters and the plugin folder layout.
// The plugin is built on the after-effects crate, whose bindings and PiPL writer need no Adobe SDK.

// The code ae::define_effect! writes trips these lints, and a lint attribute on the macro call does not reach it.
#![allow(clippy::drop_non_drop, clippy::question_mark)]

use after_effects as ae;
use lensed_ffi as lf;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ffi::{CStr, CString, c_char};
use std::fmt;
use std::io::Write as _;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

// The generated tables keep the tooltips, which After Effects has no place for.
#[allow(dead_code)]
#[rustfmt::skip]
mod fields;
mod link;
mod params;
mod report;
mod text;

use fields::*;
use report::*;
use text::*;

// ---- Parameter names ----

// A parameter's key: its name, which also gives the parameter's id in the project (the after-effects crate hashes the Debug text).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pk(pub &'static str);

impl fmt::Debug for Pk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

// The key of a name made at run time, kept for the life of the process.
pub fn key(name: &str) -> Pk {
    static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut set = NAMES.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap();
    if let Some(s) = set.get(name) {
        return Pk(s);
    }
    let s: &'static str = Box::leak(name.to_string().into_boxed_str());
    set.insert(s);
    Pk(s)
}

pub const P_LENS: Pk = Pk("lens");
pub const P_RESET: Pk = Pk("resetToLens");
pub const P_OPEN_APP: Pk = Pk("openApp");
pub const P_RIG_FILE: Pk = Pk("rigFile");
// The read only squeeze of the Lens group: the rig file's nominal squeeze (lens_squeeze).
pub const P_LENS_SQUEEZE: Pk = Pk("lensSqueeze");
pub const P_COLORSPACE: Pk = Pk("colorspace");
pub const P_THRESHOLD: Pk = Pk("threshold");
pub const P_TRACK: Pk = Pk("track");
pub const P_EXPOSURE: Pk = Pk("exposure");
pub const P_GHOST_SCALE: Pk = Pk("ghostScale");
pub const P_OUTPUT: Pk = Pk("output");
pub const P_SOURCES: Pk = Pk("sources");
pub const P_SCENE_LIGHTS: Pk = Pk("sceneLights");
pub const P_FLARE_TINT: Pk = Pk("flareTint");
pub const P_FLARE_TINT_COLOR: Pk = Pk("flareTintColor");
pub const P_CAMERA_APERTURE: Pk = Pk("cameraAperture");
pub const P_CAMERA_FOCAL: Pk = Pk("cameraFocal");
pub const P_PLATE_SQUEEZE: Pk = Pk("plateSqueeze");
pub const P_SCENE_UNIT: Pk = Pk("sceneUnit");
pub const P_CAMERA_FIT: Pk = Pk("cameraFit");
pub const P_RETRACK: Pk = Pk("retrack");
pub const P_SOURCE_GAIN: Pk = Pk("sourceGain");
pub const P_LIGHT: Pk = Pk("light");
pub const P_LIGHT_POSITION: Pk = Pk("lightPosition");
pub const P_LIGHT_BRIGHTNESS: Pk = Pk("lightBrightness");
pub const P_LIGHT_SIZE: Pk = Pk("lightSize");
pub const P_VIEW_ROWS: Pk = Pk("viewRows");
pub const P_BARREL_PRESET: Pk = Pk("barrelPreset");
pub const P_CONTAMINATION_PRESET: Pk = Pk("contaminationPreset");
pub const P_DEPTH_LAYER: Pk = Pk("depthLayer");
pub const P_DEPTH_CHANNEL: Pk = Pk("depthChannel");
pub const P_DEPTH_UNIT: Pk = Pk("depthUnit");
pub const P_DEPTH_INVERSE: Pk = Pk("depthInverse");
// Whether the depth channel is taken as After Effects hands it over, without the curve of Colorspace undone; the last parameter.
pub const P_DEPTH_RAW: Pk = Pk("depthRaw");
pub const P_FOCUS_FROM: Pk = Pk("focusFrom");
pub const P_FOCUS_DISTANCE: Pk = Pk("focusDistance");
pub const P_FOCUS_DEPTH: Pk = Pk("focusDepth");
pub const P_FOCUS_POINT: Pk = Pk("focusPoint");
// The rows that show the warnings of the last render, their names set to the warnings (warning_rows).
pub const P_WARNINGS: [Pk; 3] = [Pk("warning1"), Pk("warning2"), Pk("warning3")];

// Choices of the depth channel parameter: which channel of the depth layer holds the depth, as Displacement Map's Use For Horizontal Displacement chooses one.
pub const DEPTH_CHANNEL_LABELS: [&str; 5] = ["Red", "Green", "Blue", "Alpha", "Luminance"];
// Choices of the depth unit parameter and their millimeters per unit, as kDepthUnitMm of the OpenFX plugin (plugins/ofx/src/lensed_ofx.h).
pub const DEPTH_UNIT_LABELS: [&str; 5] = ["mm", "cm", "m", "in", "ft"];
pub const DEPTH_UNIT_MM: [f64; 5] = [1.0, 10.0, 1000.0, 25.4, 304.8];
pub const DEPTH_UNIT_DEFAULT: usize = 2;
// Choices of the focus source, as kFocusFromLabels of the OpenFX plugin.
pub const FOCUS_FROM_LABELS: [&str; 4] = ["Rig", "Distance", "Depth", "Point"];
pub const FOCUS_RIG: i32 = 0;
pub const FOCUS_DISTANCE: i32 = 1;
pub const FOCUS_DEPTH: i32 = 2;
pub const FOCUS_POINT: i32 = 3;
// The largest focus distance the focus controls hold, which stands for infinity.
pub const FOCUS_INFINITY_MM: f64 = 1e9;
// The share of GPU memory the engine may use (lensed_engine_set_memory_share), added after every parameter of its time, with the default and range of the OpenFX plugin's (kMemoryShareDefault).
pub const P_MEMORY_SHARE: Pk = Pk("memoryShare");
pub const MEMORY_SHARE_DEFAULT: f64 = 0.7;
pub const MEMORY_SHARE_MIN: f64 = 0.2;
pub const MEMORY_SHARE_MAX: f64 = 0.9;

// Choices of the plate squeeze parameter (sources.plateSqueeze).
pub const PLATE_SQUEEZE_LABELS: [&str; 3] = ["Auto", "Spherical or desqueezed", "Squeezed anamorphic"];
pub const CAMERA_FIT_LABELS: [&str; 2] = ["Fit to camera", "Physical"];
pub const CAMERA_FIT_VALUES: [&str; 2] = ["camera", "physical"];

// Choices of the sources parameter: emitters from the plate, from the lights of a 3D scene, from the manual source, or from the plate and the 3D scene together.
pub const SOURCES_LABELS: [&str; 4] = ["Plate", "3D", "Manual", "Plate + 3D"];
pub const SOURCES_PLATE: i32 = 0;
pub const SOURCES_3D: i32 = 1;
pub const SOURCES_MANUAL: i32 = 2;
pub const SOURCES_PLATE_3D: i32 = 3;

pub fn reads_plate(sources: i32) -> bool {
    sources == SOURCES_PLATE || sources == SOURCES_PLATE_3D
}

pub fn reads_scene(sources: i32) -> bool {
    sources == SOURCES_3D || sources == SOURCES_PLATE_3D
}

// Choices of the colorspace parameter: the three linear spaces in the order of the LENSED_COLORSPACE_ values, then two display encodings of Rec. 709 (docs/INPUTS.md, Input color spaces).
pub const COLORSPACE_LABELS: [&str; 5] = ["Linear Rec. 709", "ACEScg", "ACES2065-1", "sRGB", "Rec. 709 (BT.1886)"];
// The default colorspace: Rec. 709 (BT.1886), the 2.4 power an After Effects project without color management and without a linear working space encodes its pixels with.
pub const COLORSPACE_DEFAULT: i32 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Linear,
    Srgb,
    Bt1886,
}

pub fn transfer_of(colorspace: i32) -> Transfer {
    match colorspace {
        3 => Transfer::Srgb,
        4 => Transfer::Bt1886,
        _ => Transfer::Linear,
    }
}

// Decodes an encoded value to linear: the sRGB piecewise curve (IEC 61966-2-1) or a pure 2.4 power (ITU-R BT.1886 with a black level of 0), continued above 1 by the same formula; negative values pass through.
// The negated comparison passes NaN through.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn decode_transfer(x: f32, t: Transfer) -> f32 {
    if t == Transfer::Linear || !(x > 0.0) {
        return x;
    }
    if t == Transfer::Srgb {
        return if x <= 0.04045 { x / 12.92 } else { ((x as f64 + 0.055) / 1.055).powf(2.4) as f32 };
    }
    (x as f64).powf(2.4) as f32
}

// Encodes a linear value with the inverse of decode_transfer.
// The negated comparison passes NaN through.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn encode_transfer(v: f32, t: Transfer) -> f32 {
    if t == Transfer::Linear || !(v > 0.0) {
        return v;
    }
    if t == Transfer::Srgb {
        return if v <= 0.0031308 { v * 12.92 } else { (1.055 * (v as f64).powf(1.0 / 2.4) - 0.055) as f32 };
    }
    (v as f64).powf(1.0 / 2.4) as f32
}

// The flicker and tracking parameters, FLICKER_PARAMS and TRACK_PARAMS, are in fields.rs (generated by tools/nuke_panel_data.mjs).

// ---- Process state ----

// A lens of the plugin's lens menu: what RigDoc.rig holds for it (a path under the library, or a pack or user reference of docs/PACKS.md), its menu label, and its file.
// The library's rigs come from lensed_lens_library, then the lenses of the installed packs and the user lens folder from lensed_lens_menu.
pub struct LensEntry {
    pub rel: String,
    pub label: String,
    pub path: String,
}

// What the plugin reads once per process: its resources folder, the engine's layers and view rows, the lens library, and the rig paths a sync asks for.
pub struct Globals {
    pub resources: String,
    pub layers: Vec<String>,
    pub layer_mix: Vec<String>,
    pub view_rows: Vec<String>,
    pub library: Vec<LensEntry>,
    // The rig paths asked of lensed_rig_field_values: every field's path, then each preset condition's that is not a field's.
    pub query_paths: Vec<String>,
    pub query_text: String,
    // The index in query_paths of each field of RIG_FIELDS.
    pub field_query: Vec<usize>,
    // The index in query_paths of lens.zoom.gaps.
    pub zoom_gaps_query: usize,
    // The value of every query path in the default rig.
    pub defaults: Vec<String>,
    // Whether each row of ROW_SWITCHES is on in the default rig, then whether it names an edge finish (rows_on).
    pub default_rows: Vec<bool>,
}

#[cfg(windows)]
fn module_dir() -> String {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
    };
    let mut module: HMODULE = std::ptr::null_mut();
    let mut path = vec![0u16; 4096];
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            module_dir as *const () as *const u16,
            &mut module,
        );
        let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
        path.truncate(n);
    }
    let p = String::from_utf16_lossy(&path).replace('\\', "/");
    match p.rfind('/') {
        Some(i) => p[..i].to_string(),
        None => p,
    }
}

#[cfg(not(windows))]
fn module_dir() -> String {
    String::new()
}

pub fn globals() -> &'static Globals {
    static G: OnceLock<Globals> = OnceLock::new();
    G.get_or_init(|| {
        let dir = module_dir();
        // The kernels and the lens library sit in the Resources folder next to the plugin binary.
        let resources = if dir.is_empty() { String::new() } else { format!("{dir}/Resources") };
        // The engine finds the DXC compiler through LENSED_DXC, the PATH, or the Windows SDK; a dxcompiler.dll next to the plugin is offered through LENSED_DXC.
        let dxc = format!("{dir}/dxcompiler.dll");
        if std::env::var_os("LENSED_DXC").is_none() && !dir.is_empty() && std::path::Path::new(&dxc).exists() {
            unsafe { std::env::set_var("LENSED_DXC", &dxc) };
        }
        let mut layers = Vec::new();
        let mut layer_mix = Vec::new();
        for i in 0..lf::lensed_registry_layer_count() {
            layers.push(cstr_to_string(lf::lensed_registry_layer_name(i)));
            layer_mix.push(cstr_to_string(lf::lensed_registry_layer_mix(i)));
        }
        let view_rows = (0..lf::lensed_view_row_count()).map(|i| cstr_to_string(lf::lensed_view_row_name(i))).collect();
        let lenses = if resources.is_empty() { "lenses".to_string() } else { format!("{resources}/lenses") };
        let library = lens_library(&lenses);
        let mut query_paths: Vec<String> = Vec::new();
        let index = |path: &str, list: &mut Vec<String>| match list.iter().position(|p| p == path) {
            Some(i) => i,
            None => {
                list.push(path.to_string());
                list.len() - 1
            }
        };
        let field_query = RIG_FIELDS.iter().map(|f| index(f.path, &mut query_paths)).collect();
        for c in BARREL_PRESET_CONDITIONS.iter().chain(CONTAMINATION_PRESET_CONDITIONS.iter()) {
            index(c.path, &mut query_paths);
        }
        // The rig file's zoom gaps, null for a lens without lens.zoom, whose Zoom parameter an edit leaves alone.
        let zoom_gaps_query = index("lens.zoom.gaps", &mut query_paths);
        let query_text = query_paths.join("\n");
        // The parameters' defaults are those of the rig a new instance opens (start_rig).
        let default_rig = std::fs::read_to_string(format!("{lenses}/{}", start_rig(&lenses))).unwrap_or_default();
        let defaults = field_values_for(&query_text, query_paths.len(), &default_rig, "")
            .or_else(|| field_values_for(&query_text, query_paths.len(), "", ""))
            .unwrap_or_else(|| vec!["null".to_string(); query_paths.len()]);
        let default_rows = rows_on(&default_rig, "").unwrap_or_else(|| vec![false; ROW_SWITCHES.len() + 1]);
        Globals { resources, layers, layer_mix, view_rows, library, query_paths, query_text, field_query, zoom_gaps_query, defaults, default_rows }
    })
}

// The default rig under the lens library: the lens of a saved project whose rig state names none, and of a new instance when the library lacks the first look's lens (FIRST_LOOK_LENS).
pub const DEFAULT_RIG: &str = "dgauss.50mm.json";

// The library rig a new instance opens in the lens library `lenses`: the first look's lens when the folder holds it, else DEFAULT_RIG.
pub fn start_rig(lenses: &str) -> &'static str {
    if std::path::Path::new(&format!("{lenses}/{FIRST_LOOK_LENS}")).is_file() { FIRST_LOOK_LENS } else { DEFAULT_RIG }
}

pub fn lenses_dir() -> String {
    let g = globals();
    if g.resources.is_empty() { "lenses".to_string() } else { format!("{}/lenses", g.resources) }
}

fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

// The text a lensed_ call writes into a buffer: asked for its length first, then written; None when the call fails.
pub fn ffi_text(call: impl Fn(*mut c_char, usize, *mut usize) -> i32) -> Option<String> {
    let mut n = 0usize;
    if call(std::ptr::null_mut(), 0, &mut n) != lf::LENSED_OK {
        return None;
    }
    let mut buf = vec![0u8; n + 1];
    if call(buf.as_mut_ptr() as *mut c_char, buf.len(), &mut n) != lf::LENSED_OK {
        return None;
    }
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

fn lens_library(dir: &str) -> Vec<LensEntry> {
    let d = cstring(dir);
    let mut out: Vec<LensEntry> = ffi_text(|dst, cap, len| unsafe { lf::lensed_lens_library(d.as_ptr(), dst, cap, len) })
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('\t').map(|(rel, label)| LensEntry { rel: rel.to_string(), label: label.to_string(), path: format!("{dir}/{rel}") }))
        .collect();
    let added = ffi_text(|dst, cap, len| unsafe { lf::lensed_lens_menu(d.as_ptr(), dst, cap, len) }).unwrap_or_default();
    for line in added.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if let [reference, label, path] = cols[..] {
            out.push(LensEntry { rel: reference.to_string(), label: label.to_string(), path: path.to_string() });
        }
    }
    out
}

// The file a pack or user lens reference names (lensed_lens_resolve), or the message of docs/PACKS.md when its pack is not installed.
pub fn resolve_lens_ref(reference: &str) -> Result<String, String> {
    let (d, r) = (cstring(&lenses_dir()), cstring(reference));
    ffi_text(|dst, cap, len| unsafe { lf::lensed_lens_resolve(d.as_ptr(), r.as_ptr(), dst, cap, len) }).ok_or_else(|| cstr_to_string(lf::lensed_last_error()))
}

// Whether a rig state names its rig by a pack or user reference.
pub fn is_lens_ref(rig: &str) -> bool {
    rig.starts_with("pack:") || rig.starts_with("user:")
}

fn field_values_for(query: &str, count: usize, rig: &str, overrides: &str) -> Option<Vec<String>> {
    let (q, r, o) = (cstring(query), cstring(rig), cstring(overrides));
    let text = ffi_text(|dst, cap, len| unsafe { lf::lensed_rig_field_values(r.as_ptr(), o.as_ptr(), q.as_ptr(), dst, cap, len) })?;
    let lines: Vec<String> = text.split('\n').map(|s| s.to_string()).collect();
    (lines.len() == count).then_some(lines)
}

// The value each query path renders with, as JSON text, for a rig file's text and the rig overrides; None when either is not JSON.
pub fn field_values(rig: &str, overrides: &str) -> Option<Vec<String>> {
    let g = globals();
    field_values_for(&g.query_text, g.query_paths.len(), rig, overrides)
}

// The nominal squeeze of a rig file's lens (lensed_lens_squeeze), or None when the rig does not read.
pub fn lens_squeeze(rig: &str) -> Option<f64> {
    let r = cstring(rig);
    let mut out = 0.0f64;
    (unsafe { lf::lensed_lens_squeeze(r.as_ptr(), &mut out) } == lf::LENSED_OK).then_some(out)
}

// Whether each row of ROW_SWITCHES is on in a rig file under the rig overrides, then whether the rig names an edge finish (lensed_rig_rows_on); None when the rig does not read.
pub fn rows_on(rig: &str, overrides: &str) -> Option<Vec<bool>> {
    let (r, o, q) = (cstring(rig), cstring(overrides), cstring(ROWS_ON_QUERY));
    let text = ffi_text(|dst, cap, len| unsafe { lf::lensed_rig_rows_on(r.as_ptr(), o.as_ptr(), q.as_ptr(), dst, cap, len) })?;
    let on: Vec<bool> = text.split('\n').map(|l| l == "true").collect();
    (on.len() == ROW_SWITCHES.len() + 1).then_some(on)
}

// The index of a row in ROW_SWITCHES.
pub fn row_index(key: &str) -> Option<usize> {
    ROW_SWITCHES.iter().position(|r| r.key == key)
}

// The values each rig path renders with, as JSON text, for a rig file and the rig overrides (lensed_rig_field_values); None when either is not JSON.
pub fn values_of(rig: &str, overrides: &str, paths: &[&str]) -> Option<Vec<String>> {
    field_values_for(&paths.join("\n"), paths.len(), rig, overrides)
}

// Merges a JSON merge patch of rig fields into the rig overrides (lensed_rig_overrides_merge).
pub fn merge_overrides(rig: &str, overrides: &str, patch: &str) -> Option<String> {
    let (r, o, p) = (cstring(rig), cstring(overrides), cstring(patch));
    ffi_text(|dst, cap, len| unsafe { lf::lensed_rig_overrides_merge(r.as_ptr(), o.as_ptr(), p.as_ptr(), dst, cap, len) })
}

// The index of the preset the values match (the first whose conditions all hold), or the preset count for custom.
pub fn match_preset(presets: &[RigPreset], conditions: &[RigPresetCondition], values: &[String]) -> usize {
    let g = globals();
    for (i, p) in presets.iter().enumerate() {
        let same = conditions[p.first..p.first + p.count]
            .iter()
            .all(|c| g.query_paths.iter().position(|q| q == c.path).and_then(|q| values.get(q)).is_some_and(|v| json_equal(v, c.value)));
        if same {
            return i;
        }
    }
    presets.len()
}

// ---- Rig state ----

// The version of the layer rows' conversion a rig state holds once its rows are converted (params::convert_rows); 0 before it.
pub const ROWS_VERSION: u32 = 1;

// The rig state saved in the project: the rig file (a path under the lens library, a pack or user reference, or an absolute path), the rig overrides (a JSON merge patch of rig fields), the scene lights file, the Retrack count, and the version of the rows' conversion.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, PartialOrd, Debug)]
pub struct RigDoc {
    #[serde(default)]
    pub rig: String,
    #[serde(default)]
    pub overrides: String,
    #[serde(default, rename = "sceneLights")]
    pub scene_lights: String,
    #[serde(default)]
    pub epoch: u32,
    // 0 for a saved project from before the rows switched the rig sections, whose rows are converted at the next change of a parameter.
    #[serde(default)]
    pub rows: u32,
}

impl RigDoc {
    // The rig file's path: a library path is under the lens library, a pack or user reference the file it resolves to (the reference itself when it does not resolve), an absolute path as it is, and an empty one the default rig.
    pub fn rig_path(&self) -> String {
        self.resolved_rig_path().unwrap_or_else(|_| self.rig.clone())
    }

    // The rig file's path as rig_path finds it, or the message of docs/PACKS.md for a reference whose pack is not installed.
    pub fn resolved_rig_path(&self) -> Result<String, String> {
        if is_lens_ref(&self.rig) {
            return resolve_lens_ref(&self.rig);
        }
        let rig = if self.rig.is_empty() { DEFAULT_RIG } else { self.rig.as_str() };
        let absolute = rig.starts_with('/') || rig.starts_with('\\') || rig.as_bytes().get(1) == Some(&b':');
        Ok(if absolute { rig.replace('\\', "/") } else { format!("{}/{}", lenses_dir(), rig) })
    }

    pub fn rig_text(&self) -> String {
        std::fs::read_to_string(self.rig_path()).unwrap_or_default()
    }
}

// ---- Debug log ----

// The file named by the LENSED_AE_LOG environment variable, or None.
pub fn log_path() -> Option<&'static str> {
    static PATH: OnceLock<String> = OnceLock::new();
    let p = PATH.get_or_init(|| std::env::var("LENSED_AE_LOG").unwrap_or_default());
    if p.is_empty() { None } else { Some(p.as_str()) }
}

// Appends a line to the debug log; without LENSED_AE_LOG it does nothing.
pub fn debug_log(line: impl FnOnce() -> String) {
    let Some(path) = log_path() else { return };
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", line());
    }
}

// ---- Engines ----

// The engine of one effect instance and the inputs it was last given, so an unchanged input is not sent again.
pub struct Slot {
    pub engine: *mut lf::LensedEngine,
    pub rig_path: String,
    pub rig_text: String,
    pub patch: String,
    pub lens_fit: i32,
    pub view_rows: String,
    pub overrides: String,
    pub plate: Vec<f32>,
    // The plate's width and height, its frame, the downsample factors it was read at, and its colorspace (a LENSED_COLORSPACE_ value), for the app link.
    pub plate_size: (usize, usize),
    pub plate_frame: i64,
    pub plate_scale: (f64, f64),
    pub plate_colorspace: i32,
    pub pixels: Vec<f32>,
    pub earlier: Vec<f32>,
    // The depth plate the engine holds (premultiplied RGBA and depth in mm), its size and colorspace, so a render whose plate is the same does not set it again.
    pub depth_rgba: Vec<f32>,
    pub depth_mm: Vec<f32>,
    pub depth_size: (usize, usize),
    pub depth_colorspace: i32,
    pub depth_set: bool,
    // The warnings of the last render, which the Warnings rows show.
    pub warnings: Vec<String>,
    // Whether the last render passed the layer through, its one warning saying why (Failure::Skip).
    pub skipped: bool,
}

unsafe impl Send for Slot {}

impl Default for Slot {
    fn default() -> Self {
        Slot {
            engine: std::ptr::null_mut(),
            rig_path: String::new(),
            rig_text: String::new(),
            patch: String::new(),
            lens_fit: -1,
            view_rows: String::new(),
            overrides: String::new(),
            plate: Vec::new(),
            plate_size: (0, 0),
            plate_frame: 0,
            plate_scale: (1.0, 1.0),
            plate_colorspace: 0,
            pixels: Vec::new(),
            earlier: Vec::new(),
            depth_rgba: Vec::new(),
            depth_mm: Vec::new(),
            depth_size: (0, 0),
            depth_colorspace: -1,
            depth_set: false,
            warnings: Vec::new(),
            skipped: false,
        }
    }
}

impl Slot {
    pub fn forget(&mut self) {
        if !self.engine.is_null() {
            unsafe { lf::lensed_engine_destroy(self.engine) };
        }
        *self = Slot::default();
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if !self.engine.is_null() {
            unsafe { lf::lensed_engine_destroy(self.engine) };
        }
    }
}

// The engines of the effect instances, by the id the instance's sequence data holds.
fn engines() -> &'static Mutex<std::collections::HashMap<u64, Arc<Mutex<Slot>>>> {
    static E: OnceLock<Mutex<std::collections::HashMap<u64, Arc<Mutex<Slot>>>>> = OnceLock::new();
    E.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub fn slot(id: u64) -> Arc<Mutex<Slot>> {
    engines().lock().unwrap().entry(id).or_insert_with(|| Arc::new(Mutex::new(Slot::default()))).clone()
}

pub fn drop_slot(id: u64) {
    engines().lock().unwrap().remove(&id);
}

fn new_id() -> u64 {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    (t ^ (n.wrapping_mul(0x9E37_79B9_7F4A_7C15))) | 1
}

// ---- Effect ----

#[derive(Default)]
struct Plugin {}

// The sequence data of an effect instance, saved with the project: the id of its engine and the rig state.
#[derive(Serialize, Deserialize)]
struct Instance {
    id: u64,
    doc: RigDoc,
}

impl Default for Instance {
    fn default() -> Self {
        Instance { id: 0, doc: RigDoc { rig: DEFAULT_RIG.to_string(), ..Default::default() } }
    }
}

ae::define_effect!(Plugin, Instance, Pk);

impl AdobePluginGlobal for Plugin {
    fn params_setup(&self, params: &mut ae::Parameters<Pk>, in_data: InData, _: OutData) -> Result<(), Error> {
        let result = params::setup(params, in_data);
        debug_log(|| format!("params setup: {} parameters, {:?}", params.num_params(), result));
        result
    }

    fn handle_command(&mut self, cmd: ae::Command, _in_data: InData, mut out_data: OutData, _params: &mut ae::Parameters<Pk>) -> Result<(), ae::Error> {
        match cmd {
            ae::Command::About => {
                set_message(&mut out_data, &format!(
                    "Lensed\r{}\rRenders the lens artifacts of the bright sources of the layer.",
                    cstr_to_string(lf::lensed_version())
                ), false);
            }
            ae::Command::GlobalSetup => {
                // A panic is caught by the after-effects crate (catch_panics in build.rs) and also written to the debug log.
                std::panic::set_hook(Box::new(|info| debug_log(|| format!("panic: {info}"))));
                if lf::lensed_abi_check(
                    std::mem::size_of::<lf::LensedEngineOptions>(),
                    std::mem::size_of::<lf::LensedEmitter>(),
                    std::mem::size_of::<lf::LensedLayerGain>(),
                    std::mem::size_of::<lf::LensedView>(),
                ) != lf::LENSED_OK
                {
                    return Err(Error::BadCallbackParameter);
                }
                let g = globals();
                debug_log(|| format!("global setup: resources {}, {} lenses, {} layers", g.resources, g.library.len(), g.layers.len()));
            }
            _ => {}
        }
        Ok(())
    }
}

impl AdobePluginInstance for Instance {
    // Version 2: the id, then the rig state as JSON text.
    fn flatten(&self) -> Result<(u16, Vec<u8>), Error> {
        let mut bytes = self.id.to_le_bytes().to_vec();
        bytes.extend(serde_json::to_vec(&self.doc).unwrap_or_default());
        Ok((2, bytes))
    }

    fn unflatten(version: u16, bytes: &[u8]) -> Result<Self, Error> {
        let id = bytes.get(0..8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).unwrap_or(0);
        let mut inst = Instance { id: if id == 0 { new_id() } else { id }, ..Default::default() };
        if version >= 2
            && let Ok(doc) = serde_json::from_slice::<RigDoc>(&bytes[bytes.len().min(8)..])
        {
            inst.doc = doc;
        }
        Ok(inst)
    }

    fn render(&self, _: &mut PluginState, _: &Layer, _: &mut Layer) -> Result<(), ae::Error> {
        Ok(())
    }

    fn handle_command(&mut self, plugin: &mut PluginState, cmd: ae::Command) -> Result<(), ae::Error> {
        match cmd {
            ae::Command::SequenceSetup => {
                // A new instance: it opens the first look's lens (start_rig), its rows start at their defaults, the lens's sections and the first look's rows, whose rig switches it writes.
                self.id = new_id();
                if self.doc.rig == DEFAULT_RIG {
                    self.doc.rig = start_rig(&lenses_dir()).to_string();
                }
                params::first_look(&mut self.doc);
            }
            ae::Command::SequenceSetdown => {
                drop_slot(self.id);
            }
            ae::Command::SmartPreRender { extra } => {
                let depth_index = plugin.params.index(P_DEPTH_LAYER).map(|i| i as i32);
                render::pre_render(plugin.in_data, extra, depth_index)?;
            }
            ae::Command::UpdateParamsUi => {
                debug_log(|| "update params ui".to_string());
                params::show_warnings(self.id, plugin.params, &self.doc);
            }
            ae::Command::SmartRender { extra } => {
                let in_data = plugin.in_data;
                let mut out_data = plugin.out_data;
                let before = slot(self.id).lock().map(|s| s.warnings.clone()).unwrap_or_default();
                let result = render::smart_render(self.id, &self.doc, in_data, plugin.params, extra);
                let first = match &result {
                    Err(Failure::Skip(message)) => {
                        debug_log(|| format!("render skipped, the layer passes through: {message}"));
                        first_time(self.id, message)
                    }
                    Err(Failure::Error(message)) => {
                        debug_log(|| format!("render error: {message}"));
                        false
                    }
                    _ => false,
                };
                // Warnings that changed ask After Effects to draw the Effect Controls again.
                if slot(self.id).lock().map(|s| s.warnings != before).unwrap_or(false) {
                    out_data.set_out_flag(ae::OutFlags::RefreshUi, true);
                }
                let outcome = outcome(&result, first);
                if let Some(message) = &outcome.message {
                    set_message(&mut out_data, message, true);
                }
                if let Some(e) = outcome.error {
                    return Err(e);
                }
            }
            ae::Command::UserChangedParam { param_index } => {
                let key = plugin.params.type_at(param_index);
                debug_log(|| format!("changed {key:?}"));
                let before = self.doc.clone();
                // A saved project's rows are converted at its first change, keeping the user's own edit.
                params::convert_rows(&mut self.doc, plugin.params, Some(key));
                if key == P_OPEN_APP {
                    // The button hands the frame and the look to the app and waits for its answer; what stops it is said in a message, not raised as an error.
                    if let Err(message) = link::open_in_app(self.id, &mut self.doc, plugin.params, plugin.in_data) {
                        debug_log(|| format!("link: {message}"));
                        set_message(&mut plugin.out_data, &format!("Lensed: {message}"), false);
                    }
                } else {
                    params::changed(self.id, &mut self.doc, plugin.params, key)?;
                }
                // The rig state is not a parameter, so a change of it asks After Effects to render again.
                if self.doc != before {
                    debug_log(|| format!("rig state: {}", serde_json::to_string(&self.doc).unwrap_or_default()));
                    plugin.out_data.set_force_rerender();
                }
                // Another rig file drops the warning of a frame the last rig kept from drawing, and the Warnings rows show the new lens.
                if self.doc.rig != before.rig
                    && let Ok(mut s) = slot(self.id).lock()
                    && s.skipped
                {
                    s.warnings.clear();
                    s.skipped = false;
                }
                params::show_warnings(self.id, plugin.params, &self.doc);
            }
            _ => {}
        }
        Ok(())
    }
}

mod render;
