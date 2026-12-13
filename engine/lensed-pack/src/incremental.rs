// Incremental packing: the parts of a packed scene kept between packs, each with the inputs it was built from, so a pack rebuilds only what its scene changed.
// pack_incremental(cache, scene) returns the same bytes as pack_scene(scene); the tests in tests/incremental.rs check this over sequences of rig, iris, emitter, and plate edits.
//
// What is kept, and what it is keyed on:
// - The field tables (lens field probes and their fits) of the last LENS_STATES lens geometries: the normalized lens without its coatings (lensed_core::cutoff::geometry_key), ghosts.maxReflections, and the probe context (entrance pupil, start plane, sensor z, sensor size).
//   Each table keeps the throughput of its probes for the last few sets of coatings, so a coating change traces throughput alone, and a return to a lens or a coating traces nothing.
// - The starburst textures with their mip levels and profiles, the last STARBURST_TEXTURES: the iris, its radius in stop UV, starburst.falloff, and the wavelengths, or with lens contamination the rig without its view fields and the sections the texture does not read (starburst_key).
//   The field dependent patterns and the patterns of lamp spectra are kept per starburst_key and wavelengths.
// - The lens blur atlas: the rig without its view fields and the sections the atlas does not read (lens_blur_key).
// - The glare kernels of the last few glare geometries (stages::glare::glare_geometry: the focal length, the sensor size, the layer's pixel size, and the glare profile).
// - The contamination model with its screen, scattered fractions, and halo kernel: likewise (contamination_key), the wavelengths, and the layer size; with each model, the own scattered fractions of every source by its footprint centers.
// - The contamination section of the last few packs: its model's key, contamination_section_key, the emitters, and the plate generation.
// - The edge scatter splats of the last few packs: every input of lensed_core::edgescatter::edge_scatter_splats (edge_scatter::SplatKey); edgeScatter.gain scales them when they are packed.
// - The depth of field section of the last few packs: depth_of_field_key with the texture images stamped, and the frame and plate sizes.
// - The packed depth plate of the last pack: the shared plate (or the plate generation, for a plate imaged without depth), with depthOfField.fill the blur slope of its fill layer (stages::depth_of_field::dof_fill_slope), with depthOfField.useDepth off depthOfField.flatDepthMm (stages::depth_of_field::flat_plate), and with depthOfField.extendEdges the pixels it extends past its edges (stages::depth_of_field::dof_edge_extension).
// - The range of inverse depths of the depth plate of the last pack (stages::depth_of_field::plate_depth_range).
// - The halation part of the sensor stage section of the last few packs: halation_key, the emitters past the hood, the layer size, whether a plate is loaded, and the share of light the contamination screen passes.
// - The grain tables of the sensor response: the grain radii and the pixel pitch.
// - The plate texture: the plate's values.
// - Per emitter, its emitter and kernel table slots, and per path its mesh words: the emitter itself, at its index, while the mesh context (MeshKey, which holds the image scale of sources.assumedDistanceMm) holds.
// An emitter drag therefore rebuilds that emitter's meshes only, and a layer toggle (render.primary, render.ghosts) reuses every emitter's meshes.

use lensed_core::energy::drawn_primary_gain;
use lensed_core::profile;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use lensed_core::cutoff::{geometry_key, FieldContext};
use lensed_core::rig::Iris;
use lensed_core::{Emitter, GhostPath, Lens, Rig};

use crate::bounds::GridPlacer;
use crate::input::{PlateImage, SceneInput};
use crate::meshes::{assemble_meshes, draw_paths, path_meshes, path_probe_keys, prepare_emitter, MeshTables, PairMeshes, PreparedEmitter, RigState};
use crate::pack::{stages_with, trace_with};
use crate::scene::PackedScene;
use crate::stages::{contamination::ModelCache, glare::KernelCache, lens_blur::AtlasCache, starburst::TextureCache};
use crate::Error;

// Values kept for the last two keys they were built for, most recent first, so switching between two settings (draft and full quality) builds neither again.
pub struct Recent<K, V>(pub(crate) Vec<(K, V)>);

impl<K, V> Default for Recent<K, V> {
    fn default() -> Self {
        Recent(Vec::new())
    }
}

impl<K: PartialEq, V> Recent<K, V> {
    // The value kept for `key`, built by `build` when there is none.
    pub fn entry(&mut self, key: K, build: impl FnOnce() -> Result<V, Error>) -> Result<&mut V, Error> {
        self.entry_of(key, 2, build)
    }

    // As entry, keeping the values of the last `keep` keys.
    pub fn entry_of(&mut self, key: K, keep: usize, build: impl FnOnce() -> Result<V, Error>) -> Result<&mut V, Error> {
        match self.0.iter().position(|(k, _)| *k == key) {
            Some(i) => {
                let e = self.0.remove(i);
                self.0.insert(0, e);
            }
            None => {
                let v = build()?;
                self.0.insert(0, (key, v));
                self.0.truncate(keep.max(1));
            }
        }
        Ok(&mut self.0[0].1)
    }

