// Native render path of the Render dialog: what runRender in host/web/export/jobs.js does for one frame, on a session of engine/lensed-session, which packs the scene with lensed-pack and draws it on the lensed-gpu engine, and written in Rust.
// This file holds the app's rules for reading the page's scene (prepare, plate, and the emitter choice in render_frame) and hands the result to the session.
// The output is the browser path's: one multi layer EXR per frame (beauty as bare R, G, B plus the requested layers), an optional sRGB PNG preview, and the STMaps, with the same names and header attributes.
// Nothing here depends on Tauri, so the tests in app/src-tauri/tests drive it directly; native/mod.rs wraps it in commands and events.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use lensed_core::scene::normalize_scene;
use lensed_core::{Emitter, Rig};
use lensed_gpu::registry::{self, Role};
use lensed_gpu::{Gains, LayerRequest, PerGhost};
use lensed_pack::document::{depth_files, frame_path, scene_manual_emitters};
use lensed_pack::plate::{PlateOptions, flatten_depth_plate, read_depth_plate, read_plate};
use lensed_pack::{DepthPlateImage, PlateImage};
use lensed_pack::stmap::{CHROMATIC_LAMBDAS_NM, INVALID_UV, STMAP_EFL_LAMBDA_NM, STMAP_LAMBDA_NM, stmap_setup};
use lensed_session::Session;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::stmap;
use lensed_session::exr_out::{self, LayerFile, Meta, Upsample};
use lensed_session::output::{BlackLayers, FrameAttributes, frame_attributes, layer_stats, out_layers, rig_attributes, slug};

// Layer names of the chromatic STMaps, CHROMATIC_LAYERS in core/stmap.js.
const CHROMATIC_LAYERS: [&str; 3] = ["red", "green", "blue"];

// Page held plates kept at once (browser decoded plates sent by lensed_set_plate), most recent last.
const PAGE_PLATES: usize = 4;

// A failure of a native render: `code` is "error", "canceled", or "plateRefused"; a refused plate names the path its linear copy should be written to.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_path: Option<String>,
}

impl RenderError {
    // An error whose message is lensed_core::progress::CANCELED, a frame canceled by a later change, has the code "canceled".
    pub fn new(message: impl Into<String>) -> RenderError {
        let message = message.into();
        let code = if message == lensed_core::progress::CANCELED { "canceled" } else { "error" };
        RenderError { code, message, copy_path: None }
    }

    fn canceled() -> RenderError {
        RenderError { code: "canceled", message: "render canceled".into(), copy_path: None }
    }
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn err(e: impl std::fmt::Display) -> RenderError {
    RenderError::new(e.to_string())
}

// One progress report, with the fields runRender's onProgress receives.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: String,
    pub frame: Option<i64>,
    pub frame_count: usize,
    pub layer: usize,
    pub layer_count: usize,
    pub elapsed_ms: f64,
    pub eta_ms: Option<f64>,
    pub message: String,
}

// The Render dialog's options (runRender), plus the per frame fields host/web/io/native.js adds.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FrameOptions {
    pub output_dir: String,
    pub pattern: String,
    // "exr-half" or "exr-float"; half unless "exr-float".
    pub file_type: Option<String>,
    pub png: bool,
    // A flag per request key and perGhost: "all", a list of ghost ids, or empty.
    pub layers: Map<String, Value>,
    pub ghost_scale: Option<f64>,
    // Index of this frame in the run and the number of frames, for the progress fields.
    pub frame_index: usize,
    pub frame_count: usize,
    // Name of the loaded sequence, for the header.
    pub sequence_name: String,
    // Time since the run started and the mean time of the frames already written, from the page.
    pub run_elapsed_ms: f64,
    pub mean_frame_ms: Option<f64>,
    // Key of a plate the page sent with lensed_set_plate, used instead of the scene's inputs.
    pub page_plate: Option<String>,
    // A linear Rec. 709 EXR copy of the plate written by the sidecar, used instead of the scene's inputs.
    pub plate_path: Option<String>,
    // Also return the sum and peak of every layer at its own resolution.
    pub stats: bool,
}

// What one frame wrote.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameResult {
    pub path: String,
    pub png: Option<String>,
    pub frame: i64,
    pub width: u32,
    pub height: u32,
    pub layers: Vec<String>,
    pub empty_ghosts: Vec<String>,
    pub emitters: usize,
    pub bytes: u64,
    // Wall time of the whole call, and of packing, drawing with readback, and writing.
    pub ms: f64,
    pub pack_ms: f64,
    pub render_ms: f64,
    pub write_ms: f64,
    pub engine: String,
    pub plate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<Value>,
}

// Options of the STMap run (runRender's stmaps and outputDir).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StmapOptions {
    pub output_dir: String,
    pub mono: bool,
    pub chromatic: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StmapFile {
    pub path: String,
    pub width: usize,
    pub height: usize,
    pub invalid: usize,
}

