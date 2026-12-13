// Builds the packed scene of one export frame from a scene: the tables the engine uploads for an export with every layer and every ghost.
// The tables are packed for rgba32float layers with ghost pre-scale 1; the native engine applies its own pre-scale.

use lensed_core::bands::for_rows;
use lensed_core::color::{spectral_rgb_weights, wavelength_samples, WorkingSpace};
use lensed_core::cutoff::FieldContext;
use lensed_core::edgescatter::edge_scatter_active;
use lensed_core::flicker::flicker_emitters;
use lensed_core::profile;
use lensed_core::rig::AUTO_FOCUS_LAMBDA_NM;
use lensed_core::{encounter_sequence, enumerate_ghosts, iris_area, paraxial_trace, Rig};
use serde_json::{json, Value};

use crate::bytes::{f64_as_f32_bytes, padded16, u32_bytes, Words};
use crate::incremental::{pack_incremental, PackCache};
use crate::input::{PlateImage, SceneInput};
use crate::lens::{encode_encounters, pack_lens_info, pack_media, pack_surfaces};
use crate::meshes::{path_table, GhostInfo, RigState};
use crate::scene::{self, Blob, PackedScene, SharedBlob, PACKED_FORMAT, PACKED_VERSION};
pub use crate::stages::contamination::contamination_active;
use crate::stages::{self, StageContext};
use crate::stmap::{stmap_setup, CHROMATIC_LAMBDAS_NM, INVALID_UV, SOLVER};
use crate::uniforms::{grid_params, iris_params};
use crate::Error;

// The distort maps have this many times fewer columns and rows than the sensor.
pub const MAP_DOWNSAMPLE: u32 = 2;

// Byte size of StmapParams in kernels/stmap.wgsl.
pub const STMAP_PARAMS_BYTES: usize = 80;

// True when any part of the sensor response is enabled, responseActive in core/response.js.
pub fn response_active(rig: &Rig) -> bool {
    let s = &rig.sensor;
    s.olpf.enabled || s.mosaic.enabled || s.noise.enabled || s.grain.enabled || s.highlights.enabled
}

pub use lensed_core::resample::{ghost_drawn_size, pattern_drawn_size, plate_effects_size};

// Pattern layer resolution, round(render.patternScale times the sensor resolution), at least 1 by 1, as the browser engine sizes it.
// It is the size the composite reads; at render.flareOutput below 1 the layer is drawn at pattern_drawn_size and upsampled to it.
pub fn pattern_layer_size(rig: &Rig) -> [u32; 2] {
    let c = (rig.sensor.cols as f64 * rig.render.pattern_scale).round().max(1.0) as u32;
    let r = (rig.sensor.rows as f64 * rig.render.pattern_scale).round().max(1.0) as u32;
    [c, r]
}

// Ghost layer resolution: render.ghostScale times the sensor resolution on each axis, at least 1.
// It is the size the composite reads; at render.flareOutput below 1 the layer is drawn at ghost_drawn_size and upsampled to it.
pub fn ghost_layer_size(rig: &Rig) -> [u32; 2] {
    let s = rig.render.ghost_scale;
    [((rig.sensor.cols as f64 * s).round() as u32).max(1), ((rig.sensor.rows as f64 * s).round() as u32).max(1)]
}

// What the depth of field stage images of a scene: its layered plate, else with depthOfField.useDepth off its plate as one opaque layer at depthOfField.flatDepthMm.
pub(crate) enum DofSource<'a> {
    Layers(&'a std::sync::Arc<crate::input::DepthPlateImage>),
    Plate(&'a PlateImage),
}

impl DofSource<'_> {
    pub(crate) fn size(&self) -> [u32; 2] {
        match self {
            DofSource::Layers(p) => [p.width, p.height],
            DofSource::Plate(p) => [p.width, p.height],
        }
    }
}

// The DofSource of a scene for a rig, None when the stage has nothing to image.
pub(crate) fn dof_source<'a>(rig: &Rig, input: &'a SceneInput) -> Option<DofSource<'a>> {
    match (&input.depth_plate, &input.plate) {
        (Some(p), _) => Some(DofSource::Layers(p)),
        (None, Some(p)) if !rig.depth_of_field.use_depth => Some(DofSource::Plate(p)),
        _ => None,
    }
}

// The plate texture as uploaded: rgba32float rows top first, little endian, alpha 0.
// Rows are written across the available cores; each texel depends only on its own pixel.
fn plate_rgba(p: &PlateImage) -> Vec<u8> {
    let (w, n) = (p.width as usize, (p.width * p.height) as usize);
    assert!(p.data.len() >= n * 3, "plate: fewer than three values per pixel");
    let mut rgba = vec![0u8; n * 16];
    for_rows(&mut rgba, w * 16, |y, row| {
        for (t, v) in row.as_chunks_mut::<16>().0.iter_mut().zip(p.data[y * w * 3..].as_chunks::<3>().0.iter()) {
            for c in 0..3 {
                t[c * 4..c * 4 + 4].copy_from_slice(&v[c].to_le_bytes());
            }
        }
    });
    rgba
}