    // Makes the value kept for `key` the most recent one; false when there is none.
    pub fn touch(&mut self, key: &K) -> bool {
        match self.0.iter().position(|(k, _)| k == key) {
            Some(i) => {
                let e = self.0.remove(i);
                self.0.insert(0, e);
                true
            }
            None => false,
        }
    }

    // Keeps `value` for `key` as the most recent one, with the values of the last `keep` keys.
    pub fn insert(&mut self, key: K, value: V, keep: usize) {
        self.0.retain(|(k, _)| *k != key);
        self.0.insert(0, (key, value));
        self.0.truncate(keep.max(1));
    }

    // The most recent value.
    pub fn first(&self) -> Option<&V> {
        self.0.first().map(|(_, v)| v)
    }
}

// The rig every key masks its unread fields with.
fn baseline() -> &'static Rig {
    static BASE: OnceLock<Rig> = OnceLock::new();
    BASE.get_or_init(Rig::default_normalized)
}

// The rig with the fields a stage table never reads set to the baseline's: the name, the camera, the sources, the ghosts, the view fields of render (exposure, primary, ghosts, ghostScale, primarySource), the flare tint, which only the response reads, the output scales and filter (flareOutput, plateEffectsOutput, outputFilter), and extra fields.
// A table drawn at a layer's size reads that size from its context (StageContext::pattern_size), and the lens blur atlas puts plateEffectsOutput back into its key.
fn without_view(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = rig.clone();
    k.name = b.name.clone();
    k.extra = b.extra.clone();
    k.camera = b.camera.clone();
    k.sources = b.sources.clone();
    k.ghosts = b.ghosts.clone();
    k.render.exposure = b.render.exposure;
    k.render.primary = b.render.primary;
    k.render.ghosts = b.render.ghosts;
    k.render.ghost_scale = b.render.ghost_scale;
    k.render.primary_source = b.render.primary_source.clone();
    k.render.flare_output = b.render.flare_output;
    k.render.plate_effects_output = b.render.plate_effects_output;
    k.render.output_filter = b.render.output_filter.clone();
    k.render.flare_tint = b.render.flare_tint.clone();
    k
}

// The sensor sections of the sensor stage, the sensor dust, and the response, which neither the starburst texture nor the lens blur atlas reads.
fn without_sensor_stages(k: &mut Rig) {
    let b = &baseline().sensor;
    let s = &mut k.sensor;
    s.bloom = b.bloom.clone();
    s.halation = b.halation.clone();
    s.photosite = b.photosite.clone();
    s.olpf = b.olpf.clone();
    s.mosaic = b.mosaic.clone();
    s.noise = b.noise.clone();
    s.grain = b.grain.clone();
    s.highlights = b.highlights.clone();
    s.dust = b.dust.clone();
}

// What the starburst texture is keyed on: the rig without the fields it does not read; the lens, iris, sensor, falloff, and contamination stay.
pub fn starburst_key(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = without_view(rig);
    without_sensor_stages(&mut k);
    k.glare = b.glare.clone();
    k.lens_blur = b.lens_blur.clone();
    k.starburst.enabled = b.starburst.enabled;
    k.starburst.gain = b.starburst.gain;
    k.starburst.size = b.starburst.size;
    k.starburst.field_dependent = b.starburst.field_dependent;
    k
}

// What the lens blur atlas is keyed on: the rig without the fields it does not read; the lens, iris, sensor, wavelengths, render.plateEffectsOutput (the resolution the atlas is built for), and lens blur settings other than mix and edge stay.
pub fn lens_blur_key(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = without_view(rig);
    k.render.plate_effects_output = rig.render.plate_effects_output;
    without_sensor_stages(&mut k);
    k.starburst = b.starburst.clone();
    k.glare = b.glare.clone();
    k.contamination = b.contamination.clone();
    k.lens_blur.enabled = b.lens_blur.enabled;
    k.lens_blur.mix = b.lens_blur.mix;
    k.lens_blur.edge = b.lens_blur.edge.clone();
    k
}

// What the contamination model, its screen, its scattered fractions, and its halo kernel are keyed on: the rig without the fields they do not read; the lens, iris, sensor, contamination, and starburst settings other than gain stay.
pub fn contamination_key(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = without_view(rig);
    without_sensor_stages(&mut k);
    k.glare = b.glare.clone();
    k.lens_blur = b.lens_blur.clone();
    k.starburst.gain = b.starburst.gain;
    // The contamination layer's gain scales its patterns when they are placed, not the model or its tables.
    k.contamination.gain = b.contamination.gain;
    k
}

