// The scene of docs/ENGINE.md as the page hands it over, kept between calls and packed with the incremental packer.

use lensed_core::{Emitter, Rig};
use lensed_gpu::{Error, PackedScene};
use lensed_pack::draft::{drafted, DraftSettings};
use lensed_pack::{pack_incremental, PackCache, PlateImage, SceneInput};
use wasm_bindgen::prelude::*;

pub struct SceneState {
    // The scene as set; its rig is the one the last pack drew (the draft of `rig` while draft settings are set).
    input: SceneInput,
    // The rig as set, at full quality, or None before the first.
    rig: Option<Rig>,
    // Draft settings (docs/RENDERING.md, Draft quality), or None for full quality.
    draft: Option<DraftSettings>,
    cache: PackCache,
    // True when the plate was set after the last pack that returned a scene.
    plate_changed: bool,
    packed: bool,
    // The paths of the last scene packed, for the stats that follow a pack.
    last: Vec<lensed_pack::scene::Ghost>,
    // The tables of the last scene `transport` wrote, which the engine's thread holds.
    sent: lensed_pack::scene::Sent,
    // The rig as set, as JSON text, and the text of the rig of the last pack.
    rig_text: Option<String>,
    packed_text: Option<String>,
    // The probe jobs handed out, by id, and the rig text of each lens key ("field:state") a job named, oldest first.
    jobs: std::collections::HashMap<u32, lensed_pack::probes::ProbeJob>,
    next_job: u32,
    lenses: Vec<(String, String)>,
}

// Lens keys whose rig text is kept for the probe Workers.
const LENS_TEXTS: usize = 8;

// A probe job as the pack Worker hands it to a probe Worker.
pub struct JobOut {
    pub id: u32,
    pub lens: String,
    pub k: i64,
    pub from: usize,
    pub to: usize,
    pub input: Option<Vec<u8>>,
}

impl Default for SceneState {
    fn default() -> Self {
        SceneState {
            input: SceneInput {
                rig: Rig::default_normalized(),
                emitters: Vec::new(),
                plate: None,
                depth_plate: None,
                frame: 0,
                source: serde_json::json!({ "generator": "lensed-gpu-web" }),
                options: Default::default(),
                images: Default::default(),
            },
            rig: None,
            draft: None,
            cache: PackCache::default(),
            plate_changed: true,
            packed: false,
            sent: Default::default(),
            last: Vec::new(),
            rig_text: None,
            packed_text: None,
            jobs: Default::default(),
            next_job: 0,
            lenses: Vec::new(),
        }
    }
}

