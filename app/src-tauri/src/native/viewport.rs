// The interactive viewport on the native engine (docs/APP.md, Native viewport): the page sends scene changes and view changes separately, and each frame comes back display encoded at the viewport's display size.
// The scene (rig, emitters, plate, frame) is held by a session of engine/lensed-session on the engine the Render dialog's session shares, and packed by it with lensed_pack::pack_incremental when one of its parts changed, which rebuilds only the parts of the packed scene whose inputs changed; a view change (exposure, layer gains, isolate, display size) draws the packed scene again.
// A display frame is Engine::display: the layers composited at the view exposure through fsDisplay of kernels/composite.wgsl into RGBA8 at the display size on the GPU, the frame the browser engine draws to its canvas, and only those bytes are read back.
// Draft quality is the page's: it sends the full rig and the settings of its Draft panel (host/web/gpu/draft.js) as a scene change, and the session drafts the rig with lensed_pack::draft::drafted as the browser engine's packer does; view.draft only labels the frame.
// Nothing here depends on Tauri, so the tests in app/src-tauri/tests drive it directly; native/mod.rs wraps it in commands, and native/frame_server.rs serves its frames.

use std::time::Instant;

use lensed_core::Rig;
use lensed_core::scene::normalize_scene;
use lensed_gpu::{Image, LayerGains, View};
use lensed_pack::PlateImage;
use lensed_pack::draft::DraftSettings;
use lensed_session::Session;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::render::{RenderError, Renderer, emitter_from};

// Bytes of the header in front of the pixels of a display frame (see ViewFrame::to_bytes).
pub const FRAME_HEADER_BYTES: usize = 32;

// Magic number of a display frame, "VGF1" little endian.
const FRAME_MAGIC: u32 = u32::from_le_bytes(*b"VGF1");

// Smallest render.ghostScale, the lower bound of the rig schema (docs/schema/render.md).

// View gains as the page's layer panel sends them (renderGains in host/web/panes/layers.js).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewGains {
    pub primary: f32,
    pub ghost: f32,
    pub plate: PlateGain,
}

impl Default for ViewGains {
    fn default() -> Self {
        ViewGains { primary: 1.0, ghost: 1.0, plate: PlateGain::default() }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlateGain {
    pub on: bool,
    pub gain: f32,
}

impl Default for PlateGain {
    fn default() -> Self {
        PlateGain { on: true, gain: 1.0 }
    }
}

// One view of the viewport: exposure in stops (render.exposure of the page's rig), the layer gains, an isolated ghost, the display size in pixels, whether the frame is drawn at draft quality, and the view transform.
// The page sets draft from its Draft panel (host/web/gpu/draft.js): in the interactive mode, its default, while the rig or the emitters keep changing.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewRequest {
    pub exposure: f64,
    pub layer_gains: ViewGains,
    pub isolate: Option<String>,
    pub width: u32,
    pub height: u32,
    pub draft: bool,
    // The view transform, "rolloff" or "clip"; anything else clips.
    pub display: String,
}

impl ViewRequest {
    fn engine_view(&self) -> View {
        let g = &self.layer_gains;
        View {
            exposure: Some(self.exposure),
            layer_gains: LayerGains { primary: g.primary, ghost: g.ghost, plate_on: g.plate.on, plate_gain: g.plate.gain },
            isolate: self.isolate.clone().filter(|s| !s.is_empty()),
            radiance_cap: true,
            rolloff: self.display == "rolloff",
        }
    }
}

// A scene change from the page: fields left out keep their value.
// rig is the rig the viewport draws (the layer panel's applyToRig of the page's rig), emitters the page's emitter list (docs/ENGINE.md, Scene), and frame the noise and grain frame number.
// draft is the draft settings of the page's Draft panel, null for full quality; left out, the quality stays.
// version, when given, counts the page's scene changes within its session (one page load); a part is applied only when its version is newer than that of the part's last change, so two frame requests served out of order leave the newest value of each part.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ScenePatch {
    pub rig: Option<Value>,
    pub emitters: Option<Vec<Value>>,
    pub frame: Option<f64>,
    #[serde(deserialize_with = "present")]
    pub draft: Option<Value>,
    pub version: Option<u64>,
    pub session: Option<String>,
}