// What the depth of field section (the shot, the frame's lens tables, and the dust of the lens contamination) is keyed on: the rig without its view fields and the sections the section does not read; the lens, iris, sensor, wavelengths, color space, depth of field other than its fill, extendEdges, useDepth, and flatDepthMm, and contamination stay.
pub fn depth_of_field_key(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = without_view(rig);
    without_sensor_stages(&mut k);
    k.starburst = b.starburst.clone();
    k.glare = b.glare.clone();
    k.lens_blur = b.lens_blur.clone();
    // depthOfField.fill, extendEdges, useDepth, flatDepthMm, and compensateDistortion change the packed plate, not the section.
    k.depth_of_field.fill = b.depth_of_field.fill;
    k.depth_of_field.extend_edges = b.depth_of_field.extend_edges;
    k.depth_of_field.use_depth = b.depth_of_field.use_depth;
    k.depth_of_field.flat_depth_mm = b.depth_of_field.flat_depth_mm;
    k.depth_of_field.compensate_distortion = b.depth_of_field.compensate_distortion;
    k
}

// What the contamination section is keyed on of the rig besides its model: the rig without the fields the section does not read, the sensor dust, sensor stage, and response sections other than the bloom and halation switches, the flare tint, and the lens blur and depth of field sections.
pub fn contamination_section_key(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = rig.clone();
    without_sensor_stages(&mut k);
    k.sensor.bloom.enabled = rig.sensor.bloom.enabled;
    k.sensor.halation.enabled = rig.sensor.halation.enabled;
    k.render.flare_tint = b.render.flare_tint.clone();
    k.lens_blur = b.lens_blur.clone();
    k.depth_of_field = b.depth_of_field.clone();
    k
}

// What the sensor stage section (bloom parameters and halation splats) reads of the rig: the rig without the response and sensor dust sections, the exposure, and the flare tint, which it does not read.
pub fn sensor_stage_key(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = rig.clone();
    let s = &mut k.sensor;
    s.photosite = b.sensor.photosite.clone();
    s.olpf = b.sensor.olpf.clone();
    s.mosaic = b.sensor.mosaic.clone();
    s.noise = b.sensor.noise.clone();
    s.grain = b.sensor.grain.clone();
    s.highlights = b.sensor.highlights.clone();
    s.dust = b.sensor.dust.clone();
    k.render.exposure = b.render.exposure;
    k.render.flare_tint = b.render.flare_tint.clone();
    k
}

// What the halation splats are keyed on of the rig: sensor_stage_key without the bloom section and the sections the splats do not read (the name, the camera, the ghosts, the starburst, the glare, the lens blur, the depth of field, and the contamination, whose share of light the key carries apart).
pub fn halation_key(rig: &Rig) -> Rig {
    let b = baseline();
    let mut k = sensor_stage_key(rig);
    k.sensor.bloom = b.sensor.bloom.clone();
    k.name = b.name.clone();
    k.camera = b.camera.clone();
    k.ghosts = b.ghosts.clone();
    k.starburst = b.starburst.clone();
    k.glare = b.glare.clone();
    k.lens_blur = b.lens_blur.clone();
    k.depth_of_field = b.depth_of_field.clone();
    k.contamination = b.contamination.clone();
    k
}

// Lens geometries whose field tables are kept, most recently used first.
pub const LENS_STATES: usize = 4;

// A field table and what it was built for; the probe context's iris radius is left out, since the probes do not read it.
pub(crate) struct FieldEntry {
    // The lens without what only the throughput of a path reads.
    geometry: Lens,
    max_reflections: u32,
    ctx: FieldContext,
    pub(crate) placer: GridPlacer,
    pub(crate) generation: u64,
    // The probe jobs of a host that traces probes outside the pack (crate::probes).
    pub(crate) schedule: crate::probes::Schedule,
}

// Everything an emitter's table slots and mesh words read besides the emitter: the field table with its throughput state, the plate generation, and the rig fields of the mesh state (meshes::RigState).
// render.primary, render.ghosts, sensor.bloom.enabled, and the ghosts' enabled flags only choose which paths are drawn, so they are not part of it.
// render.ghostScale and render.flareOutput set the footprint word of ghost meshes, which assemble_meshes writes, and the pixel pitch of the layer the ghosts are drawn into, which the grid of a kept pair comes from (ghosts.cellPixels), so they are part of it.
#[derive(Clone, Debug, PartialEq)]
struct MeshKey {
    field: (u64, u64),
    plate: u64,
    plate_primary: bool,
    iris: Iris,
    sensor: [f64; 2],
    // The image scale of RigState, which the footprint kernels read: it follows sources.assumedDistanceMm, sensor.z, and sensor.focusDistanceMm.
    image_scale: [f64; 2],
    cols: u32,
    rows: u32,
    wavelengths: u32,
    exposure: f64,
    grid_size: u32,
    min_energy: f64,
    cull_peak_fraction: f64,
    culled_grid_size: u32,
    cull_fade_stops: f64,
    cell_pixels: f64,
    ghost_scale: f64,
    flare_output: f64,
    threshold: f64,
    // Gain of the direct path, drawn_primary_gain of the starburst and glare sections.
    primary_gain: f64,
    // Gain and tint of each ghost path, in path order.
    ghosts: Vec<(f64, [f64; 3])>,
}