// Joins an output folder and a file name with a forward slash, joinPath in host/web/export/exr.js.
fn join_path(dir: &str, name: &str) -> String {
    let d = dir.trim().replace('\\', "/");
    if d.is_empty() {
        name.to_string()
    } else if d.ends_with('/') {
        format!("{d}{name}")
    } else {
        format!("{d}/{name}")
    }
}

// The first %d, %Nd, or %0Nd of a pattern replaced by the frame number, zero padded to N only for %0Nd, as renderPath in host/web/export/jobs.js.
fn replace_percent(p: &str, n: &str) -> String {
    let b = p.as_bytes();
    for i in 0..b.len() {
        if b[i] != b'%' {
            continue;
        }
        let mut j = i + 1;
        let zero = j < b.len() && b[j] == b'0';
        if zero {
            j += 1;
        }
        let digits = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j < b.len() && b[j] == b'd' {
            let width = if zero && j > digits { p[digits..j].parse().unwrap_or(0) } else { 0 };
            return format!("{}{:0>width$}{}", &p[..i], n, &p[j + 1..]);
        }
    }
    p.to_string()
}

// The first run of # replaced by the frame number padded to its length.
fn replace_hashes(p: &str, n: &str) -> String {
    let Some(i) = p.find('#') else { return p.to_string() };
    let run = p[i..].chars().take_while(|&c| c == '#').count();
    format!("{}{:0>run$}{}", &p[..i], n, &p[i + run..])
}

// The path of one frame from an output pattern: {rig} becomes the rig name and %04d (or %d, or a run of #) the frame number, renderPath in host/web/export/jobs.js.
pub fn render_path(output_dir: &str, pattern: &str, rig_name: &str, frame: i64) -> String {
    let n = frame.to_string();
    let p = pattern.replace("{rig}", &slug(rig_name));
    join_path(output_dir, &replace_hashes(&replace_percent(&p, &n), &n))
}

// The request of the PNG preview's own read of a frame at `exposure` stops, or None when the beauty frame of the EXR scaled by 2^exposure is the preview.
// With the sensor response on and a nonzero exposure, the response reads the plate, primary, and ghost layers each at 2^exposure, the light the preview shows, and the beauty frame is the preview as it is.
fn preview_request(response_on: bool, exposure: f64, frame: Option<u32>) -> Option<LayerRequest> {
    if !response_on || exposure == 0.0 || !exposure.is_finite() {
        return None;
    }
    let e = 2f64.powf(exposure) as f32;
    Some(LayerRequest { beauty: true, frame, per_ghost: PerGhost::None, response_gains: Some(Gains { plate: e, primary: e, ghost: e }), ..Default::default() })
}

// An absolute path from a path the page gives: relative paths are taken from `base`, as serve.py resolve_path does, and . and .. are folded.
pub fn resolve(base: &Path, text: &str) -> PathBuf {
    let text = text.trim().trim_matches('"');
    let p = Path::new(text);
    let joined = if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// A path without the verbatim prefix canonicalize gives on Windows, so the paths shown to the user read as the sidecar's do.
fn plain(p: &Path) -> PathBuf {
    let text = p.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

// An emitter of the page's list (docs/ENGINE.md, Scene); the fields extraction adds are kept when they parse.
pub(crate) fn emitter_from(v: &Value) -> Result<Emitter, String> {
    let n = |k: &str| v.get(k).and_then(Value::as_f64);
    let triple = |k: &str| -> Option<[f64; 3]> {
        let a = v.get(k)?.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    let dir = triple("dir").ok_or("emitter: dir must be three numbers")?;
    let radiance = triple("radiance").ok_or("emitter: radiance must be three numbers")?;
    let pixel = v.get("pixel").and_then(Value::as_array).and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?]));
    let bbox = v.get("bbox").and_then(Value::as_array).and_then(|a| {
        let at = |i: usize| a.get(i).and_then(Value::as_f64).filter(|x| *x >= 0.0).map(|x| x.round() as usize);
        Some([at(0)?, at(1)?, at(2)?, at(3)?])
    });
    Ok(Emitter {
        dir,
        distance_mm: n("distanceMm").filter(|d| d.is_finite() && *d > 0.0),
        radiance,
        angular_radius: n("angularRadius").unwrap_or(0.0),
        pixel,
        pixel_count: n("pixelCount").filter(|x| *x >= 0.0).map(|x| x.round() as usize),
        bbox,
        in_frame: v.get("inFrame").and_then(Value::as_bool),
        edge: v.get("edge").and_then(Value::as_bool),
        hidden_fraction: n("hiddenFraction"),
        light_path: v.get("lightPath").and_then(Value::as_str).map(str::to_string),
        track_id: v.get("trackId").and_then(Value::as_u64),
        manual_index: v.get("manualIndex").and_then(Value::as_u64).map(|i| i as usize),
        flicker_gain: None,
        carried: v.get("carried").and_then(Value::as_bool).unwrap_or(false),
        spectrum: v
            .get("spectrum")
            .and_then(Value::as_str)
            .filter(|s| *s != "smooth" && lensed_core::spectra::SPECTRUM_PRESETS.contains(s))
            .map(str::to_string),
    })
}