// The inputs of the three distort map runs of relensed mode (red 650 nm, green 550 nm, blue 450 nm), as host/web/gpu/stmap.js uploads them for its one block of rows.
// The maps have MAP_DOWNSAMPLE times fewer columns and rows than the plate effects are drawn at (plate_effects_size).
fn plate_maps(rig: &Rig) -> Result<scene::PlateMaps, Error> {
    let [pc, pr] = plate_effects_size(rig);
    let cols = pc.div_ceil(MAP_DOWNSAMPLE);
    let rows = pr.div_ceil(MAP_DOWNSAMPLE);
    let setup = stmap_setup(rig)?;
    let lens = &rig.lens;
    let mut runs = vec![];
    for lambda_nm in CHROMATIC_LAMBDAS_NM {
        let mut p = Words::zeros(STMAP_PARAMS_BYTES / 4);
        // Kind 0 is the distort map.
        p.u(0, 0);
        p.u(1, 0);
        p.u(2, cols);
        p.u(3, rows);
        p.u(4, 0);
        p.u(5, rows);
        p.u(6, setup.stop as u32);
        p.u(7, SOLVER.iterations);
        p.fs(8, &[setup.sensor_width, setup.sensor_height, setup.sensor_z, setup.efl, setup.exit_pupil_z, setup.entrance_pupil_z, setup.start_z]);
        p.fs(15, &[SOLVER.slope_step, SOLVER.offset_step, SOLVER.converged_mm, SOLVER.accept_mm, INVALID_UV]);
        runs.push(scene::MapRun {
            lambda_nm,
            surfaces: Blob(padded16(pack_surfaces(lens))),
            media: Blob(padded16(pack_media(lens, &[lambda_nm])?)),
            encounters: Blob(padded16(u32_bytes(&[0; 4]))),
            waves: Blob(padded16(f64_as_f32_bytes(&[lambda_nm]))),
            lens_info: Blob(padded16(pack_lens_info(lens, 1, setup.sensor_z))),
            params: Blob(p.bytes()),
        });
    }
    Ok(scene::PlateMaps { cols, rows, runs })
}

// Packs a scene from nothing: the normalized rig, its emitters, the plate, and the frame number.
pub fn pack_scene(input: &SceneInput) -> Result<PackedScene, Error> {
    pack_incremental(&mut PackCache::default(), input)
}

// The stage tables of a scene, one section per artifact stage the rig enables.
pub fn pack_stages(input: &SceneInput) -> Result<scene::Stages, Error> {
    stages_with(&mut PackCache::default(), input)
}

// The stage tables of a scene with the cached parts of `cache` that still match it.
pub(crate) fn stages_with(cache: &mut PackCache, input: &SceneInput) -> Result<scene::Stages, Error> {
    stages_of(cache, &input.rig, &input.emitters, input.frame, input, None)
}

// The sections of scene::Stages by the name of the stage that draws them (STAGE_ORDER of host/web/gpu/artifacts/registry.js; "contamination" is the lens contamination).
pub const POST_STAGES: [&str; 4] = ["starburst", "glare", "contamination", "edgeScatter"];

// `rig` with the section of post stage `name` enabled at gain 1; the lens contamination keeps its switches and takes gain 1.
pub fn post_rig(rig: &Rig, name: &str) -> Rig {
    let mut r = rig.clone();
    match name {
        "starburst" => {
            r.starburst.enabled = true;
            r.starburst.gain = 1.0;
        }
        "glare" => {
            r.glare.enabled = true;
            r.glare.gain = 1.0;
        }
        "contamination" => r.contamination.gain = 1.0,
        "edgeScatter" => {
            let section = r.extra.entry("edgeScatter").or_insert_with(|| json!({}));
            if let Some(m) = section.as_object_mut() {
                m.insert("enabled".into(), json!(true));
                m.insert("gain".into(), json!(1.0));
            }
        }
        _ => {}
    }
    r
}

// The tables a playback cache capture draws the post stages `names` from (mode "cache"): each stage's section packed from the rig with that section enabled at gain 1.
// A section is None when its stage is not asked for, or when the rig already has it enabled at gain 1, so the scene's own tables are the ones to draw.
pub fn capture_stages(cache: &mut PackCache, input: &SceneInput, names: &[&str]) -> Result<scene::Stages, Error> {
    let mut out = scene::Stages::default();
    for name in POST_STAGES {
        if !names.contains(&name) {
            continue;
        }
        let rig = post_rig(&input.rig, name);
        if rig == input.rig {
            continue;
        }
        let st = stages_of(cache, &rig, &input.emitters, input.frame, input, Some(name))?;
        match name {
            "starburst" => out.starburst = st.starburst,
            "glare" => out.glare = st.glare,
            "contamination" => out.dust = st.dust,
            _ => out.edge_scatter = st.edge_scatter,
        }
    }
    Ok(out)
}