// One emitter's slots and its mesh words per path index.
struct EmitterEntry {
    emitter: Emitter,
    prepared: PreparedEmitter,
    // Per path index: the pair's mesh words (path_meshes), and the version of the field table they were placed at when a probe they read had not arrived.
    paths: HashMap<usize, (PairMeshes, Option<u64>)>,
}

// The plate texture's bytes and the size and value count of the plate they were built from.
struct PlateEntry {
    width: u32,
    height: u32,
    len: usize,
    rgba: Arc<Vec<u8>>,
}

// The plate a kept packed depth plate was made from: the shared layered plate, or the plate generation of a plate imaged without depth.
pub(crate) enum DepthKept {
    Layers(Arc<crate::input::DepthPlateImage>),
    Plate(u64),
}

impl PartialEq for DepthKept {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (DepthKept::Layers(a), DepthKept::Layers(b)) => Arc::ptr_eq(a, b),
            (DepthKept::Plate(a), DepthKept::Plate(b)) => a == b,
            _ => false,
        }
    }
}

// What pack_incremental keeps between packs; a new cache holds nothing, and pack_scene packs with one.
#[derive(Default)]
pub struct PackCache {
    // The field tables, the one of the last pack first.
    pub(crate) fields: Vec<FieldEntry>,
    // True when the probes of every path but the direct one are left to the host's jobs (crate::probes).
    pub(crate) deferred: bool,
    mesh_key: Option<MeshKey>,
    emitters: Vec<EmitterEntry>,
    plate: Option<PlateEntry>,
    // What the caller knows of the next pack's plate: Some(true) when it has the values of the last pack's plate, Some(false) when it may not.
    plate_hint: Option<bool>,
    pub(crate) plate_generation: u64,
    generation: u64,
    // The depth plate of the last pack (DepthKept), the bits of its fill's blur slope (None without depthOfField.fill) and of its flat depth (None with depthOfField.useDepth), the pixels it extends past its edges, and its packed form, kept while the scene input holds the same plate and all three hold.
    depth: Option<(DepthKept, DepthKey, crate::scene::DepthPlate)>,
    // The depth plate of the last pack and its range of inverse depths.
    depth_range: Option<(Arc<crate::input::DepthPlateImage>, [f64; 2])>,
    pub(crate) starburst: TextureCache,
    pub(crate) lens_blur: AtlasCache,
    pub(crate) glare: KernelCache,
    pub(crate) contamination: ModelCache,
    pub(crate) grain: crate::stages::response::GrainCache,
    pub(crate) wave: crate::stages::wave::WaveCache,
    pub(crate) edge_scatter: crate::stages::edge_scatter::SplatCache,
    pub(crate) depth_of_field: crate::stages::depth_of_field::SectionCache,
    // The direction maps of depthOfField.compensateDistortion of the last packs, by the section's key and the plate's extension.
    pub(crate) distortion: crate::stages::depth_of_field::DistortionCache,
    pub(crate) halation: crate::stages::sensor_stage::HalationCache,
    // The chief ray maps that place emitters on their picture positions (crate::placement).
    pub(crate) placement: crate::placement::PlacementCache,
}

// SAFETY: the field table shares its probes and fits through Rc handles, and the contamination models their sources' own fractions, which are not Send.
// Every Rc handle to those allocations is owned by the table or the model inside this cache: the fits the packing code clones out of it are dropped before a pack returns, and nothing derived from them holds one.
// Sending the cache therefore moves every handle together, and no two threads can touch a reference count at once.
unsafe impl Send for PackCache {}

