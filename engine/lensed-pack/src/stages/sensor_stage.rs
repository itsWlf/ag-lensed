// Sensor stage tables: bloom parameters and halation splats (core/sensorstage.js).
// The stage draws at the sensor size (ctx.layer_size) with preScale 1, as in an export.

use lensed_core::rig::AUTO_FOCUS_LAMBDA_NM;
use lensed_core::{paraxial_trace, Emitter, Rig};

use crate::bytes::{padded16, Words};
use crate::optics::{chief_ray_image, normalize3, plate_holds, source_share};
use crate::scene::{self, Blob};
use crate::stages::StageContext;
use crate::Error;

// Halation splat kind, SPLAT_HALATION in core/sensorstage.js.
pub const SPLAT_HALATION: u32 = 1;

// The halation kernel reaches this many h beyond the emitter's image disk, HALATION_REACH in core/sensorstage.js.
pub const HALATION_REACH: f64 = 16.0;

// Side of the smallest bloom tile in sensor pixels, BLOOM_TILE in core/sensorstage.js.
pub const BLOOM_TILE: u32 = 2;

// Number of bloom tile sizes, BLOOM_TILE_LEVELS in core/sensorstage.js.
pub const BLOOM_TILE_LEVELS: u32 = 5;

// sensor.bloom.radiusPx is this many core scales at the threshold, BLOOM_CORE_SCALES in core/sensorstage.js.
pub const BLOOM_CORE_SCALES: f64 = 3.0;

// Reach of the bloom core in core scales, BLOOM_CORE_REACH in core/sensorstage.js.
pub const BLOOM_CORE_REACH: f64 = 10.0;

// Reach of the bloom tail in core scales, BLOOM_TAIL_REACH in core/sensorstage.js.
pub const BLOOM_TAIL_REACH: f64 = 32.0;

// The tail layer is this many times coarser than the sensor on each axis, BLOOM_TAIL_DOWNSAMPLE in core/sensorstage.js.
pub const BLOOM_TAIL_DOWNSAMPLE: u32 = 4;

// Largest number of midpoint samples per axis of a layer pixel, BLOOM_MAX_SUBSAMPLES in core/sensorstage.js.
pub const BLOOM_MAX_SUBSAMPLES: u32 = 8;

// Byte sizes of the Splat and BloomParams structs in kernels/sensor.wgsl.
const SPLAT_BYTES: usize = 48;
const BLOOM_PARAMS_BYTES: usize = 64;

// The pre-scale of an export draw.
const PRE_SCALE: f64 = 1.0;

// Math.max of two numbers, which is NaN when either is.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

// A halation splat of sensorStageSplats in core/sensorstage.js.
#[derive(Clone, Copy, Debug)]
struct Splat {
    x: f64,
    y: f64,
    rho: f64,
    scale: f64,
    support: f64,
    norm: f64,
    color: [f64; 3],
}

// Sensor stage geometry for a layer of cols by rows pixels, sensorStageGeometry in core/sensorstage.js: the efl and the halation scale h in mm.
struct Geometry {
    efl: f64,
    halation_scale: f64,
}

fn geometry(rig: &Rig, cols: u32, rows: u32) -> Result<Geometry, Error> {
    let s = &rig.sensor;
    let efl = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?.efl.abs();
    let pixel_mm = ((s.width / cols as f64) * (s.height / rows as f64)).sqrt();
    Ok(Geometry { efl, halation_scale: s.halation.radius_px * pixel_mm })
}

// k = omega * cos(theta) * efl^2 for an emitter, or 0 for an emitter behind the lens, emitterFactor in core/sensorstage.js.
fn emitter_factor(rig: &Rig, e: &Emitter, efl: f64) -> f64 {
    let dir = normalize3(e.dir);
    if !(dir[2] < 0.0) {
        return 0.0;
    }
    let s = &rig.sensor;
    let pixel_area = (s.width / s.cols as f64) * (s.height / s.rows as f64);
    let a = if e.angular_radius > 0.0 { e.angular_radius } else { 0.0 };
    let omega = if a > 0.0 { 2.0 * std::f64::consts::PI * (1.0 - a.cos()) } else { pixel_area / (efl * efl) };
    omega * -dir[2] * efl * efl
}

// The renormalization of the halation point kernel to its support, supportNorm in core/sensorstage.js.
fn support_norm() -> f64 {
    (1.0 + HALATION_REACH * HALATION_REACH) / (HALATION_REACH * HALATION_REACH)
}