// The sensor stage tables a playback cache entry is presented with: the scene's rig with the entry's emitters at the flicker gain of the entry's frame.
pub fn present_stages(cache: &mut PackCache, input: &SceneInput, emitters: &[lensed_core::Emitter], frame: u32) -> Result<scene::Stages, Error> {
    stages_of(cache, &input.rig, emitters, frame, input, Some("sensorStage"))
}

// The stage tables of `rig` and `emitters` at frame number `frame`, with the plate and options of `input`; with `only`, the section of that stage alone.
fn stages_of(
    cache: &mut PackCache,
    rig: &Rig,
    scene_emitters: &[lensed_core::Emitter],
    frame: u32,
    input: &SceneInput,
    only: Option<&str>,
) -> Result<scene::Stages, Error> {
    // The tables of one stage, for a capture or a present, are drawn from at once: nothing in them waits for a job of the host.
    let deferred = (cache.starburst.deferred, cache.lens_blur.deferred, cache.glare.deferred, cache.contamination.deferred);
    cache.starburst.deferred = deferred.0 && only.is_none();
    cache.lens_blur.deferred = deferred.1 && only.is_none();
    cache.glare.deferred = deferred.2 && only.is_none();
    cache.contamination.deferred = deferred.3 && only.is_none();
    let stages = stages_with_only(cache, rig, scene_emitters, frame, input, only);
    (cache.starburst.deferred, cache.lens_blur.deferred, cache.glare.deferred, cache.contamination.deferred) = deferred;
    stages
}

