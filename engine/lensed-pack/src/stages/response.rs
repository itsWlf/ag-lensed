// Sensor response stage tables: ResponseParams and the grain table (core/response.js).
// The params are those of an export draw: the scene's frame, unit layer gains, and ghost unscale 1.

use lensed_core::util::hypot2;
use lensed_core::Rig;

use crate::bytes::{f32_bytes, Words};
use crate::scene::{self, Blob};
use crate::stages::StageContext;
use crate::Error;

// Entries of the grain table per layer, GRAIN_TABLE_SIZE in core/response.js.
pub const GRAIN_TABLE_SIZE: usize = 65;

// Largest density of the grain table, GRAIN_MAX_DENSITY in core/response.js.
pub const GRAIN_MAX_DENSITY: f64 = 4.0;

// Midpoints per axis of the grain covariance integral, GRAIN_GRID in core/response.js.
pub const GRAIN_GRID: usize = 64;

// Largest adjacent pixel correlation the grain kernel uses, GRAIN_MAX_CORRELATION in core/response.js.
pub const GRAIN_MAX_CORRELATION: f64 = 0.7;

// Bits of ResponseParams.flags in kernels/response.wgsl, FLAG in core/response.js.
pub const FLAG_OLPF: u32 = 1;
pub const FLAG_MOSAIC: u32 = 2;
pub const FLAG_NOISE: u32 = 4;
pub const FLAG_SHOT: u32 = 8;
pub const FLAG_CLIP: u32 = 16;
pub const FLAG_HIGHLIGHTS: u32 = 32;
pub const FLAG_SHOULDER: u32 = 64;
pub const FLAG_GRAIN: u32 = 128;
pub const FLAG_MALVAR: u32 = 256;
pub const FLAG_AHD: u32 = 512;

// Byte size of ResponseParams in kernels/response.wgsl.
const PARAMS_BYTES: usize = 128;

// The channel index of each site of a pattern, two bits per site, packPattern in core/response.js.
fn pack_pattern(pattern: &str) -> Result<u32, Error> {
    let mut packed = 0;
    for (s, ch) in pattern.chars().take(4).enumerate() {
        let index = match ch {
            'r' => 0,
            'g' => 1,
            'b' => 2,
            _ => return Err(Error::new(format!("response: sensor.mosaic.pattern {pattern} is not a Bayer pattern"))),
        };
        packed |= index << (2 * s);
    }
    Ok(packed)
}

// The flags of ResponseParams, responseParams in core/response.js.
fn response_flags(rig: &Rig) -> u32 {
    let s = &rig.sensor;
    let (n, g, h) = (&s.noise, &s.grain, &s.highlights);
    let mut flags = 0;
    if s.olpf.enabled {
        flags |= FLAG_OLPF;
    }
    if s.mosaic.enabled {
        flags |= FLAG_MOSAIC;
    }
    if s.mosaic.demosaic == "malvar" {
        flags |= FLAG_MALVAR;
    }
    if s.mosaic.demosaic == "ahd" {
        flags |= FLAG_AHD;
    }
    if n.enabled {
        flags |= FLAG_NOISE;
    }
    if n.shot {
        flags |= FLAG_SHOT;
    }
    if h.enabled {
        flags |= FLAG_HIGHLIGHTS;
    }
    if h.enabled && h.clip {
        flags |= FLAG_CLIP;
    }
    if h.enabled && h.shoulder {
        flags |= FLAG_SHOULDER;
    }
    if g.enabled {
        flags |= FLAG_GRAIN;
    }
    flags
}

// ResponseParams for a frame on a cols by rows layer, responseParams in core/response.js.
// `has_plate` is the plate flag, the ghost unscale and layer gains are 1, as for an export, and the flare tint is the rig's (render.flareTint).
fn response_params(rig: &Rig, frame: u32, cols: u32, rows: u32, has_plate: bool) -> Result<Vec<u8>, Error> {
    let s = &rig.sensor;
    let (ps, n, g, h) = (&s.photosite, &s.noise, &s.grain, &s.highlights);
    let mut w = Words::zeros(PARAMS_BYTES / 4);
    // frameWord in core/response.js: the frame as an unsigned 32 bit word.
    let words = [cols, rows, response_flags(rig), pack_pattern(&s.mosaic.pattern)?, n.seed, g.seed, frame, has_plate as u32];
    for (i, &v) in words.iter().enumerate() {
        w.u(i, v);
    }
    // Each value is rounded to float32 by Math.fround and again by the Float32Array, which leaves it unchanged.
    let ghost_unscale = 1.0;
    let gains = [1.0, 1.0, 1.0];
    let tint = rig.render.flare_tint.factor();
    w.fs(
        8,
        &[
            0.5 * s.olpf.spacing_px,
            ps.electrons_per_unit,
            ps.full_well_electrons,
            ps.full_well_electrons / ps.electrons_per_unit,
            n.read_electrons,
            n.row_electrons,
            n.column_electrons,
            n.prnu,
            n.gain,
            h.desaturation,
            h.desaturation_start,
            h.shoulder_start,
            h.shoulder_white,
            g.gain,
            g.gamma,
            g.fog_density,
            g.toe,
            ghost_unscale,
            gains[0],
            gains[1],
            gains[2],
            tint[0],
            tint[1],
            tint[2],
        ],
    );
    Ok(w.bytes())
}