// The halation splats of the emitters for a layer of cols by rows pixels, sensorStageSplats in core/sensorstage.js.
// A splat carries the light the source puts on the sensor near its image: the share its direct path delivers times the share the lens contamination lets through (`transmitted`), or all of it for a source the plate holds (optics::source_share); the starburst, the glare, and the contamination redistribute that light around the image.
fn halation_splats(rig: &Rig, emitters: &[Emitter], cols: u32, rows: u32, plate_loaded: bool, transmitted: f64) -> Result<Vec<Splat>, Error> {
    let mut delivered = std::collections::HashMap::new();
    let geo = geometry(rig, cols, rows)?;
    let s = &rig.sensor;
    let mut out = vec![];
    let hw = 0.5 * s.width;
    let hh = 0.5 * s.height;
    let ha = &s.halation;
    for e in emitters {
        let radiance = e.radiance;
        if radiance[0] <= 0.0 && radiance[1] <= 0.0 && radiance[2] <= 0.0 {
            continue;
        }
        let k = emitter_factor(rig, e, geo.efl);
        if !(k > 0.0) {
            continue;
        }
        let Some(hit) = chief_ray_image(rig, e, AUTO_FOCUS_LAMBDA_NM)? else { continue };
        if !hit.x.is_finite() || !hit.y.is_finite() {
            continue;
        }
        let a = if e.angular_radius > 0.0 { e.angular_radius } else { 0.0 };
        let rho = geo.efl * a.tan();
        if hit.x.abs() - rho > hw || hit.y.abs() - rho > hh {
            continue;
        }
        let share = if plate_holds(rig, e, plate_loaded) { 1.0 } else { source_share(rig, e, plate_loaded, &mut delivered)? * transmitted };
        let color: [f64; 3] = std::array::from_fn(|c| ha.gain * ha.tint[c] * share * k * js_max(0.0, radiance[c]));
        if color.iter().any(|&c| c > 0.0) {
            out.push(Splat {
                x: hit.x,
                y: hit.y,
                rho,
                scale: geo.halation_scale,
                support: rho + HALATION_REACH * geo.halation_scale,
                norm: support_norm(),
                color,
            });
        }
    }
    Ok(out)
}

// The sensorSplats buffer: one Splat per splat, at least one, padded by createBufferWith.
fn splat_table(splats: &[Splat]) -> Vec<u8> {
    let stride = SPLAT_BYTES / 4;
    let mut w = Words::zeros(splats.len().max(1) * stride);
    for (k, sp) in splats.iter().enumerate() {
        let o = k * stride;
        w.fs(o, &[sp.x, sp.y, sp.rho, sp.scale]);
        w.fs(o + 4, &[sp.color[0] * PRE_SCALE, sp.color[1] * PRE_SCALE, sp.color[2] * PRE_SCALE, sp.support]);
        w.u(o + 8, SPLAT_HALATION);
        w.f(o + 9, sp.norm);
    }
    padded16(w.bytes())
}

// The BloomParams of one part (0 core, 1 tail) over a layer of `pixel` sensor pixels spanning `cover` sensor pixels.
fn bloom_params(b: &lensed_core::rig::Bloom, part: u32, pixel: u32, cover: [u32; 2]) -> Vec<u8> {
    let mut w = Words::zeros(BLOOM_PARAMS_BYTES / 4);
    w.f(0, cover[0] as f64);
    w.f(1, cover[1] as f64);
    w.f(2, b.threshold * PRE_SCALE);
    w.f(3, b.gain);
    w.f(4, b.radius_px);
    w.f(5, b.tail_exponent);
    w.f(6, if part == 0 { 1.0 - b.tail_fraction } else { b.tail_fraction });
    w.f(7, pixel as f64);
    w.u(8, part);
    w.u(9, BLOOM_TILE);
    w.u(10, BLOOM_MAX_SUBSAMPLES);
    w.f(11, BLOOM_CORE_SCALES);
    w.f(12, BLOOM_CORE_REACH);
    w.f(13, BLOOM_TAIL_REACH);
    w.u(14, BLOOM_TILE_LEVELS);
    w.bytes()
}

// The sensor_stage section of the packed scene: the bloom part when sensor.bloom is enabled and the halation part when sensor.halation is.
// `transmitted` is the share of the light the lens contamination lets through (halation_splats).
pub fn pack(ctx: &StageContext, transmitted: f64) -> Result<scene::SensorStage, Error> {
    pack_cached(ctx, transmitted, &mut HalationCache::default())
}

// What the halation part is keyed on: crate::incremental::halation_key, the emitters past the hood, the layer size, whether a plate is loaded, and the bits of the share the contamination screen passes.
type HalationKey = (Rig, Vec<Emitter>, [u32; 2], bool, u64);

// The halation parts of the last packs, by HalationKey.
pub type HalationCache = crate::incremental::Recent<HalationKey, scene::Halation>;

// As pack, taking the halation part from `cache` when its inputs match a kept one; the bloom part is a few parameters, built each time.
pub fn pack_cached(ctx: &StageContext, transmitted: f64, cache: &mut HalationCache) -> Result<scene::SensorStage, Error> {
    let rig = ctx.rig;
    let [width, height] = ctx.layer_size;
    let bloom = if rig.sensor.bloom.enabled {
        // encodeBloom: the core at the target's size, the tail over the BLOOM_TAIL_DOWNSAMPLE times coarser layer.
        let d = BLOOM_TAIL_DOWNSAMPLE;
        let b = &rig.sensor.bloom;
        Some(scene::Bloom {
            core: Blob(bloom_params(b, 0, 1, [width, height])),
            tail: Blob(bloom_params(b, 1, d, [width.div_ceil(d) * d, height.div_ceil(d) * d])),
        })
    } else {
        None
    };
    let halation = if rig.sensor.halation.enabled {
        let key = (crate::incremental::halation_key(rig), ctx.emitters.to_vec(), [width, height], ctx.plate.is_some(), transmitted.to_bits());
        let part = cache.entry(key, || {
            // encodeHalation: sensorParams holds the sensor size in mm.
            let splats = halation_splats(rig, ctx.emitters, width, height, ctx.plate.is_some(), transmitted)?;
            let mut params = Words::zeros(4);
            params.fs(0, &[rig.sensor.width, rig.sensor.height]);
            Ok(scene::Halation { params: Blob(params.bytes()), splats: Blob(splat_table(&splats)), count: splats.len() as u32 })
        })?;
        Some(part.clone())
    } else {
        None
    };
    Ok(scene::SensorStage { bloom, halation })
}