fn stages_with_only(
    cache: &mut PackCache,
    rig: &Rig,
    scene_emitters: &[lensed_core::Emitter],
    frame: u32,
    input: &SceneInput,
    only: Option<&str>,
) -> Result<scene::Stages, Error> {
    let want = |name: &str| only.is_none_or(|o| o == name);
    let _all = profile::span("pack.stages");
    let span = profile::span("pack.stages.emitters");
    let lambdas = wavelength_samples(rig.render.wavelengths as usize);
    // Every stage reads the emitters placed on their picture positions and with the frame's flicker gain applied, as the trace does (trace_with).
    let placed = crate::placement::placed_emitters(&mut cache.placement, rig, input, scene_emitters)?;
    let emitters = flicker_emitters(rig, &placed, frame as f64);
    // The untraced stages take the emitters' light past the lens hood (hoodScaledEmitters in core/rig.js); the edge scatter and the field dependent starburst trace through the hood and take the emitters as they are.
    let past_hood: Vec<_> = emitters
        .iter()
        .map(|e| {
            let f = rig.lens.hood_pass_fraction(&e.dir);
            let mut e = e.clone();
            if f != 1.0 {
                e.radiance = [e.radiance[0] * f, e.radiance[1] * f, e.radiance[2] * f];
            }
            e
        })
        .collect();
    let ctx = StageContext {
        rig,
        emitters: &past_hood,
        lambdas: &lambdas,
        layer_size: [rig.sensor.cols, rig.sensor.rows],
        pattern_size: pattern_drawn_size(rig),
        frame,
        plate: input.plate.as_ref(),
        images: &input.images,
        wave_fades: None,
    };
    let traced = StageContext { emitters: &emitters, ..ctx };
    // A draft keeps the starburst at the full rig's wavelengths (PackOptions::starburst_wavelengths).
    let starburst_lambdas = input.options.starburst_wavelengths.map(|n| wavelength_samples(n as usize));
    let starburst_ctx = if rig.starburst.field_dependent { traced } else { ctx };
    let starburst_ctx = match &starburst_lambdas {
        Some(l) => StageContext { lambdas: l, ..starburst_ctx },
        None => starburst_ctx,
    };
    span.end();
    // The wave images pack first: the starburst draws only the far field the wave image of an emitter leaves out (stages::wave::pack).
    let span = profile::span("pack.stages.wave");
    let (wave, fades) = if (want("wave") || want("starburst")) && (input.options.wave || rig.render.wave_image) && (rig.render.primary || rig.sensor.bloom.enabled) {
        let plate_primary = rig.render.primary_source != "emitters" && input.plate.is_some();
        // The wave image traces through the hood, the rims, and the walls, so it takes the emitters as they are, as the direct path's meshes do.
        stages::wave::pack(&traced, &mut cache.wave, plate_primary)?
    } else {
        (None, vec![])
    };
    let wave = if want("wave") { wave } else { None };
    span.end();
    let starburst_ctx = StageContext { wave_fades: (!fades.is_empty()).then_some(&fades[..]), ..starburst_ctx };
    // Each stage packs in a span of its own, in the order of scene::Stages.
    let span = profile::span("pack.stages.starburst");
    let starburst = if want("starburst") && rig.starburst.enabled {
        Some(stages::starburst::pack_cached(&starburst_ctx, &mut cache.starburst)?)
    } else {
        // A scene without the starburst waits for no texture.
        if only.is_none() {
            cache.starburst.wait_for_nothing();
        }
        None
    };
    span.end();
    let span = profile::span("pack.stages.contamination");
    let dust = if want("contamination") && contamination_active(rig) {
        cache.contamination.plate_generation = cache.plate_generation;
        Some(stages::contamination::pack_cached(&ctx, &mut cache.contamination)?)
    } else {
        // A scene without the lens contamination waits for no model.
        if only.is_none() {
            cache.contamination.pending = None;
        }
        None
    };
    span.end();
    let span = profile::span("pack.stages.glare");
    let glare = if want("glare") && rig.glare.enabled {
        // The glare takes the light the lens contamination lets through, so the contamination packs first.
        // A capture or a present packs this stage alone; transmitted_for then builds the contamination model when the cache lacks it.
        let transmitted = cache.contamination.transmitted_for(&ctx)?;
        stages::glare::pack_cached(&ctx, &mut cache.glare, transmitted)?
    } else {
        // A scene without the glare waits for no kernel.
        if only.is_none() {
            cache.glare.pending = None;
        }
        None
    };
    span.end();
    let span = profile::span("pack.stages.sensorStage");
    let sensor_stage = if want("sensorStage") && (rig.sensor.bloom.enabled || rig.sensor.halation.enabled) {
        let transmitted = cache.contamination.transmitted_for(&ctx)?;
        Some(stages::sensor_stage::pack_cached(&ctx, transmitted, &mut cache.halation)?)
    } else {
        None
    };
    span.end();
    let span = profile::span("pack.stages.sensorDust");
    let sensor_dust = if want("sensorDust") && rig.sensor.dust.enabled { Some(stages::sensor_dust::pack(&ctx)?) } else { None };
    span.end();
    let span = profile::span("pack.stages.lensBlur");
    let lens_blur = if want("lensBlur") && rig.lens_blur.enabled {
        stages::lens_blur::pack_cached(&ctx, &mut cache.lens_blur)?
    } else {
        // A scene without the lens blur waits for no atlas.
        if only.is_none() {
            cache.lens_blur.pending = None;
        }
        None
    };
    span.end();
    let span = profile::span("pack.stages.response");
    let response = if want("response") && response_active(rig) { Some(stages::response::pack_cached(&ctx, &mut cache.grain)?) } else { None };
    span.end();
    let span = profile::span("pack.stages.edgeScatter");
    let edge_scatter = if want("edgeScatter") { stages::edge_scatter::pack_cached(&traced, &mut cache.edge_scatter)? } else { None };
    span.end();
    let span = profile::span("pack.stages.depthOfField");
    let depth_of_field = match (dof_source(rig, input), want("depthOfField") && rig.depth_of_field.enabled) {
        (Some(p), true) => {
            let mut section = dof_section(cache, input, &p)?;
            // With depthOfField.extendEdges the packed plate holds `e` more pixels on each side, so its center moves by e.
            let e = dof_plate_extension(cache, input, &p)? as f64;
            section.cx += e;
            section.cy += e;
            Some(section)
        }
        _ => None,
    };
    span.end();
    Ok(scene::Stages { starburst, glare, dust, sensor_stage, sensor_dust, lens_blur, response, edge_scatter, wave, depth_of_field })
}

// The paths of a rig's field table (None for the direct path, then every ghost in enumeration order) and its probe context, as trace_with derives them.
pub fn field_setup(rig: &Rig) -> Result<(Vec<Option<lensed_core::GhostPath>>, FieldContext), Error> {
    let lens = &rig.lens;
    if lens.surfaces.is_empty() {
        return Err(Error::new("pack: the lens has no surfaces"));
    }
    let para = paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM)?;
    let ghost_list = if rig.ghosts.max_reflections >= 2 { enumerate_ghosts(lens, rig.ghosts.max_reflections) } else { vec![] };
    let mut paths = vec![None];
    paths.extend(ghost_list.iter().map(|g| Some(g.path())));
    let ctx = FieldContext {
        entrance_z: para.entrance_pupil_z,
        start_z: -2.0 * lens.surfaces[0].semi_diameter,
        sensor_z: rig.sensor.z.mm(),
        lambda_nm: AUTO_FOCUS_LAMBDA_NM,
        iris_radius: lensed_core::lens_iris_scale(lens, &para, rig.iris.f_number),
        sensor: [rig.sensor.width, rig.sensor.height],
    };
    Ok((paths, ctx))
}

// The packed scene without its stage tables: the lens tables, paths, emitters, meshes, uniforms, and plate.
pub fn pack_trace(input: &SceneInput) -> Result<PackedScene, Error> {
    trace_with(&mut PackCache::default(), input)
}