impl PackCache {
    // The packed form of a depth plate: its flat composite at `flat_mm` (crate::stages::depth_of_field::flat_plate) when that is set, else the plate with its fill layer (crate::stages::depth_fill) at `fill_slope` plate pixels per unit of inverse depth when that is set, then extended `extend` pixels past each edge (stages::depth_of_field::extend_plate), or with the direction map `distortion` of depthOfField.compensateDistortion taken through it (stages::depth_of_field::distort_plate), which extends it as the map does.
    // The kept one is returned when `p` is the plate of the last pack and the flat depth, the slope, the extension, and the direction map are the same, else a new one is made.
    // A plate source (crate::pack::DofSource::Plate) is packed as one opaque layer at `flat_mm` and kept while the plate generation holds.
    pub(crate) fn depth_plate(&mut self, src: &crate::pack::DofSource, fill_slope: Option<f64>, flat_mm: Option<f64>, extend: u32, distortion: Option<&crate::stages::depth_of_field::DofDistortion>) -> Result<crate::scene::DepthPlate, Error> {
        let fill_slope = if flat_mm.is_some() { None } else { fill_slope };
        let key = (fill_slope.map(f64::to_bits), flat_mm.map(f64::to_bits), extend, distortion.map(|m| m.key()));
        let source = match src {
            crate::pack::DofSource::Layers(p) => DepthKept::Layers((*p).clone()),
            crate::pack::DofSource::Plate(_) => DepthKept::Plate(self.plate_generation),
        };
        if let Some((kept, kept_key, packed)) = &self.depth {
            if *kept == source && *kept_key == key {
                return Ok(packed.clone());
            }
        }
        let p = match src {
            crate::pack::DofSource::Layers(p) => (*p).clone(),
            crate::pack::DofSource::Plate(plate) => {
                let n = (plate.width * plate.height) as usize;
                let mut rgba = vec![1.0f32; 4 * n];
                for (i, c) in plate.data.as_chunks::<3>().0.iter().enumerate().take(n) {
                    rgba[4 * i..4 * i + 3].copy_from_slice(c);
                }
                let z = flat_mm.ok_or_else(|| Error::new("depthOfField: a plate without depth layers is imaged only with useDepth off"))?;
                Arc::new(crate::input::DepthPlateImage { width: plate.width, height: plate.height, layers: 1, rgba, depth_mm: vec![z as f32; n] })
            }
        };
        let made = match (flat_mm, fill_slope) {
            (Some(z), _) => Some(crate::stages::depth_of_field::flat_plate(&p, z)),
            (None, Some(slope)) => Some(crate::stages::depth_fill::depth_fill(&p, slope)),
            (None, None) => None,
        };
        let base = made.as_ref().unwrap_or(p.as_ref());
        let packed = if let Some(m) = distortion {
            crate::stages::depth_of_field::depth_plate(&crate::stages::depth_of_field::distort_plate(base, m))?
        } else if extend > 0 {
            crate::stages::depth_of_field::depth_plate(&crate::stages::depth_of_field::extend_plate(base, extend))?
        } else {
            crate::stages::depth_of_field::depth_plate(base)?
        };
        self.depth = Some((source, key, packed.clone()));
        Ok(packed)
    }

    // The range of inverse depths of a depth plate (stages::depth_of_field::plate_depth_range): the kept one when `p` is the plate of the last pack, else a new one.
    pub(crate) fn depth_range(&mut self, p: &Arc<crate::input::DepthPlateImage>) -> [f64; 2] {
        if let Some((kept, r)) = &self.depth_range {
            if Arc::ptr_eq(kept, p) {
                return *r;
            }
        }
        let r = crate::stages::depth_of_field::plate_depth_range(p);
        self.depth_range = Some((p.clone(), r));
        r
    }

    // Makes the field table of the lens geometry, ghosts.maxReflections, paths, and probe context the first one: a kept table when one matches, a new one otherwise, with the throughput state of the lens's coatings.
    pub(crate) fn set_field(&mut self, lens: &Lens, max_reflections: u32, paths: Vec<Option<GhostPath>>, ctx: FieldContext) {
        let probe_ctx = |c: &FieldContext| FieldContext { iris_radius: 0.0, ..*c };
        let geometry = geometry_key(lens);
        match self.fields.iter().position(|f| {
            f.max_reflections == max_reflections && probe_ctx(&f.ctx) == probe_ctx(&ctx) && f.geometry == geometry && f.placer.table.paths == paths
        }) {
            Some(at) => {
                let f = self.fields.remove(at);
                self.fields.insert(0, f);
            }
            None => {
                self.generation += 1;
                self.fields.insert(
                    0,
                    FieldEntry {
                        geometry,
                        max_reflections,
                        ctx,
                        placer: GridPlacer::new(lens.clone(), paths, ctx),
                        generation: self.generation,
                        schedule: Default::default(),
                    },
                );
                self.fields.truncate(LENS_STATES);
            }
        }
        let f = &mut self.fields[0];
        // The table keeps its own context for the readers that ask it for the iris radius.
        f.ctx = ctx;
        let table = &mut f.placer.table;
        table.ctx = ctx;
        table.deferred = self.deferred;
        let state = table.set_throughput(lens);
        f.schedule.keep_state(state);
    }

    // The on axis energy of each of `ghosts`, the paths.ghosts of a scene this cache just packed: bucket_irradiance at field 0, 0 where it has no estimate.
    // `cull_peak_fraction` is ghosts.cullPeakFraction of the rig.
    pub fn ghost_energies(&mut self, ghosts: &[crate::scene::Ghost], cull_peak_fraction: f64) -> Result<Vec<f64>, Error> {
        let Some(field) = self.fields.first_mut() else { return Ok(vec![0.0; ghosts.len()]) };
        let iris = field.ctx.iris_radius;
        ghosts.iter().map(|g| Ok(crate::meshes::bucket_irradiance(&mut field.placer, 0, g.path as usize, iris, cull_peak_fraction)?.unwrap_or(0.0))).collect()
    }