// A scene document made ready for one frame.
struct Prepared {
    // The rig document as the page sent it, for the header.
    doc: Value,
    // The normalized scene.
    scene: Value,
    // The rig with the primary image and the ghosts on and the ghost scale applied, exportRig in host/web/export/jobs.js.
    rig: Rig,
    // The page's emitters, when it sent a list.
    list: Option<Vec<Emitter>>,
    // The frame number: the scene's frame, or 1 as the dialog numbers a single frame.
    number: i64,
}

fn rig_name(doc: &Value) -> String {
    doc.get("name").and_then(Value::as_str).unwrap_or("").to_string()
}

fn path_text(p: &Path) -> String {
    p.display().to_string()
}

// The native renderer of the app: one engine, created on the first render and reused, and the plates it has read.
pub struct Renderer {
    base: PathBuf,
    // The project folder and the folder relative output paths resolve against.
    folders: crate::Folders,
    // The scene of the Render dialog's frame, on the engine the viewport's session shares; it packs every frame from nothing.
    session: Session,
    info: String,
    // The last plate read from a file, with the key it was read under.
    plate: Option<(String, PlateImage)>,
    // Plates the page decoded itself, by key, oldest first.
    page_plates: Vec<(String, PlateImage)>,
    // The last depth plate read from a scene's inputs.depth.
    depth: DepthInput,
    // The interactive viewport's scene and view (native/viewport.rs), which shares this engine.
    pub viewport: super::viewport::Viewport,
}

// A depth plate read from the layer files of a scene's inputs.depth (docs/SCENE.md), kept while the files, their modification times, the read options, and the working space stay the same.
#[derive(Default)]
pub(crate) struct DepthInput {
    key: Option<String>,
    plate: Option<Arc<DepthPlateImage>>,
}

impl DepthInput {
    // The depth plate of inputs.depth `spec` at `frame`, its relative paths taken from `base`; `progress` hears of a read.
    pub(crate) fn read(&mut self, spec: &Value, base: &Path, frame: i64, working: lensed_core::WorkingSpace, progress: &mut dyn FnMut(&str)) -> Result<Arc<DepthPlateImage>, String> {
        let (files, options) = depth_files(spec, base, Some(frame)).map_err(|e| format!("inputs.depth: {e}"))?;
        let mut key = format!("{options:?}|{working:?}");
        for f in &files {
            let modified = std::fs::metadata(&f.path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
            key.push_str(&format!("|{}|{:?}|{:?}|{:?}|{modified:?}", f.path.display(), f.layer, f.depth_channel, f.depth));
        }
        if let (Some(k), Some(p)) = (&self.key, &self.plate)
            && *k == key
        {
            return Ok(p.clone());
        }
        progress(&format!("native: reading {} depth layers", files.len()));
        let plate = Arc::new(read_depth_plate(&files, &options, working).map_err(|e| e.to_string())?);
        self.key = Some(key);
        self.plate = Some(plate.clone());
        Ok(plate)
    }

    // Forgets the plate held.
    pub(crate) fn clear(&mut self) {
        self.key = None;
        self.plate = None;
    }
}

impl Renderer {
    // A renderer for the repository (or packaged resources) at `base`, which holds kernels/ and against which relative paths resolve.
    pub fn new(base: PathBuf) -> Renderer {
        let folders = crate::Folders::of_repo(&plain(&base));
        Renderer::with_folders(base, folders)
    }

    // A renderer for the resources at `base` that writes its frames, STMaps, and plate copies to `folders`.
    pub fn with_folders(base: PathBuf, folders: crate::Folders) -> Renderer {
        let base = plain(&base);
        let mut session = Session::deferred(Some(base.join("kernels")), false);
        session.set_pack_cache(false);
        // Texture paths of a rig resolve against the folder the page's files are served from, as the page fetches them.
        session.set_texture_root(Some(base.clone()));
        let viewport = super::viewport::Viewport::sharing(&session);
        Renderer { base, folders, session, info: String::new(), plate: None, page_plates: Vec::new(), depth: DepthInput::default(), viewport }
    }

    // The adapter, backend, and layer format of the engine, or "" before the first render.
    pub fn info(&self) -> &str {
        &self.info
    }

    // What the engine holds on the GPU and what the memory model predicts for its scene, None before the engine is made.
    pub fn engine_memory(&self) -> Option<lensed_session::MemoryReport> {
        self.session.memory()
    }