// The packed scene without its stage tables, with the cached parts of `cache` that still match the scene.
pub(crate) fn trace_with(cache: &mut PackCache, input: &SceneInput) -> Result<PackedScene, Error> {
    let _all = profile::span("pack.trace");
    let rig = &input.rig;
    let lens = &rig.lens;
    if lens.surfaces.is_empty() {
        return Err(Error::new("pack: the lens has no surfaces"));
    }
    let span = profile::span("pack.trace.paraxial");
    let lambdas = wavelength_samples(rig.render.wavelengths as usize);
    let para = paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM)?;
    let efl = para.efl.abs();
    let iris_scale = lensed_core::lens_iris_scale(lens, &para, rig.iris.f_number);
    let pupil_area = para.entrance_pupil_radius * para.entrance_pupil_radius * iris_area(&rig.iris, iris_scale);
    let sensor_z = rig.sensor.z.mm();
    let sd0 = lens.surfaces[0].semi_diameter;
    let start_z = -2.0 * sd0;

    span.end();
    // Paths: the direct path, then every ghost of the rig in enumeration order, each with its encounter codes.
    let span = profile::span("pack.trace.paths");
    let ghost_list = if rig.ghosts.max_reflections >= 2 { enumerate_ghosts(lens, rig.ghosts.max_reflections) } else { vec![] };
    let mut paths = vec![None];
    paths.extend(ghost_list.iter().map(|g| Some(g.path())));
    let mut codes: Vec<u32> = vec![];
    let mut ranges: Vec<(u32, u32)> = vec![];
    // The iris edge blur of each path (ghosts.edgeDiffraction), word 2 of the path table, and its flags, word 3: PATH_WAVY for a wall path off a wall with waviness.
    let mut blurs: Vec<f64> = vec![];
    let mut flags: Vec<u32> = vec![];
    for p in &paths {
        let enc = encode_encounters(&encounter_sequence(lens, p.as_ref())?);
        ranges.push((codes.len() as u32, enc.len() as u32));
        let wavy = p.as_ref().and_then(|p| p.wall_at).and_then(|n| lens.wall_list().get(n)).is_some_and(lensed_core::wallsurface::has_waviness);
        flags.push(if wavy { crate::meshes::PATH_WAVY } else { 0 });
        codes.extend(enc);
        blurs.push(if rig.ghosts.edge_diffraction {
            lensed_core::ghosts::ghost_iris_blur(lens, p.as_ref(), AUTO_FOCUS_LAMBDA_NM).map_err(|e| Error::new(e.to_string()))?
        } else {
            0.0
        });
    }
    // A wall path draws into the barrel layer, so its gain also carries the barrel's (lens.barrel.gain).
    let barrel_gain = lens.barrel_gain();
    let ghosts: Vec<GhostInfo> = ghost_list
        .iter()
        .enumerate()
        .map(|(k, g)| {
            let o = rig.ghosts.overrides.get(&g.id);
            let layer_gain = if lensed_core::ghosts::is_wall_ghost_id(&g.id) { barrel_gain } else { 1.0 };
            GhostInfo {
                id: g.id.clone(),
                path_index: k + 1,
                enabled: o.and_then(|o| o.enabled) != Some(false),
                gain: o.and_then(|o| o.gain).unwrap_or(1.0) * layer_gain,
                tint: o.and_then(|o| o.tint).unwrap_or([1.0; 3]),
            }
        })
        .collect();

    span.end();
    let ctx = FieldContext {
        entrance_z: para.entrance_pupil_z,
        start_z,
        sensor_z,
        lambda_nm: AUTO_FOCUS_LAMBDA_NM,
        iris_radius: iris_scale,
        sensor: [rig.sensor.width, rig.sensor.height],
    };
    let span = profile::span("pack.trace.field");
    cache.set_field(lens, rig.ghosts.max_reflections, paths, ctx);
    span.end();

    let (cols, rows) = (rig.sensor.cols, rig.sensor.rows);
    let ghost_size = ghost_layer_size(rig);
    // The ghost meshes are placed on the layer the ghosts are drawn into, render.flareOutput of the ghost layer.
    let ghost_drawn = ghost_drawn_size(rig);
    let pixel_size = [rig.sensor.width / cols as f64, rig.sensor.height / rows as f64];
    let state = RigState {
        rig,
        cull_exposure: rig.render.exposure + input.options.cull_headroom,
        lambdas: &lambdas,
        efl,
        image_scale: {
            let [across, down] = lensed_core::sensor::image_scale(rig, Some(rig.sources.assumed_distance_mm))?;
            [across.abs(), down.abs()]
        },
        pupil_area,
        iris_scale,
        grid_size: rig.ghosts.grid_size,
        culled_grid_size: rig.ghosts.culled_grid_size.min(rig.ghosts.grid_size),
        pixel_area: pixel_size[0] * pixel_size[1],
        pixel_pitch: (pixel_size[0] * pixel_size[1]).sqrt(),
        ghost_pixel_area: (rig.sensor.width / ghost_drawn[0] as f64) * (rig.sensor.height / ghost_drawn[1] as f64),
        ghosts: &ghosts,
        rgb_weights: spectral_rgb_weights(&lambdas, WorkingSpace::Rec709),
        wave: input.options.wave || rig.render.wave_image,
    };
    let plate = input.plate.as_ref();
    let plate_primary = rig.render.primary_source != "emitters" && plate.is_some();
    let span = profile::span("pack.trace.plateCompare");
    cache.set_plate(plate);
    span.end();
    // An emitter that comes from a picture position in the plate is placed so its direct image lands there (crate::placement).
    let span = profile::span("pack.trace.placement");
    let placed = crate::placement::placed_emitters(&mut cache.placement, rig, input, &input.emitters)?;
    span.end();
    // The frame's flicker gain (rig.flicker, lensed_core::flicker) scales each emitter's radiance before anything is drawn.
    let emitters = flicker_emitters(rig, &placed, input.frame as f64);
    let span = profile::span("pack.trace.meshes");
    let meshes = cache.meshes(&state, &emitters, plate, plate_primary)?;
    span.end();
    // While probes are still out, the meshes the scene may come to hold: one per path, emitter, and wavelength.
    let expected =
        if cache.probes_out() { (ghosts.len() + 1).saturating_mul(emitters.len()).saturating_mul(lambdas.len()).min(u32::MAX as usize) as u32 } else { 0 };

    let enabled = scene::Enabled {
        starburst: rig.starburst.enabled,
        glare: rig.glare.enabled,
        lens_blur: rig.lens_blur.enabled,
        contamination: contamination_active(rig),
        bloom: rig.sensor.bloom.enabled,
        halation: rig.sensor.halation.enabled,
        sensor_dust: rig.sensor.dust.enabled,
        response: response_active(rig),
        edge_scatter: edge_scatter_active(rig),
        depth_of_field: rig.depth_of_field.enabled && dof_source(rig, input).is_some(),
    };

    let mut source = match &input.source {
        Value::Object(m) => m.clone(),
        _ => serde_json::Map::new(),
    };
    source.insert("rigName".into(), json!(rig.name));
    source.entry("generator").or_insert(json!("lensed-pack"));

    let span = profile::span("pack.trace.plate");
    let plate_section = match plate {
        None => None,
        Some(p) => Some(scene::Plate {
            width: p.width,
            height: p.height,
            rgba: SharedBlob(cache.plate_rgba(p, plate_rgba)),
            invalid_uv: INVALID_UV as f32,
            maps: if rig.render.primary_source == "relensed" { Some(plate_maps(rig)?) } else { None },
        }),
    };
    span.end();
    let span = profile::span("pack.trace.tables");

    let mut out = PackedScene {
        format: PACKED_FORMAT.into(),
        version: PACKED_VERSION,
        source: Value::Object(source),
        frame: input.frame,
        layer_format: "rgba32float".into(),
        ghost_pre_scale: 1.0,
        sensor: scene::Sensor { cols, rows, width_mm: rig.sensor.width, height_mm: rig.sensor.height, z: sensor_z },
        ghost_layer: scene::Size { cols: ghost_size[0], rows: ghost_size[1] },
        pattern_layer: scene::Size { cols: pattern_layer_size(rig)[0], rows: pattern_layer_size(rig)[1] },
        render: scene::Render {
            primary: rig.render.primary,
            ghosts: rig.render.ghosts,
            primary_source: rig.render.primary_source.clone(),
            exposure: rig.render.exposure,
            ghost_scale: rig.render.ghost_scale,
            wavelengths: rig.render.wavelengths,
            flare_tint: rig.render.flare_tint.factor(),
            flare_output: rig.render.flare_output,
            plate_effects_output: rig.render.plate_effects_output,
            output_filter: rig.render.output_filter.clone(),
        },
        flare_drawn: {
            let pattern = pattern_drawn_size(rig);
            (ghost_drawn != ghost_size || pattern != pattern_layer_size(rig)).then_some(scene::FlareDrawn {
                ghost: scene::Size { cols: ghost_drawn[0], rows: ghost_drawn[1] },
                pattern: scene::Size { cols: pattern[0], rows: pattern[1] },
            })
        },
        plate_drawn: {
            let p = plate_effects_size(rig);
            (p != [cols, rows]).then_some(scene::Size { cols: p[0], rows: p[1] })
        },
        enabled,
        sensor_dust_display: rig.sensor.dust.display.clone(),
        paraxial: scene::Paraxial {
            efl,
            entrance_pupil_z: para.entrance_pupil_z,
            entrance_pupil_radius: para.entrance_pupil_radius,
            start_z,
            iris_scale,
            pupil_area,
        },
        iris: scene::Iris { blades: rig.iris.blades, rotation: rig.iris.rotation, roundness: rig.iris.roundness, f_number: rig.iris.f_number },
        wavelengths: lambdas.clone(),
        trace: scene::Trace {
            surfaces: Blob(padded16(pack_surfaces(lens))),
            media: Blob(padded16(pack_media(lens, &lambdas)?)),
            encounters: Blob(padded16(u32_bytes(&codes))),
            waves: Blob(padded16(f64_as_f32_bytes(&lambdas))),
            lens_info: Blob(padded16(pack_lens_info(lens, lambdas.len(), sensor_z))),
            surface_count: lens.surfaces.len() as u32,
        },
        paths: scene::Paths {
            table: Blob(path_table(&ranges, &blurs, &flags)),
            ghosts: ghosts.iter().map(|g| scene::Ghost { id: g.id.clone(), path: g.path_index as u32, enabled: g.enabled }).collect(),
        },
        grid: scene::Grid { grid_size: rig.ghosts.grid_size, culled_grid_size: rig.ghosts.culled_grid_size.min(rig.ghosts.grid_size) },
        emitters: scene::Emitters { count: input.emitters.len() as u32, table: Blob(meshes.emitters), kernels: Blob(meshes.kernels) },
        meshes: scene::Meshes {
            count: meshes.count,
            primary: meshes.primary,
            coarse: meshes.coarse,
            table: Blob(meshes.meshes),
            ranges: meshes.ranges,
            expected,
        },
        uniforms: scene::Uniforms { grid_params: Blob(vec![]), iris_params: Blob(vec![]) },
        plate: plate_section,
        depth_plate: match (dof_source(rig, input), rig.depth_of_field.enabled) {
            (Some(p), true) => {
                // With depthOfField.useDepth off the plate is its flat composite at depthOfField.flatDepthMm (stages::depth_of_field::flat_plate), which has no depth edges to fill.
                let flat = (!rig.depth_of_field.use_depth).then_some(rig.depth_of_field.flat_depth_mm);
                // With depthOfField.fill a one layer plate takes its fill layer (stages::depth_fill) at the blur slope of the frame's size.
                let fill = if rig.depth_of_field.fill && flat.is_none() {
                    let g = stages::depth_of_field::DofGeometry { out: plate_effects_size(rig), plate: p.size(), overscan: rig.depth_of_field.plate_overscan };
                    Some(stages::depth_of_field::dof_fill_slope(rig, &g)?)
                } else {
                    None
                };
                let extend = dof_plate_extension(cache, input, &p)?;
                let distortion = if rig.depth_of_field.compensate_distortion { Some(dof_distortion(cache, input, &p, extend)?) } else { None };
                Some(cache.depth_plate(&p, fill, flat, extend, distortion.as_deref())?)
            }
            _ => None,
        },
        stages: scene::Stages::default(),
        variants: Default::default(),
    };
    out.uniforms = scene::Uniforms { grid_params: Blob(grid_params(&out)), iris_params: Blob(iris_params(&out)) };
    span.end();
    Ok(out)
}