    // The rim loss ledger of the first `count` emitters of a scene this cache just packed (`ghosts` its paths.ghosts), for the direct path and the enabled ghosts (lensed_core::cutoff::rim_loss_at).
    // Each entry is {emitter, fieldDeg, direct, ghosts, iris, complete}, direct and ghosts per surface index as fractions of the on axis pupil flux, complete false while a ghost's probe has not arrived.
    pub fn rim_loss(&mut self, ghosts: &[crate::scene::Ghost], emitters: &[Emitter], count: usize) -> Result<Vec<serde_json::Value>, Error> {
        let Some(field) = self.fields.first_mut() else { return Ok(Vec::new()) };
        let iris = field.ctx.iris_radius;
        let mut paths = vec![0usize];
        paths.extend(ghosts.iter().filter(|g| g.enabled).map(|g| g.path as usize));
        let mut out = Vec::new();
        for (i, e) in emitters.iter().enumerate() {
            if out.len() >= count {
                break;
            }
            let l = lensed_core::util::hypot3(e.dir[0], e.dir[1], e.dir[2]);
            if !(l > 0.0) {
                continue;
            }
            let dir = [e.dir[0] / l, e.dir[1] / l, e.dir[2] / l];
            if let Some(r) = lensed_core::cutoff::rim_loss_at(&mut field.placer.table, &dir, iris, Some(&paths))? {
                out.push(serde_json::json!({ "emitter": i, "fieldDeg": r.field_deg, "direct": r.direct, "ghosts": r.ghosts, "iris": r.iris, "complete": r.complete }));
            }
        }
        Ok(out)
    }