// Pixel pitch in micrometers of a cols by rows layer over the sensor, pixelPitchUm in core/response.js.
fn pixel_pitch_um(rig: &Rig, cols: u32, rows: u32) -> f64 {
    let s = &rig.sensor;
    1000.0 * ((s.width / cols as f64) * (s.height / rows as f64)).sqrt()
}

// The overlap area of two unit disks at distance d, over pi, diskOverlap in core/response.js.
fn disk_overlap(d: f64) -> f64 {
    if !(d < 2.0) {
        return 0.0;
    }
    let h = d / 2.0;
    (2.0 / std::f64::consts::PI) * (h.acos() - h * (1.0 - h * h).sqrt())
}

// F and rho of a layer of grain radius R pixels at each density, grainMoments in core/response.js.
fn grain_moments(r: f64, densities: &[f64]) -> Vec<(f64, f64)> {
    let m = GRAIN_GRID;
    let step = (4.0 * r) / m as f64;
    let tri = |s: f64| (1.0 - s.abs()).max(0.0);
    let mut beta = vec![];
    let mut t0 = vec![];
    let mut t1 = vec![];
    for j in 0..m {
        let ty = -2.0 * r + (j as f64 + 0.5) * step;
        for i in 0..m {
            let tx = -2.0 * r + (i as f64 + 0.5) * step;
            let b = disk_overlap(hypot2(tx, ty) / r);
            if !(b > 0.0) {
                continue;
            }
            beta.push(b);
            t0.push(tri(tx) * tri(ty) * step * step);
            t1.push(tri(tx - 1.0) * tri(ty) * step * step);
        }
    }
    densities
        .iter()
        .map(|&dens| {
            let d = dens.max(1e-6);
            let mut v0 = 0.0;
            let mut v1 = 0.0;
            for k in 0..beta.len() {
                let c = (beta[k] * d * std::f64::consts::LN_10).exp_m1();
                v0 += c * t0[k];
                v1 += c * t1[k];
            }
            (if dens > 0.0 { v0.sqrt() } else { 0.0 }, if v0 > 0.0 { v1 / v0 } else { 0.0 })
        })
        .collect()
}

// The tap t of the kernel [t, 1, t] with adjacent correlation rho, capped at GRAIN_MAX_CORRELATION, grainTap in core/response.js.
fn grain_tap(rho: f64) -> f64 {
    let r = GRAIN_MAX_CORRELATION.min(rho.max(0.0));
    if r > 0.0 {
        (1.0 - (1.0 - 2.0 * r * r).sqrt()) / (2.0 * r)
    } else {
        0.0
    }
}

// The grain table of a cols by rows layer, grainTable in core/response.js: per layer c and entry i, F at 2 (c * GRAIN_TABLE_SIZE + i) and the tap after it, as float32.
fn grain_table(rig: &Rig, cols: u32, rows: u32) -> Vec<u8> {
    let pitch = pixel_pitch_um(rig, cols, rows);
    let densities: Vec<f64> = (0..GRAIN_TABLE_SIZE).map(|i| (i as f64 * GRAIN_MAX_DENSITY) / (GRAIN_TABLE_SIZE - 1) as f64).collect();
    let mut data = vec![0.0f32; 3 * GRAIN_TABLE_SIZE * 2];
    for (c, &radius_um) in rig.sensor.grain.radius_um.iter().enumerate() {
        for (i, (f, rho)) in grain_moments(radius_um / pitch, &densities).into_iter().enumerate() {
            data[2 * (c * GRAIN_TABLE_SIZE + i)] = f as f32;
            data[2 * (c * GRAIN_TABLE_SIZE + i) + 1] = grain_tap(rho) as f32;
        }
    }
    f32_bytes(&data)
}

// The response section of the packed scene for the export draw on the primary layer.
// The plate flag is set when a plate is loaded and the relensed plate does not go to the primary layer; in an export, relensed mode puts it there.
pub fn pack(ctx: &StageContext) -> Result<scene::Response, Error> {
    pack_cached(ctx, &mut GrainCache::default())
}

// The grain tables of the last few grain settings packed, keyed on what a table reads: the bits of the three grain radii and of the pixel pitch.
pub type GrainCache = crate::incremental::Recent<[u64; 4], Vec<u8>>;

// As pack, building the grain table only when the grain radii or the pixel pitch differ from those `cache` holds it for.
pub fn pack_cached(ctx: &StageContext, cache: &mut GrainCache) -> Result<scene::Response, Error> {
    let rig = ctx.rig;
    let [cols, rows] = ctx.layer_size;
    let has_plate = ctx.plate.is_some() && rig.render.primary_source != "relensed";
    let radii = &rig.sensor.grain.radius_um;
    let key = [radii[0].to_bits(), radii[1].to_bits(), radii[2].to_bits(), pixel_pitch_um(rig, cols, rows).to_bits()];
    let table = cache.entry_of(key, 4, || Ok(grain_table(rig, cols, rows)))?.clone();
    Ok(scene::Response { params: Blob(response_params(rig, ctx.frame, cols, rows, has_plate)?), grain_table: Blob(table) })
}