// The depth of field section of a scene's DofSource before its plate extension, kept in cache.depth_of_field.
// The frame is rendered at the size the plate effects are drawn at (render.plateEffectsOutput) and upsampled to the sensor size by the engine.
fn dof_section(cache: &mut PackCache, input: &SceneInput, p: &DofSource) -> Result<scene::DepthOfField, Error> {
    let rig = &input.rig;
    let g = stages::depth_of_field::DofGeometry { out: plate_effects_size(rig), plate: p.size(), overscan: rig.depth_of_field.plate_overscan };
    let key = (input.images.stamp_contamination(crate::incremental::depth_of_field_key(rig)), g.out, g.plate, g.overscan.to_bits());
    let section = cache.depth_of_field.entry(key, || {
        let shot = stages::depth_of_field::dof_shot(rig)?;
        let mut section = stages::depth_of_field::dof_frame(rig, &shot, &g)?;
        section.dust = stages::depth_of_field::dof_dust(rig, &input.images)?;
        Ok(section)
    })?;
    Ok(section.clone())
}

// The direction map of depthOfField.compensateDistortion of a scene's DofSource extended `extend` pixels past each edge (stages::depth_of_field::dof_distortion), kept in cache.distortion.
fn dof_distortion(cache: &mut PackCache, input: &SceneInput, p: &DofSource, extend: u32) -> Result<std::sync::Arc<stages::depth_of_field::DofDistortion>, Error> {
    let rig = &input.rig;
    let g = stages::depth_of_field::DofGeometry { out: plate_effects_size(rig), plate: p.size(), overscan: rig.depth_of_field.plate_overscan };
    let section = dof_section(cache, input, p)?;
    let key = (crate::incremental::depth_of_field_key(rig), g.out, g.plate, g.overscan.to_bits(), extend);
    let m = cache.distortion.entry(key, || Ok(std::sync::Arc::new(stages::depth_of_field::dof_distortion(rig, &section, &g, extend)?)))?;
    Ok(m.clone())
}