    // The times each stage of the engine was encoded since it was made.
    pub fn stage_runs(&self) -> Vec<(&'static str, u64)> {
        self.session.stage_runs()
    }

    // Sets the GPU memory budget's setting of the engine (lensed_gpu::budget).
    pub fn set_budget(&mut self, setting: lensed_session::BudgetSetting) {
        self.session.set_budget(setting);
    }

    // Releases what the engine does not need while the app is idle (lensed_gpu::Trim, docs/APP.md, Idle trim); the next frame makes again what it uses.
    pub fn trim(&mut self, level: lensed_session::Trim) {
        self.session.trim(level);
    }

    // Drops the engine, after a failure that may have left it in a bad state; the next render creates a new one.
    pub fn reset(&mut self) {
        self.session.drop_engine();
        self.viewport.engine_replaced();
        self.info.clear();
    }

    // Keeps a plate the page decoded itself (linear RGB in the working space, rows top first) under `key`.
    pub fn set_page_plate(&mut self, key: String, image: PlateImage) {
        self.page_plates.retain(|(k, _)| *k != key);
        self.page_plates.push((key, image));
        while self.page_plates.len() > PAGE_PLATES {
            self.page_plates.remove(0);
        }
    }

    // Makes the engine when there is none, reporting that it starts.
    pub(crate) fn start_engine(&mut self, progress: &mut dyn FnMut(&str)) -> Result<(), RenderError> {
        if !self.session.has_engine() {
            progress("native: starting the engine");
            self.session.engine_stats().map_err(err)?;
            self.info = self.session.info().to_string_lossy().into_owned();
        }
        Ok(())
    }

    // Reads the scene document the page sent: a core/scene.js scene with the rig inline (or {path}), the inputs by path, emitters, and frame.
    // emitters.list, when present, is the page's emitter list for this frame (docs/ENGINE.md, Scene) and is drawn as given; otherwise the scene's emitters apply, as lensed render reads them.
    fn prepare(&self, scene: &Value, ghost_scale: Option<f64>) -> Result<Prepared, RenderError> {
        let mut s = scene.clone();
        if !s.is_object() {
            return Err(RenderError::new("scene: must be an object"));
        }
        let list = match s.get_mut("emitters").and_then(|e| e.as_object_mut()).and_then(|e| e.remove("list")) {
            Some(Value::Array(a)) => Some(a.iter().map(emitter_from).collect::<Result<Vec<_>, _>>().map_err(RenderError::new)?),
            Some(Value::Null) | None => None,
            Some(_) => return Err(RenderError::new("scene: emitters.list must be an array")),
        };
        if let Some(p) = s["rig"].get("path").and_then(Value::as_str) {
            let path = resolve(&self.base, p);
            let text = std::fs::read_to_string(&path).map_err(|e| RenderError::new(format!("rig {}: {e}", path.display())))?;
            s["rig"] = serde_json::from_str(&text).map_err(|e| RenderError::new(format!("rig {}: invalid JSON: {e}", path.display())))?;
        }
        let doc = s["rig"].clone();
        // The rig of the frame: the animated values of the frame number (docs/schema/animation.md) written into the document before it is normalized.
        if s["rig"].is_object() {
            let frame = s["frame"].as_f64().map_or(1.0, f64::round);
            s["rig"] = lensed_core::animation::document_at(&s["rig"], frame, &serde_json::Map::new()).map_err(err)?;
        }
        let norm = normalize_scene(&s).map_err(err)?;
        let mut rig = Rig::from_value(&norm["rig"]).map_err(err)?;
        rig.render.primary = true;
        rig.render.ghosts = true;
        if let Some(g) = ghost_scale.filter(|g| g.is_finite()) {
            rig.render.ghost_scale = g;
        }
        let rig = rig.normalize().map_err(err)?;
        let number = norm["frame"].as_f64().map_or(1, |f| f.round() as i64);
        Ok(Prepared { doc, scene: norm, rig, list, number })
    }