fn field(object: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(object, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

impl SceneState {
    // Sets the parts given: the rig as JSON text (normalized here), the emitters as JSON text, the plate ({width, height, data: Float32Array}, or null for none), and the frame number.
    // A part given as None, or a plate given as undefined, keeps its value.
    pub fn set(&mut self, rig_json: Option<&str>, emitters_json: Option<&str>, plate: &JsValue, frame: Option<f64>) -> Result<(), Error> {
        if let Some(text) = rig_json {
            self.rig = Some(Rig::from_json(text).map_err(|e| Error::new(e.to_string()))?);
            self.rig_text = Some(text.to_string());
        }
        if let Some(text) = emitters_json {
            self.input.emitters = serde_json::from_str::<Vec<Emitter>>(text).map_err(|e| Error::new(format!("emitters: {e}")))?;
        }
        if plate.is_null() {
            self.input.plate = None;
            self.plate_changed = true;
        } else if !plate.is_undefined() {
            let width = field(plate, "width").as_f64().unwrap_or(0.0) as u32;
            let height = field(plate, "height").as_f64().unwrap_or(0.0) as u32;
            let data = field(plate, "data").dyn_into::<js_sys::Float32Array>().map_err(|_| Error::new("plate: data must be a Float32Array"))?.to_vec();
            if width == 0 || height == 0 || data.len() != width as usize * height as usize * 3 {
                return Err(Error::new(format!("plate: {} values for {width} by {height} pixels of RGB", data.len())));
            }
            self.input.plate = Some(PlateImage { width, height, data });
            self.plate_changed = true;
        }
        if let Some(n) = frame {
            self.input.frame = if n.is_finite() && n > 0.0 { n as u32 } else { 0 };
        }
        Ok(())
    }

    // Keeps the image of texture path `path` from its width by height 8 bit RGBA pixels (lensed_pack::textures); a pack after it draws the component that names it.
    pub fn set_image(&mut self, path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), Error> {
        let image = lensed_pack::GrayImage::from_rgba8(width, height, rgba).map_err(|e| Error::new(e.to_string()))?;
        self.input.images.insert(path, image);
        Ok(())
    }

    // The texture paths the enabled components of the rig as set name (lensed_pack::textures::texture_paths).
    pub fn texture_paths(&self) -> Vec<String> {
        self.rig.as_ref().map(lensed_pack::textures::texture_paths).unwrap_or_default()
    }

    // Sets the draft settings from JSON text, or full quality with None.
    pub fn set_draft(&mut self, settings_json: Option<&str>) -> Result<(), Error> {
        self.draft = match settings_json {
            None => None,
            Some(text) => Some(DraftSettings::from_value(&serde_json::from_str(text).map_err(|e| Error::new(format!("draft: {e}")))?)),
        };
        Ok(())
    }

    // Sets the stops added to render.exposure for ghosts.minEnergy culling.
    pub fn set_cull_headroom(&mut self, stops: f64) {
        self.input.options.cull_headroom = if stops.is_finite() && stops > 0.0 { stops } else { 0.0 };
    }

    // True when the rig's flicker section is on, so a frame number changes the emitters' radiance.
    pub fn flicker(&self) -> bool {
        self.rig.as_ref().is_some_and(|r| r.flicker.enabled)
    }

    // "full", "draft", or "real": the quality of the next pack.
    pub fn quality(&self) -> &'static str {
        match &self.draft {
            None => "full",
            Some(s) if s.is_real() => "real",
            Some(_) => "draft",
        }
    }

    // Packs the scene, rebuilding what changed since the last pack; None while no rig is set.
    pub fn pack(&mut self) -> Result<Option<PackedScene>, Error> {
        let Some(rig) = &self.rig else { return Ok(None) };
        let (drawn, options) = drafted(rig, self.draft.as_ref(), self.input.options)?;
        self.input.rig = drawn;
        self.input.options = options;
        if self.packed {
            self.cache.next_plate_same(!self.plate_changed);
        }
        let scene = pack_incremental(&mut self.cache, &self.input)?;
        self.packed = true;
        self.packed_text = self.rig_text.clone();
        self.last = scene.paths.ghosts.clone();
        self.plate_changed = false;
        Ok(Some(scene))
    }

    // Sets whether the probes of every path but the direct one are left to probe jobs (lensed_pack::probes).
    pub fn defer_probes(&mut self, on: bool) {
        self.cache.defer_probes(on);
    }

    // True when the last pack placed a path from a probe that has not arrived.
    pub fn provisional(&self) -> bool {
        self.cache.provisional()
    }

    // The next probe job of the last scene packed, or None.
    pub fn next_probe_job(&mut self) -> Option<JobOut> {
        let job = self.cache.next_probe_job()?;
        let lens = format!("{}:{}", job.field, job.state);
        if !self.lenses.iter().any(|(key, _)| *key == lens) {
            self.lenses.push((lens.clone(), self.packed_text.clone().unwrap_or_default()));
            if self.lenses.len() > LENS_TEXTS {
                self.lenses.remove(0);
            }
        }
        self.next_job = self.next_job.wrapping_add(1);
        let out = JobOut { id: self.next_job, lens, k: job.k, from: job.from, to: job.to, input: self.cache.probe_job_input(&job) };
        self.jobs.insert(out.id, job);
        Some(out)
    }

    // The rig, as JSON text, a probe Worker traces the jobs of lens key `lens` with.
    pub fn probe_rig(&self, lens: &str) -> Option<String> {
        self.lenses.iter().find(|(key, _)| key == lens).map(|(_, text)| text.clone())
    }

    // Enters the bytes a probe Worker returned for job `id`, or gives the job back with None; true when a pack now may differ from the last.
    pub fn insert_probes(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        let Some(job) = self.jobs.remove(&id) else { return Ok(false) };
        Ok(self.cache.insert_probes(&job, bytes)?)
    }

    // The job that builds the glare kernel the last pack lacked: its number and the values of its geometry; None when the scene waits for none, or the job is out.
    pub fn next_kernel_job(&mut self) -> Option<(u32, [f64; 7])> {
        self.cache.next_kernel_job()
    }

    // Keeps the bytes a probe Worker returned for glare job `id`, or forgets the job with None; true when a pack now differs from the last.
    pub fn insert_kernel(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        Ok(self.cache.insert_kernel(id, bytes)?)
    }

    // The number of the job that builds the lens blur atlas the last pack lacked, with the rig the last pack drew as JSON text; None when the scene waits for none, or the job is out.
    pub fn next_atlas_job(&mut self) -> Result<Option<(u32, String)>, Error> {
        let Some(id) = self.cache.next_atlas_job() else { return Ok(None) };
        Ok(Some((id, serde_json::to_string(&self.input.rig).map_err(|e| Error::new(e.to_string()))?)))
    }

    // Keeps the bytes a probe Worker returned for lens blur job `id`, or forgets the job with None; true when a pack now differs from the last.
    pub fn insert_atlas(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        Ok(self.cache.insert_atlas(id, bytes)?)
    }

    // The number of the job that builds the lens contamination model the last pack lacked, with the rig the last pack drew as JSON text; None when the scene waits for none, or the job is out.
    pub fn next_model_job(&mut self) -> Result<Option<(u32, String)>, Error> {
        let Some(id) = self.cache.next_model_job() else { return Ok(None) };
        Ok(Some((id, serde_json::to_string(&self.input.rig).map_err(|e| Error::new(e.to_string()))?)))
    }

    // Keeps the bytes a probe Worker returned for lens contamination job `id`, or forgets the job with None; true when a pack now differs from the last.
    pub fn insert_model(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        Ok(self.cache.insert_model(id, bytes, &self.input.images)?)
    }

    // The next job for a starburst pattern the last pack lacked: the job, and the rig it is built from as JSON text.
    // An iris pattern without lens contamination takes the rig as set, whose iris a draft does not change; every other job takes the rig the last pack drew.
    pub fn next_pattern_job(&mut self) -> Result<Option<(lensed_pack::stages::starburst::PatternJob, String)>, Error> {
        if self.packed_text.is_none() {
            return Ok(None);
        }
        let Some(job) = self.cache.next_pattern_job() else { return Ok(None) };
        let text = if job.drawn {
            serde_json::to_string(&self.input.rig).map_err(|e| Error::new(e.to_string()))?
        } else {
            self.packed_text.clone().unwrap_or_default()
        };
        Ok(Some((job, text)))
    }

    // Keeps the bytes a probe Worker returned for starburst job `id`, or forgets the job with None; true when a pack now differs from the last.
    pub fn insert_pattern(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        Ok(self.cache.insert_pattern(id, bytes)?)
    }

    // The probe jobs handed out that have not come back.
    pub fn probe_jobs(&self) -> usize {
        self.jobs.len()
    }

    // Traces `count` paths of the rim loss ledger of emitter `index` from position `from`; true while paths are left (PackCache::rim_loss_warm).
    pub fn rim_loss_warm(&mut self, index: usize, from: usize, count: usize) -> Result<bool, Error> {
        let Some(e) = self.input.emitters.get(index) else { return Ok(false) };
        let placed = self.cache.placed(&self.input, std::slice::from_ref(e))?;
        Ok(self.cache.rim_loss_warm(&self.last, &placed[0], from, count)?)
    }

    // The on axis energy of each ghost of the last scene packed, as JSON text: {id: energy}.
    pub fn energies(&mut self) -> Result<String, Error> {
        let peak = self.input.rig.ghosts.cull_peak_fraction;
        let energies = self.cache.ghost_energies(&self.last, peak)?;
        let map: serde_json::Map<String, serde_json::Value> = self.last.iter().zip(energies).map(|(g, e)| (g.id.clone(), serde_json::json!(e))).collect();
        Ok(serde_json::Value::Object(map).to_string())
    }

    // The rim loss ledger of the first `count` emitters of the last scene packed, as JSON text.
    pub fn rim_loss(&mut self, count: usize) -> Result<String, Error> {
        let placed = self.cache.placed(&self.input, &self.input.emitters)?;
        Ok(serde_json::Value::Array(self.cache.rim_loss(&self.last, &placed, count)?).to_string())
    }

    // The tables a capture draws the post stages `names` from (lensed_pack::pack::capture_stages) for the last scene packed, as bytes; None when the scene's own tables serve every one.
    pub fn capture_stages(&mut self, names: &[String]) -> Result<Option<Vec<u8>>, Error> {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let st = lensed_pack::pack::capture_stages(&mut self.cache, &self.input, &names)?;
        if st.starburst.is_none() && st.glare.is_none() && st.dust.is_none() && st.edge_scatter.is_none() {
            return Ok(None);
        }
        Ok(Some(lensed_pack::scene::tables_to_bytes(&st)?))
    }

    // The sensor stage tables of the last scene packed with `emitters_json` at frame number `frame` (lensed_pack::pack::present_stages), as bytes.
    pub fn present_stages(&mut self, emitters_json: &str, frame: f64) -> Result<Vec<u8>, Error> {
        let emitters = serde_json::from_str::<Vec<Emitter>>(emitters_json).map_err(|e| Error::new(format!("emitters: {e}")))?;
        let frame = if frame.is_finite() && frame > 0.0 { frame as u32 } else { 0 };
        let st = lensed_pack::pack::present_stages(&mut self.cache, &self.input, &emitters, frame)?;
        Ok(lensed_pack::scene::tables_to_bytes(&st)?)
    }

    // What a present reads from the rig of the last scene packed, as JSON text: each post layer's gain in the pattern layer, its section's gain or 0 while the section is off (the layer rows of host/web/gpu/artifacts/registry.js), and whether the halation is on.
    pub fn present_settings(&self) -> Result<String, Error> {
        let rig = serde_json::to_value(&self.input.rig).map_err(|e| Error::new(e.to_string()))?;
        let at = |path: &str| path.split('.').try_fold(&rig, |v, key| v.get(key));
        let on = |path: &str| at(path).and_then(|v| v.as_bool()) == Some(true);
        let gain = |on: bool, path: &str| if on { at(path).and_then(|v| v.as_f64()).unwrap_or(0.0) } else { 0.0 };
        let contamination =
            ["front", "rear"].iter().any(|el| ["dust", "scratches", "smudge", "haze", "drops"].iter().any(|c| on(&format!("contamination.{el}.{c}.enabled"))))
                || on("contamination.pane.dust.enabled")
                || on("contamination.pane.drops.enabled")
                || on("contamination.inner.dust.enabled");
        Ok(serde_json::json!({
            "starburst": gain(on("starburst.enabled"), "starburst.gain"),
            "glare": gain(on("glare.enabled"), "glare.gain"),
            "contamination": gain(contamination, "contamination.gain"),
            "edgeScatter": gain(on("edgeScatter.enabled"), "edgeScatter.gain"),
            "halation": on("sensor.halation.enabled"),
        })
        .to_string())
    }

    // The number of emitters of the scene.
    pub fn emitter_count(&self) -> usize {
        self.input.emitters.len()
    }

    // The rim loss ledger entry of emitter `index` of the last scene packed, as JSON text, or "null" for an emitter without one.
    pub fn rim_loss_at(&mut self, index: usize) -> Result<String, Error> {
        let Some(e) = self.input.emitters.get(index) else { return Ok("null".to_string()) };
        let placed = self.cache.placed(&self.input, std::slice::from_ref(e))?;
        let mut list = self.cache.rim_loss(&self.last, &placed, 1)?;
        Ok(match list.pop() {
            Some(mut entry) => {
                entry["emitter"] = serde_json::json!(index);
                entry.to_string()
            }
            None => "null".to_string(),
        })
    }

    // The bytes of a packed scene for the engine's thread (PackedScene::to_delta), without the tables the last bytes written carried.
    pub fn transport(&mut self, scene: PackedScene) -> Result<Vec<u8>, Error> {
        Ok(scene.to_delta(&mut self.sent)?)
    }

    // Forgets what the engine's thread holds, so the next bytes carry every table.
    pub fn forget_sent(&mut self) {
        self.sent = Default::default();
    }
}