    // The emitters of `input` among `emitters` as the stages draw them, each that comes from a picture position in the plate placed on it (crate::placement::placed_emitters).
    pub fn placed<'a>(&mut self, input: &SceneInput, emitters: &'a [Emitter]) -> Result<std::borrow::Cow<'a, [Emitter]>, Error> {
        crate::placement::placed_emitters(&mut self.placement, &input.rig, input, emitters)
    }

    // Traces the rim loss ledgers of `count` of the paths rim_loss reads for one emitter, from position `from` of that list (the direct path, then the enabled ghosts), so a host can spread the ledger over short tasks.
    // Returns true while paths are left; rim_loss then reads what was traced here.
    pub fn rim_loss_warm(&mut self, ghosts: &[crate::scene::Ghost], emitter: &Emitter, from: usize, count: usize) -> Result<bool, Error> {
        let Some(field) = self.fields.first_mut() else { return Ok(false) };
        let iris = field.ctx.iris_radius;
        let l = lensed_core::util::hypot3(emitter.dir[0], emitter.dir[1], emitter.dir[2]);
        if !(l > 0.0) {
            return Ok(false);
        }
        let table = &mut field.placer.table;
        let Some(f) =
            lensed_core::cutoff::field_of_direction(&[emitter.dir[0] / l, emitter.dir[1] / l, emitter.dir[2] / l]).filter(|f| f.k <= table.last_bucket)
        else {
            return Ok(false);
        };
        let mut paths = vec![0usize];
        paths.extend(ghosts.iter().filter(|g| g.enabled).map(|g| g.path as usize));
        for &index in paths.iter().skip(from).take(count) {
            table.rim_loss(f.k, index, iris)?;
            if f.k < table.last_bucket {
                table.rim_loss(f.k + 1, index, iris)?;
            }
        }
        Ok(from + count < paths.len())
    }

    // Tells the next pack whether its plate has the size and values of the plate of the last pack that returned a scene, so it does not compare them.
    // `false` costs a rebuild of the plate texture and of every emitter's meshes and never a stale plate; `true` must hold exactly.
    pub fn next_plate_same(&mut self, same: bool) {
        self.plate_hint = Some(same);
    }

    // Keeps the plate texture when the plate's values match the last plate's, and counts a new plate generation otherwise.
    // A hint from next_plate_same stands in for the comparison of the values.
    pub(crate) fn set_plate(&mut self, plate: Option<&PlateImage>) {
        let same = match (&self.plate, plate, self.plate_hint.take()) {
            (_, _, Some(false)) => false,
            (None, None, _) => true,
            (Some(a), Some(b), Some(true)) => (a.width, a.height, a.len) == (b.width, b.height, b.data.len()),
            (Some(a), Some(b), None) => same_plate(a, b),
            _ => false,
        };
        if !same {
            self.generation += 1;
            self.plate_generation = self.generation;
            self.plate = None;
        }
    }

    // The plate texture's bytes, built by `build` once per plate and shared with every packed scene of that plate.
    pub(crate) fn plate_rgba(&mut self, plate: &PlateImage, build: fn(&PlateImage) -> Vec<u8>) -> Arc<Vec<u8>> {
        let entry =
            self.plate.get_or_insert_with(|| PlateEntry { width: plate.width, height: plate.height, len: plate.data.len(), rgba: Arc::new(build(plate)) });
        entry.rgba.clone()
    }

    // The emitter, kernel, and mesh tables of the scene (meshes::build_meshes), from the emitters' kept slots and mesh words where their inputs are unchanged.
    pub(crate) fn meshes(&mut self, s: &RigState, emitters: &[Emitter], plate: Option<&PlateImage>, plate_primary: bool) -> Result<MeshTables, Error> {
        let field = self.fields.first_mut().ok_or_else(|| Error::new("pack: no field table"))?;
        let r = s.rig;
        let key = MeshKey {
            field: (field.generation, field.placer.table.state()),
            plate: self.plate_generation,
            plate_primary,
            iris: r.iris.clone(),
            sensor: [r.sensor.width, r.sensor.height],
            image_scale: s.image_scale,
            cols: r.sensor.cols,
            rows: r.sensor.rows,
            wavelengths: r.render.wavelengths,
            exposure: s.cull_exposure,
            grid_size: r.ghosts.grid_size,
            min_energy: r.ghosts.min_energy,
            cull_peak_fraction: r.ghosts.cull_peak_fraction,
            culled_grid_size: s.culled_grid_size,
            cull_fade_stops: r.ghosts.cull_fade_stops,
            cell_pixels: r.ghosts.cell_pixels,
            ghost_scale: r.render.ghost_scale,
            flare_output: r.render.flare_output,
            threshold: r.sources.threshold,
            primary_gain: drawn_primary_gain(r),
            ghosts: s.ghosts.iter().map(|g| (g.gain, g.tint)).collect(),
        };
        if self.mesh_key.as_ref() != Some(&key) {
            self.emitters.clear();
            self.mesh_key = Some(key);
        }
        self.emitters.truncate(emitters.len());
        let span = profile::span("pack.trace.meshes.prepare");
        for (i, e) in emitters.iter().enumerate() {
            match self.emitters.get_mut(i) {
                Some(entry) if entry.emitter == *e => {}
                Some(entry) => *entry = EmitterEntry { emitter: e.clone(), prepared: prepare_emitter(s, i, e, plate), paths: HashMap::new() },
                None => self.emitters.push(EmitterEntry { emitter: e.clone(), prepared: prepare_emitter(s, i, e, plate), paths: HashMap::new() }),
            }
        }
        span.end();
        let span = profile::span("pack.trace.meshes.paths");
        let paths = draw_paths(s);
        // The field buckets the emitters read: bucket 0 for the on axis energies, and each emitter's window.
        let mut wanted = vec![0];
        for entry in &self.emitters {
            if let Some(k) = crate::meshes::emitter_bucket(&entry.prepared) {
                for b in (k - 1..=k + 2).filter(|&b| b >= 0 && b <= field.placer.table.last_bucket) {
                    if !wanted.contains(&b) {
                        wanted.push(b);
                    }
                }
            }
        }
        field.schedule.wanted = wanted;
        // A pair placed while a probe it reads had not arrived is placed again once the table has changed.
        let version = field.placer.table.version();
        let stale =
            |entry: &EmitterEntry, path_index: usize| entry.paths.get(&path_index).is_none_or(|(_, provisional)| provisional.is_some_and(|v| v != version));
        // The probes of the pairs to build are traced across cores first, in the order the loop below would trace them.
        let mut keys = Vec::new();
        for p in &paths {
            for entry in self.emitters.iter().filter(|entry| stale(entry, p.path_index)) {
                path_probe_keys(&field.placer, &entry.prepared, p, &mut keys);
            }
        }
        field.placer.table.probe_missing(&keys);
        let mut built = 0;
        for p in &paths {
            for entry in self.emitters.iter_mut() {
                if stale(entry, p.path_index) {
                    let before = field.placer.table.provisional_count;
                    let words = path_meshes(s, &mut field.placer, &entry.prepared, p, plate_primary)?;
                    let provisional = (field.placer.table.provisional_count != before).then_some(version);
                    entry.paths.insert(p.path_index, (words, provisional));
                    built += 1;
                }
            }
        }
        span.end();
        // The pairs of an emitter and a path whose meshes were built and the pairs drawn, recorded as numbers rather than times.
        profile::record("count.pathMeshesBuilt", built as f64);
        profile::record("count.pathMeshesDrawn", (paths.len() * self.emitters.len()) as f64);
        let _span = profile::span("pack.trace.meshes.assemble");
        let refs: Vec<&PreparedEmitter> = self.emitters.iter().map(|e| &e.prepared).collect();
        let entries = &self.emitters;
        Ok(assemble_meshes(&refs, &paths, s.ghost_pixel_area, |j, i| &entries[i].paths[&paths[j].path_index].0))
    }
}