    // The plate of a frame: a page held plate, the sidecar's linear copy, or the scene's inputs read natively; None without one.
    // A file the native reader refuses comes back as a plateRefused error naming where the sidecar's linear copy goes.
    fn plate(&mut self, p: &Prepared, o: &FrameOptions, progress: &mut dyn FnMut(&str)) -> Result<Option<(PlateImage, String)>, RenderError> {
        if let Some(key) = &o.page_plate {
            let found = self.page_plates.iter().find(|(k, _)| k == key).map(|(_, img)| img.clone());
            return match found {
                Some(img) => Ok(Some((img, format!("{key} (decoded by the page)")))),
                None => Err(RenderError::new(format!("the page plate {key} was not sent; call lensed_set_plate first"))),
            };
        }
        let inputs = &p.scene["inputs"];
        let (path, colorspace, layer) = if let Some(copy) = &o.plate_path {
            (resolve(&self.base, copy), Some("linear_rec709".to_string()), None)
        } else if let Some(plate) = inputs.get("plate") {
            let text = plate["path"].as_str().unwrap_or_default();
            (resolve(&self.base, text), plate["colorspace"].as_str().map(String::from), plate["layer"].as_str().map(String::from))
        } else if let Some(seq) = inputs.get("sequence") {
            let pattern = seq["pattern"].as_str().unwrap_or_default();
            (resolve(&self.base, &frame_path(pattern, p.number)), seq["colorspace"].as_str().map(String::from), seq["layer"].as_str().map(String::from))
        } else {
            return Ok(None);
        };
        let working = p.rig.working_space();
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
        let key = format!("{}|{colorspace:?}|{layer:?}|{working:?}|{modified:?}", path.display());
        if let Some((k, img)) = &self.plate
            && *k == key
        {
            return Ok(Some((img.clone(), path_text(&path))));
        }
        progress(&format!("native: reading the plate {}", path.display()));
        let options = PlateOptions { layer, colorspace };
        match read_plate(&path, &options, working) {
            Ok(file) => {
                self.plate = Some((key, file.image.clone()));
                Ok(Some((file.image, path_text(&path))))
            }
            Err(e) if o.plate_path.is_none() => {
                let stem = path.file_stem().map_or_else(|| "plate".into(), |s| s.to_string_lossy().into_owned());
                let copy = self.folders.project.join("plates").join(format!("{stem}.linear.exr"));
                Err(RenderError { code: "plateRefused", message: e.to_string(), copy_path: Some(path_text(&copy)) })
            }
            Err(e) => Err(err(e)),
        }
    }