// The pixels the packed depth plate extends past each edge: stages::depth_of_field::dof_edge_extension of its section and output size with depthOfField.extendEdges, else 0.
// With depthOfField.useDepth off every pixel of the packed plate lies at depthOfField.flatDepthMm, so its range of inverse depths is that one depth.
fn dof_plate_extension(cache: &mut PackCache, input: &SceneInput, p: &DofSource) -> Result<u32, Error> {
    let dof = &input.rig.depth_of_field;
    if !dof.extend_edges {
        return Ok(0);
    }
    let range = match p {
        _ if !dof.use_depth => {
            let q = if dof.flat_depth_mm.is_finite() && dof.flat_depth_mm > 0.0 { 1000.0 / dof.flat_depth_mm } else { 0.0 };
            [q, q]
        }
        DofSource::Layers(l) => cache.depth_range(l),
        DofSource::Plate(_) => return Err(Error::new("depthOfField: a plate without depth layers is imaged only with useDepth off")),
    };
    let section = dof_section(cache, input, p)?;
    Ok(stages::depth_of_field::dof_edge_extension(&input.rig, &section, plate_effects_size(&input.rig), range, p.size()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::f32_bytes;

    #[test]
    fn plate_rgba_matches_a_value_by_value_expansion() {
        for (w, h) in [(1, 1), (7, 3), (131, 97)] {
            let n = w * h;
            let mut data: Vec<f32> = (0..n * 3).map(|i| (i as f32 * 0.731).sin() * 1e4).collect();
            data[0] = -0.0;
            data[n * 3 - 1] = f32::NAN;
            let p = PlateImage { width: w as u32, height: h as u32, data };
            let mut rgba = vec![0.0f32; n * 4];
            for i in 0..n {
                rgba[i * 4..i * 4 + 3].copy_from_slice(&p.data[i * 3..i * 3 + 3]);
            }
            assert_eq!(plate_rgba(&p), f32_bytes(&rgba), "{w} by {h}");
        }
    }

    // A scene of the default rig with one emitter off axis.
    fn one_emitter(rig: Rig) -> SceneInput {
        let e: lensed_core::Emitter =
            serde_json::from_value(json!({ "dir": [0.05, 0.02, -0.9985], "distanceMm": 1e9, "radiance": [2e4, 1.5e4, 1e4], "angularRadius": 0.004 })).unwrap();
        SceneInput { rig, emitters: vec![e], plate: None, depth_plate: None, frame: 3, source: Value::Null, options: Default::default(), images: Default::default() }
    }

    #[test]
    fn capture_stages_are_the_sections_at_gain_one() {
        let mut rig = Rig::default_normalized();
        rig.starburst.enabled = true;
        rig.starburst.gain = 1.0;
        rig.glare.enabled = false;
        rig.glare.gain = 0.25;
        let unit = pack_stages(&one_emitter(post_rig(&rig, "glare"))).unwrap();
        let input = one_emitter(rig.clone());
        let cap = capture_stages(&mut PackCache::default(), &input, &["starburst", "glare"]).unwrap();
        // The starburst is already enabled at gain 1, so the scene's own tables serve.
        assert!(cap.starburst.is_none());
        let (a, b) = (cap.glare.expect("glare section"), unit.glare.expect("glare section"));
        assert_eq!((a.params.0, a.halos.0, a.count), (b.params.0, b.halos.0, b.count));
        assert!(cap.dust.is_none() && cap.edge_scatter.is_none() && cap.sensor_stage.is_none() && cap.response.is_none());
        // A stage that is not asked for is left out.
        assert!(capture_stages(&mut PackCache::default(), &input, &["starburst"]).unwrap().glare.is_none());
        rig.starburst.gain = 0.5;
        let half = capture_stages(&mut PackCache::default(), &one_emitter(rig), &["starburst"]).unwrap().starburst.expect("starburst section");
        let full = pack_stages(&input).unwrap().starburst.expect("starburst section");
        assert_eq!(half.billboards.0, full.billboards.0);
    }

    #[test]
    fn present_stages_take_the_entry_emitters() {
        let mut rig = Rig::default_normalized();
        rig.sensor.halation.enabled = true;
        let input = one_emitter(rig.clone());
        let mut other = input.clone();
        other.emitters[0].dir = [0.0, 0.0, -1.0];
        let st = present_stages(&mut PackCache::default(), &other, &input.emitters, input.frame).unwrap();
        let own = pack_stages(&input).unwrap().sensor_stage.expect("sensor stage section").halation.expect("halation");
        let h = st.sensor_stage.expect("sensor stage section").halation.expect("halation");
        assert_eq!((h.splats.0, h.count), (own.splats.0, own.count));
        assert!(st.starburst.is_none() && st.glare.is_none() && st.response.is_none() && st.sensor_dust.is_none());
    }
}