// A field that is given, null included, as Some; a field left out is None through serde's default.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

// One display frame: RGBA8 rows top first at width by height, with the times of its steps.
#[derive(Clone, Debug)]
pub struct ViewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub packed: bool,
    pub draft: bool,
    pub pack_ms: f32,
    pub render_ms: f32,
    pub upload_ms: f32,
    pub total_ms: f32,
}

impl ViewFrame {
    // The frame as the page reads it: a 32 byte header (magic "VGF1", width, height, a flag word with bit 0 set when the scene was packed for this frame and bit 1 set for a draft frame, then the pack, draw and read back, upload, and total milliseconds as float32), all little endian, followed by the RGBA8 pixels.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FRAME_HEADER_BYTES + self.rgba.len());
        out.extend_from_slice(&self.header());
        out.extend_from_slice(&self.rgba);
        out
    }

    // The 32 byte header of to_bytes.
    pub fn header(&self) -> [u8; FRAME_HEADER_BYTES] {
        let mut out = [0u8; FRAME_HEADER_BYTES];
        let flags = self.packed as u32 | (self.draft as u32) << 1;
        let words =
            [FRAME_MAGIC, self.width, self.height, flags, self.pack_ms.to_bits(), self.render_ms.to_bits(), self.upload_ms.to_bits(), self.total_ms.to_bits()];
        for (k, w) in words.iter().enumerate() {
            out[k * 4..k * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

// What a viewport readback measured: the sum and peak over the R, G, and B values of the linear composite at the sensor resolution.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewReadback {
    pub width: u32,
    pub height: u32,
    pub sum: f64,
    pub peak: f64,
    pub exposure: f64,
    pub ms: f64,
}

// The viewport's scene and what the engine holds of it.
pub struct Viewport {
    // The rig, the emitters, the plate, the frame, and the parts of the last packed scene, which the session keeps between packs.
    scene: Session,
    // True when the engine does not hold the packed scene of the session's inputs.
    dirty: bool,
    // Draft quality of the scene the engine holds, None when it holds none of the viewport's.
    // Counts the scenes set on the engine, so a readback knows whether the scene changed since the last one.
    generation: u64,
    // The last peak readout: the scene generation, the view, the exposure, and what it measured.
    last_readback: Option<(u64, ViewRequest, f64, ViewReadback)>,
    // The page session of the versions, and the version of the last change of the rig, the emitters, the frame, and the draft settings.
    session: Option<String>,
    versions: [u64; 4],
    // The scene's inputs.depth with absolute paths (docs/SCENE.md), read at the viewport's frame into the session's depth plate.
    depth_spec: Option<serde_json::Value>,
    depth: super::render::DepthInput,
    // The frame and working space of the last depth read that failed, which a scene change does not read again.
    depth_failed: Option<(u32, lensed_core::WorkingSpace)>,
}

// The start of the message of a depth layers read that failed, which the page (host/web/panes/viewport.js depthReadError) tells from an engine failure.
pub const DEPTH_ERROR: &str = "viewport depth layers: ";

impl Default for Viewport {
    // A viewport on an engine of its own, which is made when a frame is first drawn.
    fn default() -> Viewport {
        Viewport::on(Session::deferred(None, false))
    }
}

impl Viewport {
    // A viewport on the engine of `session`.
    pub(crate) fn sharing(session: &Session) -> Viewport {
        Viewport::on(session.sharing())
    }

    fn on(mut scene: Session) -> Viewport {
        scene.set_source(json!({ "generator": "lensed viewport" }));
        Viewport { scene, dirty: false, generation: 0, last_readback: None, session: None, versions: [0; 4], depth_spec: None, depth: Default::default(), depth_failed: None }
    }

    // The engine drew another scene (a Render dialog frame), so the next frame sets the viewport's scene again; the packing cache still holds its parts.
    pub fn scene_replaced(&mut self) {
        self.dirty = true;
    }

    // The engine was dropped, so the next frame sets the scene on the new one.
    pub fn engine_replaced(&mut self) {
        self.dirty = true;
    }

    // Applies a scene change: the rig is normalized here (lensed_core normalize_scene), and the emitters are parsed as the Render path parses them.
    // A depth layers read that fails (read_depth) returns its error after the whole change is applied, and the next frame draws without the layers.
    pub fn set_scene(&mut self, patch: &ScenePatch) -> Result<(), RenderError> {
        if patch.session.is_some() && patch.session != self.session {
            self.session = patch.session.clone();
            self.versions = [0; 4];
        }
        // True when part k of this patch is newer than the part's last change, and records it.
        let mut newer = |k: usize| match patch.version {
            None => true,
            Some(v) if v > self.versions[k] => {
                self.versions[k] = v;
                true
            }
            Some(_) => false,
        };
        let (rig, emitters, frame) = (patch.rig.is_some() && newer(0), patch.emitters.is_some() && newer(1), patch.frame.is_some() && newer(2));
        let draft = patch.draft.is_some() && newer(3);
        let mut reread = false;
        if let (true, Some(settings)) = (draft, &patch.draft) {
            let settings = (!settings.is_null()).then(|| DraftSettings::from_value(settings));
            if self.scene.set_draft(settings) {
                self.dirty = true;
            }
        }
        if let (true, Some(doc)) = (rig, &patch.rig) {
            let scene = json!({ "lensed": 1, "kind": "scene", "rig": doc });
            let norm = normalize_scene(&scene).map_err(|e| RenderError::new(format!("viewport rig: {e}")))?;
            let rig = Rig::from_value(&norm["rig"]).and_then(|r| r.normalize()).map_err(|e| RenderError::new(format!("viewport rig: {e}")))?;
            self.scene.set_rig(rig);
            self.dirty = true;
            reread = true;
        }
        if let (true, Some(list)) = (emitters, &patch.emitters) {
            self.scene.set_emitters(list.iter().map(emitter_from).collect::<Result<Vec<_>, _>>().map_err(|e| RenderError::new(format!("viewport {e}")))?);
            self.dirty = true;
        }
        if let (true, Some(f)) = (frame, patch.frame.filter(|f| f.is_finite())) {
            let f = f.round().max(0.0) as u32;
            if f != self.scene.frame() {
                // The page sends the rig of its current frame normalized, so the frame animates nothing here and cannot fail.
                let _ = self.scene.set_frame(f);
                self.dirty = true;
                reread = true;
            }
        }
        if reread {
            self.read_depth()?;
        }
        Ok(())
    }

    // Sets or clears the depth layers: a scene's inputs.depth with absolute paths, read now at the viewport's frame and again whenever the frame or the rig changes.
    // A read that fails is returned and leaves the viewport without depth layers, as with none set.
    pub fn set_depth(&mut self, spec: Option<serde_json::Value>) -> Result<(), RenderError> {
        self.depth_spec = spec;
        self.depth_failed = None;
        if self.depth_spec.is_none() {
            self.depth.clear();
        }
        self.read_depth()
    }

    // Reads the depth layers of the frame into the session; a read that finds the same files changed nothing keeps the plate held.
    // A read that fails clears the plate, so the frames draw without the layers, and its error starts with DEPTH_ERROR.
    // The frame and working space of a failed read are not read again until set_depth is called or either changes, so the error fails one frame only.
    fn read_depth(&mut self) -> Result<(), RenderError> {
        let Some(spec) = &self.depth_spec else {
            if self.scene.depth_plate().is_some() {
                self.scene.set_depth_plate(None);
                self.dirty = true;
            }
            return Ok(());
        };
        if self.scene.rig().is_none() {
            return Ok(());
        }
        let working = self.scene.working_space();
        let tried = (self.scene.frame(), working);
        if self.depth_failed == Some(tried) {
            return Ok(());
        }
        // A read of new files is reported as the loading phase of the frame drawn now.
        let progress = self.scene.progress();
        let read = self.depth.read(spec, std::path::Path::new(""), i64::from(self.scene.frame()), working, &mut |_| progress.phase(lensed_core::progress::LOADING, "depth"));
        let plate = match read {
            Ok(plate) => plate,
            Err(e) => {
                if self.scene.depth_plate().is_some() {
                    self.scene.set_depth_plate(None);
                    self.dirty = true;
                }
                self.depth_failed = Some(tried);
                return Err(RenderError::new(format!("{DEPTH_ERROR}{e}")));
            }
        };
        self.depth_failed = None;
        if !self.scene.depth_plate().is_some_and(|held| std::ptr::eq(held, plate.as_ref())) {
            self.scene.set_shared_depth_plate(Some(plate));
            self.dirty = true;
        }
        Ok(())
    }

    // Sets or clears the plate (linear RGB in the working space, rows top first).
    pub fn set_plate(&mut self, plate: Option<PlateImage>) {
        self.scene.set_plate_image(plate);
        self.dirty = true;
    }

    pub fn has_rig(&self) -> bool {
        self.scene.rig().is_some()
    }

    // The handle the viewport's frames report their progress to: the depth layers read, the pack, the upload, and the engine's stages (lensed_core::progress), read by the frame server's progress route without the renderer's lock.
    pub fn progress(&self) -> lensed_core::progress::Progress {
        self.scene.progress()
    }

    // Packs the viewport's scene.
    fn pack(&mut self) -> Result<lensed_pack::PackedScene, RenderError> {
        if self.scene.rig().is_none() {
            return Err(RenderError::new("viewport: no rig set"));
        }
        self.scene.pack().map_err(RenderError::new)
    }
}

// Times of preparing a frame's scene in milliseconds.
struct Prepared {
    packed: bool,
    pack_ms: f64,
    upload_ms: f64,
}

impl Renderer {
    // Packs and sets the viewport's scene when it changed or the engine holds another scene.
    fn prepare_view(&mut self, _view: &ViewRequest) -> Result<Prepared, RenderError> {
        self.start_engine(&mut |_| {})?;
        let vp = &mut self.viewport;
        let held = vp.scene.has_scene();
        if !vp.dirty && held {
            return Ok(Prepared { packed: false, pack_ms: 0.0, upload_ms: 0.0 });
        }
        let t = Instant::now();
        let packed = vp.pack()?;
        let pack_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        vp.scene.set_scene(packed).map_err(RenderError::new)?;
        let upload_ms = t.elapsed().as_secs_f64() * 1e3;
        vp.dirty = false;
        vp.generation += 1;
        Ok(Prepared { packed: true, pack_ms, upload_ms })
    }

    // Draws one display frame of the viewport's scene with `view`.
    // A frame canceled by a later change (lensed_core::progress::Progress::canceled) returns an error with the code "canceled".
    pub fn view_frame(&mut self, view: &ViewRequest) -> Result<ViewFrame, RenderError> {
        let t0 = Instant::now();
        if self.viewport.progress().canceled() {
            return Err(RenderError::new(lensed_core::progress::CANCELED));
        }
        let p = self.prepare_view(view)?;
        let tr = Instant::now();
        let scene = &mut self.viewport.scene;
        let sensor = scene.layer_size().unwrap_or([1, 1]);
        let (w, h) = display_size(sensor, view.width, view.height);
        let frame = scene.display(&view.engine_view(), [w, h]).map_err(RenderError::new)?;
        let render_ms = tr.elapsed().as_secs_f64() * 1e3;
        Ok(ViewFrame {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba,
            packed: p.packed,
            draft: view.draft,
            pack_ms: p.pack_ms as f32,
            render_ms: render_ms as f32,
            upload_ms: p.upload_ms as f32,
            total_ms: (t0.elapsed().as_secs_f64() * 1e3) as f32,
        })
    }

    // Reads back the viewport's linear composite at `exposure` stops on the primary and ghost layers (0 for the peak readout, as host/web/panes/viewport.js measurePeak reads it), with the view's gains and isolate.
    // This is the only float readback of the viewport; the page asks for it once the view has rested (schedulePeak), and a request for the same scene, view, and exposure as the last one returns the last result without drawing.
    pub fn view_readback(&mut self, view: &ViewRequest, exposure: f64) -> Result<(ViewReadback, Option<Image>), RenderError> {
        let t0 = Instant::now();
        self.prepare_view(view)?;
        let generation = self.viewport.generation;
        if let Some((g, v, e, stats)) = &self.viewport.last_readback
            && *g == generation
            && v == view
            && e.to_bits() == exposure.to_bits()
        {
            return Ok((stats.clone(), None));
        }
        let image = self.viewport.scene.readback(&view.engine_view(), exposure).map_err(RenderError::new)?;
        let (mut sum, mut peak) = (0.0f64, 0.0f64);
        for &v in &image.data {
            sum += v as f64;
            if v as f64 > peak {
                peak = v as f64;
            }
        }
        // The readback draws the frame again on the viewport's progress handle, which goes back to idle here.
        self.viewport.scene.progress().end();
        let stats = ViewReadback { width: image.width, height: image.height, sum, peak, exposure, ms: t0.elapsed().as_secs_f64() * 1e3 };
        self.viewport.last_readback = Some((generation, view.clone(), exposure, stats.clone()));
        Ok((stats, Some(image)))
    }
}

// The display size of a frame: the size the page asked for, at most the sensor size and at least one pixel, the sensor size when it asked for none.
fn display_size(sensor: [u32; 2], width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (sensor[0], sensor[1]);
    }
    (width.clamp(1, sensor[0]), height.clamp(1, sensor[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_scene_versions_are_ignored() {
        let mut vp = Viewport::default();
        let patch = |frame: f64, version: u64, session: &str| ScenePatch {
            frame: Some(frame),
            version: Some(version),
            session: Some(session.into()),
            ..Default::default()
        };
        vp.set_scene(&patch(5.0, 2, "a")).unwrap();
        vp.set_scene(&patch(4.0, 1, "a")).unwrap();
        assert_eq!(vp.scene.frame(), 5, "a change served after a newer one is ignored");
        vp.set_scene(&patch(6.0, 1, "b")).unwrap();
        assert_eq!(vp.scene.frame(), 6, "a new session starts its versions again");
        vp.set_scene(&ScenePatch { frame: Some(7.0), ..Default::default() }).unwrap();
        assert_eq!(vp.scene.frame(), 7, "a change without a version always applies");
    }

    // The Double Gauss rig at 7 wavelengths with its starburst on, one emitter in the frame, and the default draft settings, as the page sends them.
    fn draft_scene() -> (Value, Vec<Value>, Value) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lenses/dgauss.50mm.json");
        let mut rig: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        rig["render"]["wavelengths"] = json!(7);
        rig["starburst"]["enabled"] = json!(true);
        rig["sensor"]["cols"] = json!(192);
        rig["sensor"]["rows"] = json!(128);
        let emitters = vec![json!({ "dir": [0.05, 0.02, 1.0], "radiance": [2000.0, 2000.0, 2000.0], "angularRadius": 0.002 })];
        (rig, emitters, json!({ "quality": "normal", "mode": "interactive" }))
    }

    // The starburst section the browser engine's packer makes (lensed-gpu-web scene.rs: lensed_pack::draft::drafted, then the pack) for a rig, emitters, and draft settings.
    fn browser_starburst(rig: &Value, emitters: &[Value], draft: Option<&Value>) -> Option<lensed_pack::scene::Starburst> {
        let doc = normalize_scene(&json!({ "lensed": 1, "kind": "scene", "rig": rig })).unwrap();
        let rig = Rig::from_value(&doc["rig"]).and_then(|r| r.normalize()).unwrap();
        let settings = draft.map(DraftSettings::from_value);
        let (drawn, options) = lensed_pack::draft::drafted(&rig, settings.as_ref(), Default::default()).unwrap();
        let input = lensed_pack::SceneInput {
            rig: drawn,
            emitters: emitters.iter().map(|e| emitter_from(e).unwrap()).collect(),
            plate: None,
            depth_plate: None,
            frame: 0,
            source: json!({}),
            options,
            images: Default::default(),
        };
        lensed_pack::pack_incremental(&mut lensed_pack::PackCache::default(), &input).unwrap().stages.starburst
    }

    // A draft frame packs the same starburst in the native viewport as in the browser engine: the full rig's wavelengths, not the draft's 3.
    #[test]
    fn a_draft_packs_the_starburst_the_browser_engine_packs() {
        let (rig, emitters, draft) = draft_scene();
        let mut vp = Viewport::default();
        let patch: ScenePatch = serde_json::from_value(json!({ "rig": rig, "emitters": emitters, "draft": draft })).unwrap();
        vp.set_scene(&patch).unwrap();
        let native = vp.pack().unwrap();
        let browser = browser_starburst(&rig, &emitters, Some(&draft));
        assert!(browser.is_some(), "the starburst is packed");
        assert_eq!(native.stages.starburst, browser, "the native draft's starburst is the browser draft's");
        assert_eq!(native.wavelengths.len(), 3, "the draft traces the ghosts at its own wavelengths");
        // A rig the page drafted itself, with no draft settings, draws its starburst at the draft's 3 wavelengths.
        let mut drafted_by_page = rig.clone();
        drafted_by_page["render"]["wavelengths"] = json!(3);
        assert_ne!(browser_starburst(&drafted_by_page, &emitters, None), browser);
        // Full quality again with null, and the quality kept when draft is left out.
        vp.set_scene(&serde_json::from_value(json!({ "draft": null })).unwrap()).unwrap();
        assert_eq!(vp.pack().unwrap().stages.starburst, browser_starburst(&rig, &emitters, None));
        assert_eq!(vp.pack().unwrap().wavelengths.len(), 7);
        vp.set_scene(&serde_json::from_value(json!({ "draft": draft })).unwrap()).unwrap();
        vp.set_scene(&serde_json::from_value(json!({ "frame": 2 })).unwrap()).unwrap();
        assert_eq!(vp.pack().unwrap().wavelengths.len(), 3);
    }

    // The viewport's progress handle is its session's: a pack reports the packing phase on it, which the frame server reads without the renderer.
    #[test]
    fn a_pack_reports_on_the_viewport_progress_handle() {
        let (rig, emitters, _) = draft_scene();
        let mut vp = Viewport::default();
        let progress = vp.progress();
        vp.set_scene(&serde_json::from_value(json!({ "rig": rig, "emitters": emitters })).unwrap()).unwrap();
        progress.begin(Some(3));
        vp.pack().unwrap();
        let r = progress.report();
        assert_eq!((r.frame, r.seq, r.phase), (1, Some(3), lensed_core::progress::PACKING));
        progress.end();
        assert_eq!(vp.progress().report().phase, lensed_core::progress::IDLE);
    }

    // A depth layers read that fails is reported once per frame with DEPTH_ERROR, and the scene changes after it apply without the layers.
    #[test]
    fn a_failed_depth_read_fails_one_scene_change_and_leaves_no_depth() {
        let (rig, emitters, _) = draft_scene();
        let mut vp = Viewport::default();
        let patch = |v: Value| serde_json::from_value::<ScenePatch>(v).unwrap();
        vp.set_scene(&patch(json!({ "rig": rig, "emitters": emitters, "frame": 1 }))).unwrap();
        let missing = std::env::temp_dir().join(format!("lensed-viewport-no-depth-{}.exr", std::process::id()));
        let err = vp.set_depth(Some(json!({ "layers": [{ "path": missing.to_string_lossy() }] }))).unwrap_err();
        assert!(err.message.starts_with(DEPTH_ERROR), "{}", err.message);
        assert!(vp.scene.depth_plate().is_none());
        // The same frame is not read again, so a rig change applies.
        vp.set_scene(&patch(json!({ "rig": rig }))).unwrap();
        vp.set_scene(&patch(json!({ "emitters": emitters }))).unwrap();
        // Another frame is read again and fails once.
        let err = vp.set_scene(&patch(json!({ "frame": 2 }))).unwrap_err();
        assert!(err.message.starts_with(DEPTH_ERROR), "{}", err.message);
        vp.set_scene(&patch(json!({ "rig": rig }))).unwrap();
        assert!(vp.scene.depth_plate().is_none());
        vp.pack().unwrap();
    }

    #[test]
    fn display_size_is_at_most_the_sensor_size() {
        assert_eq!(display_size([1920, 1280], 1200, 800), (1200, 800));
        assert_eq!(display_size([1920, 1280], 4000, 3000), (1920, 1280));
        assert_eq!(display_size([1920, 1280], 0, 0), (1920, 1280));
    }

    #[test]
    fn frame_header_is_little_endian() {
        let f = ViewFrame { width: 3, height: 2, rgba: vec![7; 24], packed: true, draft: true, pack_ms: 1.5, render_ms: 2.0, upload_ms: 0.5, total_ms: 4.0 };
        let b = f.to_bytes();
        assert_eq!(&b[0..4], b"VGF1");
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(b[12..16].try_into().unwrap()), 3);
        assert_eq!(f32::from_le_bytes(b[16..20].try_into().unwrap()), 1.5);
        assert_eq!(b.len(), FRAME_HEADER_BYTES + 24);
    }
}