    // Renders one frame of the page's scene and writes its EXR (and PNG preview), as one iteration of runRender's frame loop.
    // `canceled` is polled between the steps; `progress` receives every report.
    pub fn render_frame(
        &mut self,
        scene: &Value,
        o: &FrameOptions,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<FrameResult, RenderError> {
        let t0 = Instant::now();
        let frame_count = o.frame_count.max(1);
        let p = self.prepare(scene, o.ghost_scale)?;
        let number = p.number;
        let label = format!("frame {number} ({} of {frame_count})", o.frame_index + 1);
        let eta = o.mean_frame_ms.map(|m| m * (frame_count - o.frame_index.min(frame_count)) as f64);
        let mut report = |stage: &str, layer: usize, layer_count: usize, message: String| {
            progress(Progress {
                stage: stage.into(),
                frame: Some(number),
                frame_count,
                layer,
                layer_count,
                elapsed_ms: o.run_elapsed_ms + t0.elapsed().as_secs_f64() * 1e3,
                eta_ms: eta,
                message,
            })
        };
        if canceled() {
            return Err(RenderError::canceled());
        }

        let mut notes: Vec<String> = Vec::new();
        let plate = self.plate(&p, o, &mut |m: &str| notes.push(m.to_string()))?;
        for m in notes.drain(..) {
            report("render", 0, 0, m);
        }
        // The frame's scene goes into the session: the rig, the plate, the emitters, the frame number, and the source recorded in the packed scene.
        // The layered plate of the depth of field stage; without a plate, its layers composited front over back stand in for one.
        let depth = match p.scene["inputs"].get("depth") {
            Some(spec) => {
                let mut notes: Vec<String> = Vec::new();
                let d = self.depth.read(spec, &self.base, p.number, p.rig.working_space(), &mut |m: &str| notes.push(m.to_string())).map_err(RenderError::new)?;
                for m in notes.drain(..) {
                    report("render", 0, 0, m);
                }
                Some(d)
            }
            None => None,
        };
        let (plate, plate_text) = match (plate, &depth) {
            (Some((img, text)), _) => (Some(img), Some(text)),
            (None, Some(d)) => (Some(flatten_depth_plate(d)), Some(format!("{} depth layers", d.layers))),
            (None, None) => (None, None),
        };
        let has_plate = plate.is_some();
        self.session.set_rig(p.rig.clone());
        self.session.set_plate_image(plate);
        self.session.set_shared_depth_plate(depth);
        let em = &p.scene["emitters"];
        let extracted = em["mode"].as_str() == Some("extracted");
        match &p.list {
            Some(list) => self.session.set_emitters(list.clone()),
            None if em["enabled"].as_bool() == Some(false) => self.session.set_emitters(Vec::new()),
            // Without the page's list the scene's emitters follow lensed render (lensed_pack::document::scene_input): the plate's sources when emitters.plate is on or emitters.mode is "extracted", then the manual sources that are on unless emitters.mode is "extracted".
            None => {
                if extracted && !has_plate {
                    return Err(RenderError::new("emitters.mode \"extracted\" needs a plate in inputs"));
                }
                let mut list = Vec::new();
                if extracted || em["plate"].as_bool() == Some(true) {
                    if p.rig.sources.mode != "luminance" {
                        return Err(RenderError::new(format!(
                            "sources.mode \"{}\" needs the sidecar; send the page's emitters in emitters.list",
                            p.rig.sources.mode
                        )));
                    }
                    if has_plate {
                        self.session.extract_emitters(-1.0, false).map_err(err)?;
                        list = self.session.emitters().to_vec();
                    }
                }
                if !extracted {
                    list.extend(scene_manual_emitters(em, &p.rig));
                }
                self.session.set_emitters(list);
            }
        }
        // The rig is set normalized, with its animated values written in by prepare, so the frame animates nothing here and cannot fail.
        let _ = self.session.set_frame(number.max(0) as u32);
        self.session.set_source(json!({ "scene": p.scene["name"], "generator": "Lensed app" }));
        let emitter_count = self.session.emitters().len();
        report("render", 0, 0, format!("native: {label}: packing {emitter_count} emitters"));
        let tp = Instant::now();
        let packed = self.session.pack().map_err(err)?;
        let pack_ms = tp.elapsed().as_secs_f64() * 1e3;
        if canceled() {
            return Err(RenderError::canceled());
        }

        // The frame replaces the viewport's scene on the shared engine, so the viewport packs its own again on its next frame.
        self.viewport.scene_replaced();
        let mut notes: Vec<String> = Vec::new();
        self.start_engine(&mut |m: &str| notes.push(m.to_string()))?;
        for m in notes.drain(..) {
            report("render", 0, 0, m);
        }
        let half = o.file_type.as_deref() != Some("exr-float");
        let mut request = LayerRequest { beauty: true, half, frame: Some(number.max(0) as u32), ..Default::default() };
        let mut keys: Vec<&str> = Vec::new();
        for l in registry::exr_layers() {
            if l.role != Role::Ghost && !keys.contains(&l.request) {
                keys.push(l.request);
            }
        }
        let truthy = |v: &Value| match v {
            Value::Bool(b) => *b,
            Value::Null => false,
            Value::Number(n) => n.as_f64() != Some(0.0),
            Value::String(s) => !s.is_empty(),
            _ => true,
        };
        for k in keys {
            if o.layers.get(k).is_some_and(truthy) {
                request.flags.push(k.to_string());
            }
        }
        request.per_ghost = match o.layers.get("perGhost") {
            Some(Value::String(s)) if s == "all" => PerGhost::All,
            Some(Value::Array(ids)) if !ids.is_empty() => PerGhost::Ids(ids.iter().filter_map(|v| v.as_str().map(String::from)).collect()),
            _ => PerGhost::None,
        };
        report("render", 0, 0, format!("native: {label}: rendering {emitter_count} emitters"));
        let tr = Instant::now();
        // The engine asks `canceled` between its units of GPU work, so a long depth of field frame stops at the next one.
        // The PNG preview of a frame with the sensor response on reads the response of the light at the preview's exposure in a second read.
        let preview_request = if o.png { preview_request(lensed_pack::pack::response_active(&p.rig), p.rig.render.exposure, request.frame) } else { None };
        let sets = lensed_core::progress::with_cancel_check(canceled, || -> Result<_, RenderError> {
            self.session.set_scene(packed).map_err(err)?;
            let set = self.session.read_layers(&request).map_err(err)?;
            let preview = match &preview_request {
                Some(r) => Some(self.session.read_layers(r).map_err(err)?),
                None => None,
            };
            Ok((set, preview))
        });
        let (set, preview_set) = match sets {
            Err(e) if e.code == "canceled" || canceled() => return Err(RenderError::canceled()),
            other => other?,
        };
        let render_ms = tr.elapsed().as_secs_f64() * 1e3;
        // The session holds the plate and the emitters only while the frame is packed and drawn.
        self.session.set_plate_image(None);
        self.session.set_shared_depth_plate(None);
        self.session.set_emitters(Vec::new());
        if canceled() {
            return Err(RenderError::canceled());
        }

        let tw = Instant::now();
        let (w, h) = (set.width as usize, set.height as usize);
        // Every requested layer is written, a black one as zeros, with the attributes of runRender (lensed_session::output).
        let layers = out_layers(&set, BlackLayers::Zeros);
        let empty_ghosts: Vec<String> = set.layers.iter().filter(|l| l.key == "ghost" && (l.empty || l.data.is_none())).filter_map(|l| l.id.clone()).collect();
        let names: Vec<String> = layers.iter().map(|l| l.name.clone()).collect();
        let attributes = FrameAttributes {
            rig: &p.doc,
            frame: number,
            sequence_name: &o.sequence_name,
            emitters: emitter_count,
            ghost_scale: p.rig.render.ghost_scale,
            engine: &self.info,
        };
        let metadata = frame_attributes(&attributes, &set);
        let path = resolve(&self.folders.output_root, &render_path(&o.output_dir, &o.pattern, &rig_name(&p.doc), number));
        report("write", 0, layers.len(), format!("native: {label}: writing {} ({} layers)", path.display(), layers.len()));
        let bytes = exr_out::write_layers(&path, w, h, &layers, &LayerFile { half, upsample: Upsample::Lit }, &metadata).map_err(RenderError::new)?;
        let mut png = None;
        if o.png {
            let png_path = path.with_extension("png");
            // The preview's own read is already at the exposure; the EXR's beauty frame is at unit gains and is scaled by it.
            let preview_out = preview_set.as_ref().map(|s| out_layers(s, BlackLayers::Zeros));
            let (preview_layers, preview_exposure) = match &preview_out {
                Some(l) => (l, 0.0),
                None => (&layers, p.rig.render.exposure),
            };
            let beauty = preview_layers.iter().find(|l| l.name.is_empty()).ok_or_else(|| RenderError::new("png needs the beauty frame"))?;
            let rgb = beauty.data.as_ref().map(|d| exr_out::upsample(d, beauty.width, beauty.height, w, h)).unwrap_or_else(|| vec![0.0; w * h * 3]);
            exr_out::write_preview(&png_path, &rgb, w, h, preview_exposure).map_err(RenderError::new)?;
            png = Some(path_text(&png_path));
        }
        let write_ms = tw.elapsed().as_secs_f64() * 1e3;
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        report("frame", layers.len(), layers.len(), format!("native: {label} done in {:.2} s", ms / 1e3));
        Ok(FrameResult {
            path: path_text(&path),
            png,
            frame: number,
            width: set.width,
            height: set.height,
            layers: names,
            empty_ghosts,
            emitters: emitter_count,
            bytes,
            ms,
            pack_ms,
            render_ms,
            write_ms,
            engine: self.info.clone(),
            plate: plate_text,
            stats: o.stats.then(|| layer_stats(&set, None)),
        })
    }

    // Writes the distort and undistort STMaps of the scene's rig, mono and chromatic as asked, as exportStmaps in host/web/export/jobs.js; returns the files in the order written.
    pub fn render_stmaps(
        &mut self,
        scene: &Value,
        o: &StmapOptions,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Vec<StmapFile>, RenderError> {
        let t0 = Instant::now();
        let p = self.prepare(scene, None)?;
        let rig = Rig::from_value(&p.scene["rig"]).map_err(err)?;
        let setup = stmap_setup(&rig).map_err(err)?;
        let stem = slug(&rig_name(&p.doc));
        let mut report = |message: String| {
            progress(Progress {
                stage: "stmap".into(),
                frame: None,
                frame_count: 0,
                layer: 0,
                layer_count: 0,
                elapsed_ms: t0.elapsed().as_secs_f64() * 1e3,
                eta_ms: None,
                message,
            })
        };
        let mut notes: Vec<String> = Vec::new();
        self.start_engine(&mut |m: &str| notes.push(m.to_string()))?;
        for m in notes.drain(..) {
            report(m);
        }
        let base = &self.folders.output_root;
        // The maps are drawn on the engine's device; the inner result carries the run's own errors through the session's call.
        self.session.with_engine(|engine| Ok(Self::stmap_files(engine, base, &p, &rig, setup.efl, &stem, o, canceled, &mut report))).map_err(err)?
    }

    // Draws and writes the STMaps of render_stmaps on the engine's device.
    #[allow(clippy::too_many_arguments)]
    fn stmap_files(
        engine: &lensed_gpu::Engine,
        base: &Path,
        p: &Prepared,
        rig: &Rig,
        efl: f64,
        stem: &str,
        o: &StmapOptions,
        canceled: &dyn Fn() -> bool,
        report: &mut dyn FnMut(String),
    ) -> Result<Vec<StmapFile>, RenderError> {
        let generator = stmap::Generator::new(engine.gpu(), engine.kernels_dir()).map_err(RenderError::new)?;
        let mut files = Vec::new();
        for chromatic in [false, true] {
            if !(if chromatic { o.chromatic } else { o.mono }) {
                continue;
            }
            let lambdas: Vec<f64> = if chromatic { CHROMATIC_LAMBDAS_NM.to_vec() } else { vec![STMAP_LAMBDA_NM] };
            let prefix = if chromatic { "stmap_chromatic" } else { "stmap" };
            for (k, kind) in ["distort", "undistort"].iter().enumerate() {
                let mut maps = Vec::new();
                for &lambda in &lambdas {
                    if canceled() {
                        return Err(RenderError::canceled());
                    }
                    report(format!("native: STMap {kind} at {lambda} nm ({} of {})", maps.len() + 1 + k * lambdas.len(), lambdas.len() * 2));
                    maps.push(generator.run(engine.gpu(), rig, k == 1, lambda).map_err(RenderError::new)?);
                }
                let (width, height) = (maps[0].width, maps[0].height);
                let named: Vec<(&str, &[f32])> =
                    maps.iter().enumerate().map(|(i, m)| (if chromatic { CHROMATIC_LAYERS[i] } else { "" }, m.data.as_slice())).collect();
                let mut metadata = rig_attributes(&p.doc);
                metadata.extend([
                    ("lensed:stmap".to_string(), Meta::text(*kind)),
                    ("lensed:stmapWavelengths".to_string(), Meta::text(lambdas.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(","))),
                    ("lensed:stmapEfl".to_string(), Meta::number(efl)),
                    ("lensed:stmapEflWavelength".to_string(), Meta::number(STMAP_EFL_LAMBDA_NM)),
                    (
                        "lensed:stmapConvention".to_string(),
                        Meta::text(format!("R = u, G = v, B = 0; u = 0 left, 1 right; v = 0 bottom, 1 top (Nuke); invalid pixels hold {INVALID_UV}")),
                    ),
                ]);
                let path = resolve(base, &join_path(&o.output_dir, &format!("{stem}_{prefix}_{kind}.exr")));
                report(format!("native: writing {}", path.display()));
                exr_out::write_float(&path, width, height, &named, &metadata).map_err(RenderError::new)?;
                files.push(StmapFile { path: path_text(&path), width, height, invalid: maps.iter().map(|m| m.invalid).sum() });
            }
        }
        Ok(files)
    }
}

// Linear RGB of a page plate from little endian float32 bytes, width * height * 3 values.
pub fn plate_from_bytes(width: u32, height: u32, bytes: &[u8]) -> Result<PlateImage, String> {
    let n = width as usize * height as usize * 3;
    if width == 0 || height == 0 || bytes.len() != n * 4 {
        return Err(format!("plate: {} bytes for {width} by {height} RGB float32, expected {}", bytes.len(), n * 4));
    }
    let data: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    if data.iter().any(|v| !v.is_finite()) {
        return Err("plate: holds a value that is not finite".into());
    }
    Ok(PlateImage { width, height, data })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_preview_reads_the_response_at_its_exposure() {
        use super::preview_request;
        for exposure in [-4.0, -1.5, 2.0, 4.0] {
            let r = preview_request(true, exposure, Some(7)).expect("a preview read");
            let e = 2f64.powf(exposure) as f32;
            let g = r.response_gains.expect("response gains");
            assert_eq!((g.plate, g.primary, g.ghost), (e, e, e), "exposure {exposure}");
            assert!(r.beauty && r.flags.is_empty() && matches!(r.per_ghost, lensed_gpu::PerGhost::None) && !r.half);
            assert_eq!(r.frame, Some(7));
        }
        assert!(preview_request(true, 0.0, None).is_none());
        assert!(preview_request(false, 2.0, None).is_none());
        assert!(preview_request(true, f64::NAN, None).is_none());
    }

    use super::*;

    #[test]
    fn render_paths_follow_the_browser_rules() {
        assert_eq!(render_path("out/", "{rig}.%04d.exr", "Double Gauss 50mm", 3), "out/Double_Gauss_50mm.0003.exr");
        assert_eq!(render_path("out", "a.%d.exr", "r", 12), "out/a.12.exr");
        assert_eq!(render_path("C:\\x", "b.####.exr", "", 7), "C:/x/b.0007.exr");
        assert_eq!(render_path("", "{rig}.exr", "", 1), "rig.exr");
        assert_eq!(render_path("o", "c.%4d.exr", "r", 5), "o/c.5.exr");
    }

    #[test]
    #[cfg(windows)]
    fn paths_resolve_against_the_base() {
        let base = Path::new("C:\\repo");
        assert_eq!(resolve(base, "out/./a/../b.exr"), PathBuf::from("C:\\repo\\out\\b.exr"));
        assert_eq!(resolve(base, "D:/shots/c.exr"), PathBuf::from("D:\\shots\\c.exr"));
    }

    #[test]
    #[cfg(unix)]
    fn paths_resolve_against_the_base() {
        let base = Path::new("/repo");
        assert_eq!(resolve(base, "out/./a/../b.exr"), PathBuf::from("/repo/out/b.exr"));
        assert_eq!(resolve(base, "/shots/c.exr"), PathBuf::from("/shots/c.exr"));
    }

    #[test]
    fn verbatim_prefixes_are_removed() {
        assert_eq!(plain(Path::new(r"\\?\D:\repo")), PathBuf::from(r"D:\repo"));
        assert_eq!(plain(Path::new(r"\\?\UNC\server\share")), PathBuf::from(r"\\server\share"));
    }
}