// True when a plate has the size of the kept one and the same bits in every value.
// The texture holds every value of a plate of three values per pixel, so those are compared with its RGB words; a plate of another layout is never taken as the same.
fn same_plate(a: &PlateEntry, b: &PlateImage) -> bool {
    let n = b.width as usize * b.height as usize;
    if a.width != b.width || a.height != b.height || a.len != b.data.len() || b.data.len() != n * 3 || a.rgba.len() != n * 16 {
        return false;
    }
    a.rgba
        .as_chunks::<16>()
        .0
        .iter()
        .zip(b.data.as_chunks::<3>().0.iter())
        .all(|(t, v)| (0..3).all(|c| u32::from_le_bytes(t[c * 4..c * 4 + 4].try_into().expect("4 bytes")) == v[c].to_bits()))
}

// Packs a scene, rebuilding only the parts whose inputs differ from those `previous` holds, and keeps the new parts in it.
// The result is the bytes pack_scene returns for the same scene.
pub fn pack_incremental(previous: &mut PackCache, scene: &SceneInput) -> Result<PackedScene, Error> {
    let mut out = trace_with(previous, scene)?;
    out.stages = stages_with(previous, scene)?;
    Ok(out)
}

// The bits of a packed depth plate's fill slope and flat depth, and the pixels it extends past its edges.
type DepthKey = (Option<u64>, Option<u64>, u32, Option<u64>);

#[cfg(test)]
mod tests {
    use super::*;

    // The texture bytes of a plate of three values per pixel, as pack::plate_rgba builds them.
    fn entry(p: &PlateImage) -> PlateEntry {
        let rgba = p.data.as_chunks::<3>().0.iter().flat_map(|v| [v[0], v[1], v[2], 0.0]).flat_map(f32::to_le_bytes).collect();
        PlateEntry { width: p.width, height: p.height, len: p.data.len(), rgba: Arc::new(rgba) }
    }

    #[test]
    fn same_plate_compares_every_bit_through_the_texture() {
        let data: Vec<f32> = (0..5 * 4 * 3).map(|i| (i as f32 * 0.37).sin() * 9.0).collect();
        let plate = PlateImage { width: 5, height: 4, data };
        let kept = entry(&plate);
        // The comparison on the plates themselves, bit for bit.
        let bits = |a: &PlateImage, b: &PlateImage| {
            a.width == b.width && a.height == b.height && a.data.len() == b.data.len() && a.data.iter().zip(&b.data).all(|(x, y)| x.to_bits() == y.to_bits())
        };
        let mut cases = vec![plate.clone()];
        for (i, v) in [(0, -0.0f32), (7, 0.0), (59, f32::NAN), (31, f32::from_bits(plate.data[31].to_bits() ^ 1))] {
            let mut p = plate.clone();
            p.data[i] = v;
            cases.push(p);
        }
        cases.push(PlateImage { width: 4, height: 5, data: plate.data.clone() });
        let mut short = plate.clone();
        short.data.pop();
        cases.push(short);
        for p in &cases {
            assert_eq!(same_plate(&kept, p), bits(&plate, p));
        }
        // A plate of four values per pixel is never taken as the same.
        let four = PlateImage { width: 5, height: 3, data: plate.data.clone() };
        assert!(!same_plate(&PlateEntry { width: 5, height: 3, len: four.data.len(), rgba: kept.rgba.clone() }, &four));
    }

    #[test]
    fn a_plate_hint_stands_in_for_the_comparison() {
        let data: Vec<f32> = (0..6 * 4 * 3).map(|i| i as f32).collect();
        let plate = PlateImage { width: 6, height: 4, data };
        let mut other = plate.clone();
        other.data[10] = -1.0;
        let mut cache = PackCache::default();
        // The generation after one set_plate with the given hint, from a cache that holds `plate`.
        let step = |cache: &mut PackCache, p: Option<&PlateImage>, hint: Option<bool>| {
            if let Some(h) = hint {
                cache.next_plate_same(h);
            }
            cache.set_plate(p);
            if let Some(p) = p {
                cache.plate_rgba(p, |p| entry(p).rgba.as_ref().clone());
            }
            cache.plate_generation
        };
        let g = step(&mut cache, Some(&plate), None);
        assert_eq!(step(&mut cache, Some(&plate), None), g, "the same values keep the texture");
        assert_eq!(step(&mut cache, Some(&plate), Some(true)), g, "a hint of the same plate keeps it without a comparison");
        let g2 = step(&mut cache, Some(&plate), Some(false));
        assert_ne!(g2, g, "a hint of another plate rebuilds even the same values");
        let g3 = step(&mut cache, Some(&other), None);
        assert_ne!(g3, g2);
        assert_eq!(step(&mut cache, Some(&other), None), g3, "the hint is used once");
        assert_ne!(step(&mut cache, None, Some(true)), g3, "a hint never keeps a plate that is gone");
    }
}
