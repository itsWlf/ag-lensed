//! Field cutoff: which light paths of a lens survive at a field angle, how much of the pupil survives, and whether the survivors land on the sensor (core/cutoff.js).
//! Each path is probed at field angles FIELD_STEP_DEG apart, lazily, and probes are kept per table.
//! The lens is taken as rotationally symmetric, so a probe is traced for rays tilted along +x and rotated to any azimuth.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ghosts::enumerate_ghosts;
use crate::lens::{Lens, Surface, SurfaceType};
use crate::rig::{Rig, AUTO_FOCUS_LAMBDA_NM};
use crate::sensor::{paraxial_trace, ParaxialError};
use crate::trace::{encounter_sequence, medium_indices, propagate_to_z, trace_sequence, trace_sequence_with, Encounter, GhostPath, TraceError};
use crate::util::{hypot2, js_sign, FastMap};

/// Field angle between probes, in degrees.
pub const FIELD_STEP_DEG: f64 = 1.0;
/// Coarse probe samples along the meridional line.
pub const COARSE_LINE: usize = 96;
/// Coarse block samples, radial.
pub const COARSE_RADIAL: usize = 16;
/// Coarse block samples, tangential.
pub const COARSE_TANGENTIAL: usize = 8;
/// Fine probe samples, radial.
pub const FINE_RADIAL: usize = 20;
/// Fine probe samples, tangential.
pub const FINE_TANGENTIAL: usize = 10;
/// Ledger block of the direct path, radial, a uniform grid over the probed window for the rim loss ledger (`LEDGER_RADIAL`).
pub const LEDGER_RADIAL: usize = 64;
/// Ledger block of the direct path, tangential.
pub const LEDGER_TANGENTIAL: usize = 32;
// Times the fine block may grow when survivors touch its border.
const MAX_GROW: usize = 4;

/// Probe context: entrance pupil z, start plane z, sensor z, and wavelength (`fieldContext`), with the iris radius and sensor size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldContext {
    pub entrance_z: f64,
    pub start_z: f64,
    pub sensor_z: f64,
    pub lambda_nm: f64,
    /// min(1, (efl / (2 entrance pupil radius)) / iris.fNumber) in stop UV units.
    pub iris_radius: f64,
    /// Sensor width and height in millimeters.
    pub sensor: [f64; 2],
}

/// Probe context and iris opening of a normalized rig, with the expressions the renderer uses.
pub fn field_context(rig: &Rig) -> Result<FieldContext, ParaxialError> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let open_f = para.efl.abs() / (2.0 * para.entrance_pupil_radius);
    Ok(FieldContext {
        entrance_z: para.entrance_pupil_z,
        start_z: -2.0 * rig.lens.surfaces[0].semi_diameter,
        sensor_z: rig.sensor.z.mm(),
        lambda_nm: AUTO_FOCUS_LAMBDA_NM,
        iris_radius: (open_f / rig.iris.f_number).min(1.0),
        sensor: [rig.sensor.width, rig.sensor.height],
    })
}

/// The paths a rig renders: None for the direct path first, then each ghost of enumerate_ghosts when ghosts.maxReflections is 2 or more, with their ids.
pub fn rig_paths(rig: &Rig) -> (Vec<Option<GhostPath>>, Vec<Option<String>>) {
    let ghosts = if rig.ghosts.max_reflections >= 2 { enumerate_ghosts(&rig.lens, rig.ghosts.max_reflections) } else { vec![] };
    let mut paths = vec![None];
    let mut ids = vec![None];
    for g in ghosts {
        paths.push(Some(g.path()));
        ids.push(Some(g.id));
    }
    (paths, ids)
}

// Sag of a surface at its semi diameter, 0 for a flat or a stop (spheres only, as in the JavaScript).
fn rim_sag(surface: &Surface) -> f64 {
    if surface.kind != SurfaceType::Sphere || surface.radius == 0.0 {
        return 0.0;
    }
    let r = surface.radius;
    let sd = surface.semi_diameter.min(r.abs());
    r - js_sign(r) * (r * r - sd * sd).sqrt()
}

/// A block of probe samples: entrance plane coordinates, alive flags, stop radius, and sensor landing points.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeBlock {
    pub nr: usize,
    pub nt: usize,
    pub r0: f64,
    pub r1: f64,
    pub t0: f64,
    pub t1: f64,
    pub dr: f64,
    pub dt: f64,
    pub r: Vec<f64>,
    pub t: Vec<f64>,
    pub alive: Vec<bool>,
    pub stop_radius: Vec<f64>,
    pub sx: Vec<f64>,
    pub sy: Vec<f64>,
    /// Encounter index at which each sample left a surface's semi diameter, -1 for any other fate.
    pub rim: Vec<i32>,
    /// Stop radius at each sample's first stop crossing, NaN when it died before it.
    pub cross: Vec<f64>,
    /// For a wavy wall path, the least and largest landing distance from the axis over each sample's live cone members (coneTilts in core/cutoff.js); empty for any other path.
    pub land_lo: Vec<f64>,
    pub land_hi: Vec<f64>,
}

/// The cone of a wavy wall path: the tilts of its members in radians, the smooth wall and one rms slope each way along the axis and around the circumference, or None for any other path (coneTilts in core/cutoff.js).
pub fn cone_tilts(lens: &Lens, path: Option<&GhostPath>) -> Option<[[f64; 2]; 5]> {
    let n = path?.wall_at?;
    let w = lens.wall_list().get(n)?;
    if !crate::wallsurface::has_waviness(w) {
        return None;
    }
    let s = w.waviness_rad;
    Some([[0.0, 0.0], [s, 0.0], [-s, 0.0], [0.0, s], [0.0, -s]])
}

/// Encounter indices the rim loss ledger of a path counts from (`ledgerEncounters`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ledger {
    /// First counted encounter.
    pub start: i32,
    /// First stop crossing, where the direct path counts the light the iris blocks; -1 for a ghost.
    pub stop: i32,
    /// True for the direct path, whose ledger is counted on its own ledger block (`ledger_block`).
    pub dense: bool,
}

/// A geometry probe of one path at one field slope; `fine` is None when nothing survives the coarse pass.
/// `coarse` is the coarse block, kept for the rim loss ledger of a ghost.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldProbe {
    pub tan: f64,
    pub empty: bool,
    pub fine: Option<ProbeBlock>,
    pub coarse: Option<ProbeBlock>,
    pub ledger: Ledger,
}

/// Encounter indices the rim loss ledger counts from (`ledgerEncounters`): the direct path every encounter but the first (whose rim only bounds the probed beam);
/// a two reflection ghost the encounters after its second reflection, and the one with the smallest i for its j also those after its first; a cavity ghost those after its last reflection.
pub fn ledger_encounters(sequence: &[Encounter], lens: &Lens) -> Ledger {
    let reflections: Vec<usize> = sequence.iter().enumerate().filter(|(_, e)| e.reflect).map(|(k, _)| k).collect();
    let stop = sequence.iter().position(|e| e.surface < lens.surfaces.len() && lens.surfaces[e.surface].kind == SurfaceType::Stop).map_or(-1, |i| i as i32);
    if reflections.is_empty() {
        return Ledger { start: 1, stop, dense: true };
    }
    let last = reflections[reflections.len() - 1];
    let smallest = if lens.surfaces[0].kind == SurfaceType::Stop { 1 } else { 0 };
    let canonical = reflections.len() == 2 && sequence[reflections[1]].surface == smallest;
    Ledger { start: (if canonical { reflections[0] } else { last }) as i32 + 1, stop: -1, dense: false }
}

fn counted_rim(rim: i32, ledger: &Ledger) -> bool {
    rim >= ledger.start
}

struct Geometry<'a> {
    lens: &'a Lens,
    media: Vec<f64>,
    sequence: Vec<Encounter>,
    ctx: &'a FieldContext,
    tilts: Option<[[f64; 2]; 5]>,
}

impl<'a> Geometry<'a> {
    fn new(lens: &'a Lens, path: Option<&GhostPath>, ctx: &'a FieldContext) -> Result<Self, TraceError> {
        Ok(Geometry { lens, media: medium_indices(lens, ctx.lambda_nm)?, sequence: encounter_sequence(lens, path)?, ctx, tilts: cone_tilts(lens, path) })
    }

    #[allow(clippy::too_many_arguments)]
    fn block(&self, tan: f64, r0: f64, r1: f64, t0: f64, t1: f64, nr: usize, nt: usize) -> ProbeBlock {
        let n = nr * nt;
        let mut out = ProbeBlock {
            nr,
            nt,
            r0,
            r1,
            t0,
            t1,
            dr: (r1 - r0) / nr as f64,
            dt: (t1 - t0) / nt as f64,
            r: vec![0.0; n],
            t: vec![0.0; n],
            alive: vec![false; n],
            stop_radius: vec![0.0; n],
            sx: vec![0.0; n],
            sy: vec![0.0; n],
            rim: vec![-1; n],
            cross: vec![f64::NAN; n],
            land_lo: if self.tilts.is_some() { vec![f64::INFINITY; n] } else { vec![] },
            land_hi: if self.tilts.is_some() { vec![0.0; n] } else { vec![] },
        };
        let dir = [tan, 0.0, 1.0];
        let back = self.ctx.start_z - self.ctx.entrance_z;
        let members: Vec<[f64; 2]> = self.tilts.map_or(vec![[0.0, 0.0]], |t| t.to_vec());
        for j in 0..nt {
            for i in 0..nr {
                let k = j * nr + i;
                let x = r0 + (i as f64 + 0.5) * out.dr;
                let y = t0 + (j as f64 + 0.5) * out.dt;
                out.r[k] = x;
                out.t[k] = y;
                // A wavy wall path's sample lives when any member of its cone lives (traceBlock in core/cutoff.js).
                for (m, tilt) in members.iter().enumerate() {
                    let res = trace_sequence_with(
                        self.lens,
                        &[x + back * tan, y, self.ctx.start_z],
                        &dir,
                        self.ctx.lambda_nm,
                        &self.media,
                        &self.sequence,
                        false,
                        *tilt,
                        false,
                    );
                    if m == 0 {
                        out.rim[k] = res.rim;
                        out.cross[k] = res.stop_uv.map_or(f64::NAN, |uv| hypot2(uv[0], uv[1]));
                    }
                    let Some(uv) = res.stop_uv.filter(|_| res.alive) else { continue };
                    let Some(s) = propagate_to_z(&res.pos, &res.dir, self.ctx.sensor_z) else { continue };
                    if !out.alive[k] {
                        out.alive[k] = true;
                        out.stop_radius[k] = hypot2(uv[0], uv[1]);
                        out.sx[k] = s[0];
                        out.sy[k] = s[1];
                    }
                    if self.tilts.is_some() {
                        let land = hypot2(s[0], s[1]);
                        out.land_lo[k] = out.land_lo[k].min(land);
                        out.land_hi[k] = out.land_hi[k].max(land);
                    }
                }
            }
        }
        out
    }
}

struct LiveBounds {
    r_lo: f64,
    r_hi: f64,
    t_hi: f64,
    any: bool,
}

fn live_bounds(b: &ProbeBlock) -> LiveBounds {
    let mut r_lo = f64::INFINITY;
    let mut r_hi = f64::NEG_INFINITY;
    let mut t_hi = f64::NEG_INFINITY;
    for k in 0..b.alive.len() {
        if !b.alive[k] {
            continue;
        }
        r_lo = r_lo.min(b.r[k]);
        r_hi = r_hi.max(b.r[k]);
        t_hi = t_hi.max(b.t[k]);
    }
    LiveBounds { r_lo, r_hi, t_hi, any: r_hi >= r_lo }
}

/// Probes the geometry of one path at one field slope `tan` without Fresnel factors (`probeFieldGeometry`).
pub fn probe_field_geometry(lens: &Lens, path: Option<&GhostPath>, ctx: &FieldContext, tan: f64) -> Result<FieldProbe, TraceError> {
    let geo = Geometry::new(lens, path, ctx)?;
    let s0 = &lens.surfaces[0];
    let sd0 = s0.semi_diameter;
    let half = sd0 + rim_sag(s0).abs() * tan;
    let c = ctx.entrance_z * tan;
    let lo = c - half;
    let hi = c + half;
    let eps = 1e-9 * sd0;
    let line = geo.block(tan, lo, hi, -eps, eps, COARSE_LINE, 1);
    let block = geo.block(tan, lo, hi, 0.0, sd0, COARSE_RADIAL, COARSE_TANGENTIAL);
    let lb = live_bounds(&line);
    let bb = live_bounds(&block);
    let ledger = ledger_encounters(&geo.sequence, lens);
    if !lb.any && !bb.any {
        return Ok(FieldProbe { tan, empty: true, fine: None, coarse: Some(block), ledger });
    }
    let mut r0 = lo.max((if lb.any { lb.r_lo - line.dr } else { f64::INFINITY }).min(if bb.any { bb.r_lo - block.dr } else { f64::INFINITY }));
    let mut r1 = hi.min((if lb.any { lb.r_hi + line.dr } else { f64::NEG_INFINITY }).max(if bb.any { bb.r_hi + block.dr } else { f64::NEG_INFINITY }));
    let mut t1 = sd0.min((if bb.any { bb.t_hi } else { 0.0 }) + block.dt);
    let mut fine = geo.block(tan, r0, r1, 0.0, t1, FINE_RADIAL, FINE_TANGENTIAL);
    for _ in 0..MAX_GROW {
        let (mut left, mut right, mut top) = (false, false, false);
        for k in 0..fine.alive.len() {
            if !fine.alive[k] {
                continue;
            }
            let i = k % fine.nr;
            let j = (k - i) / fine.nr;
            if i == 0 && r0 > lo {
                left = true;
            }
            if i == fine.nr - 1 && r1 < hi {
                right = true;
            }
            if j == fine.nt - 1 && t1 < sd0 {
                top = true;
            }
        }
        if !left && !right && !top {
            break;
        }
        let w = 0.5 * (r1 - r0);
        if left {
            r0 = lo.max(r0 - w);
        }
        if right {
            r1 = hi.min(r1 + w);
        }
        if top {
            t1 = sd0.min(1.5 * t1);
        }
        fine = geo.block(tan, r0, r1, 0.0, t1, FINE_RADIAL, FINE_TANGENTIAL);
    }
    let empty = !live_bounds(&fine).any;
    Ok(FieldProbe { tan, empty, fine: Some(fine), coarse: Some(block), ledger })
}

/// Throughput of the fine samples of a geometry probe, 0 where a sample is dead (`probeThroughput`).
pub fn probe_throughput(lens: &Lens, path: Option<&GhostPath>, ctx: &FieldContext, probe: &FieldProbe) -> Result<Vec<f64>, TraceError> {
    let Some(f) = probe.fine.as_ref().filter(|_| !probe.empty) else { return Ok(vec![]) };
    let media = medium_indices(lens, ctx.lambda_nm)?;
    let sequence = encounter_sequence(lens, path)?;
    let dir = [probe.tan, 0.0, 1.0];
    let back = ctx.start_z - ctx.entrance_z;
    // A wavy wall path's sample carries the mean throughput of its cone's members, a blocked member counting 0.
    let members: Vec<[f64; 2]> = cone_tilts(lens, path).map_or(vec![[0.0, 0.0]], |t| t.to_vec());
    let mut out = vec![0.0; f.alive.len()];
    for k in 0..f.alive.len() {
        if !f.alive[k] {
            continue;
        }
        let mut sum = 0.0;
        for tilt in &members {
            let res = trace_sequence_with(lens, &[f.r[k] + back * probe.tan, f.t[k], ctx.start_z], &dir, ctx.lambda_nm, &media, &sequence, true, *tilt, false);
            sum += if res.alive { res.throughput } else { 0.0 };
        }
        out[k] = sum / members.len() as f64;
    }
    Ok(out)
}

/// Ledger block of the direct path at field slope `tan` (`ledgerBlock`): LEDGER_RADIAL by LEDGER_TANGENTIAL samples over the probed window, geometry only.
pub fn ledger_block(lens: &Lens, ctx: &FieldContext, tan: f64) -> Result<ProbeBlock, TraceError> {
    let geo = Geometry::new(lens, None, ctx)?;
    let s0 = &lens.surfaces[0];
    let sd0 = s0.semi_diameter;
    let half = sd0 + rim_sag(s0).abs() * tan;
    let c = ctx.entrance_z * tan;
    Ok(geo.block(tan, c - half, c + half, 0.0, sd0, LEDGER_RADIAL, LEDGER_TANGENTIAL))
}

// The blocks a path's ledger counts: the direct path its ledger block alone, a ghost its fine block (when it has one) and its coarse block.
fn ledger_blocks<'a>(probe: &'a FieldProbe, block: Option<&'a ProbeBlock>) -> (Option<&'a ProbeBlock>, Option<&'a ProbeBlock>) {
    if probe.ledger.dense {
        (None, block)
    } else {
        (probe.fine.as_ref().filter(|_| !probe.empty), probe.coarse.as_ref())
    }
}

/// Throughputs the rim loss ledger weights its samples by (`ledgerThroughput`): the throughput arriving at the counted rim of each sample of the fine and the coarse block (the ledger block for the direct path), then at the first stop crossing (direct path only).
pub fn ledger_throughput(
    lens: &Lens,
    path: Option<&GhostPath>,
    ctx: &FieldContext,
    probe: &FieldProbe,
    block: Option<&ProbeBlock>,
) -> Result<Vec<f64>, TraceError> {
    let (fine, coarse) = ledger_blocks(probe, block);
    let nf = fine.map_or(0, |b| b.rim.len());
    let nc = coarse.map_or(0, |b| b.rim.len());
    let mut out = vec![0.0; 2 * (nf + nc)];
    if nf + nc == 0 {
        return Ok(out);
    }
    let media = medium_indices(lens, ctx.lambda_nm)?;
    let sequence = encounter_sequence(lens, path)?;
    let ledger = probe.ledger;
    let dir = [probe.tan, 0.0, 1.0];
    let back = ctx.start_z - ctx.entrance_z;
    let mut fill = |b: &ProbeBlock, k: usize, at: usize, stop_at: usize| {
        let rim = counted_rim(b.rim[k], &ledger);
        let stop = ledger.stop >= 0 && !b.cross[k].is_nan();
        if !rim && !stop {
            return;
        }
        let res = trace_sequence(lens, &[b.r[k] + back * probe.tan, b.t[k], ctx.start_z], &dir, ctx.lambda_nm, &media, &sequence, true);
        if rim {
            out[at] = res.rim_throughput;
        }
        if stop {
            out[stop_at] = res.stop_throughput;
        }
    };
    if let Some(f) = fine {
        for k in 0..nf {
            fill(f, k, k, nf + nc + k);
        }
    }
    if let Some(c) = coarse {
        for k in 0..nc {
            fill(c, k, nf + k, 2 * nf + nc + k);
        }
    }
    Ok(out)
}

/// Rim loss ledger of one probe at an iris opening (`rimLoss`): per encounter of the path's sequence, the entrance plane area times throughput of the samples that die at its semi diameter, and the same for the light the iris blocks.
/// `block` is the direct path's ledger block; None for the direct path without it, or for a probe without a coarse block, returns None; `throughput` None counts every sample with throughput 1.
pub fn rim_loss(probe: &FieldProbe, iris_radius: f64, throughput: Option<&[f64]>, block: Option<&ProbeBlock>) -> Option<(Vec<f64>, f64)> {
    probe.coarse.as_ref()?;
    let ledger = probe.ledger;
    let (fine, c) = ledger_blocks(probe, block);
    let c = c?;
    let nf = fine.map_or(0, |b| b.rim.len());
    let nc = c.rim.len();
    let mut count = (ledger.stop + 1).max(0) as usize;
    for b in [fine, Some(c)].into_iter().flatten() {
        for &r in &b.rim {
            count = count.max((r + 1).max(0) as usize);
        }
    }
    let mut encounters = vec![0.0; count];
    let mut iris = 0.0;
    let mut add = |b: &ProbeBlock, k: usize, cell: f64, at: usize, stop_at: usize| {
        // A sample the iris blocks at its first stop crossing never reaches a later rim; the direct path counts it at the iris, a ghost not at all.
        if b.cross[k] > iris_radius {
            if ledger.stop >= 0 {
                iris += cell * throughput.map_or(1.0, |tp| tp[stop_at]);
            }
            return;
        }
        if counted_rim(b.rim[k], &ledger) {
            encounters[b.rim[k] as usize] += cell * throughput.map_or(1.0, |tp| tp[at]);
        }
    };
    if let Some(f) = fine {
        let cell = 2.0 * f.dr * f.dt;
        for k in 0..nf {
            add(f, k, cell, k, nf + nc + k);
        }
    }
    let cell = 2.0 * c.dr * c.dt;
    for k in 0..nc {
        if let Some(f) = fine {
            if c.r[k] >= f.r0 && c.r[k] <= f.r1 && c.t[k] >= f.t0 && c.t[k] <= f.t1 {
                continue;
            }
        }
        add(c, k, cell, nf + k, 2 * nf + nc + k);
    }
    Some((encounters, iris))
}

/// Rim loss ledger of a path at one field bucket, as fractions of the on axis pupil flux (`table.rimLoss`): per surface (the sensor plane at the surface count has no rim) and the light the iris blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct RimLoss {
    pub surfaces: Vec<f64>,
    pub iris: f64,
}

/// Rim loss ledger of an emitter direction, interpolated between two buckets (`rimLossAt`).
#[derive(Debug, Clone, PartialEq)]
pub struct RimLossAt {
    pub field_deg: f64,
    pub direct: Vec<f64>,
    pub ghosts: Vec<f64>,
    pub iris: f64,
    /// False when a listed path had no probe yet and was left out.
    pub complete: bool,
    pub paths: Vec<(usize, RimLoss)>,
}

/// The surviving region of a field probe at an iris opening (`fitField`).
#[derive(Debug, Clone, PartialEq)]
pub struct FieldFit {
    pub r_lo: f64,
    pub r_hi: f64,
    pub t_hi: f64,
    /// Surviving entrance plane area in mm^2 over the full mirrored region.
    pub area: f64,
    /// Area weighted by throughput, NaN when fitted without throughput.
    pub flux: f64,
    /// Surviving fine sample indices.
    pub live: Vec<usize>,
    pub land_min: f64,
    pub land_max: f64,
    pub probe: Rc<FieldProbe>,
    /// The throughput of the fine samples the fit was made with, None when fitted without (`fit.throughput`).
    pub throughput: Option<Rc<Vec<f64>>>,
    /// Values a host derives from the fit alone and keeps with it, empty until it sets them: a peak irradiance with the bits of the peak fraction it was taken at, and the extent on the sensor.
    pub irradiance: std::cell::Cell<Option<(u64, Option<f64>)>>,
    pub extent: std::cell::Cell<Option<f64>>,
    /// A value a host derives from the fit and a second probe and keeps with it, empty until it sets it: the path's source map scale, with the bits of the second probe's slope it was taken against.
    pub source_map: std::cell::Cell<Option<(u64, f64)>>,
}

/// Fits the surviving region of a probe at `iris_radius` (stop UV); a sample survives when alive, inside the iris circle, and with throughput above 0.
/// `throughput` None fits the geometry alone, and flux is then NaN.
pub fn fit_field(probe: &Rc<FieldProbe>, iris_radius: f64, throughput: Option<&Rc<Vec<f64>>>) -> Option<FieldFit> {
    if probe.empty {
        return None;
    }
    let f = probe.fine.as_ref()?;
    let (mut r_lo, mut r_hi, mut t_hi) = (f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut flux = 0.0;
    let (mut land_min, mut land_max) = (f64::INFINITY, 0.0f64);
    let mut live = vec![];
    for k in 0..f.alive.len() {
        if !f.alive[k] || f.stop_radius[k] > iris_radius || throughput.is_some_and(|tp| !(tp[k] > 0.0)) {
            continue;
        }
        r_lo = r_lo.min(f.r[k]);
        r_hi = r_hi.max(f.r[k]);
        t_hi = t_hi.max(f.t[k]);
        flux += throughput.map_or(f64::NAN, |tp| tp[k]);
        let land = hypot2(f.sx[k], f.sy[k]);
        land_min = land_min.min(if f.land_lo.is_empty() { land } else { f.land_lo[k] });
        land_max = land_max.max(if f.land_hi.is_empty() { land } else { f.land_hi[k] });
        live.push(k);
    }
    if live.is_empty() {
        return None;
    }
    let cell = 2.0 * f.dr * f.dt;
    Some(FieldFit {
        r_lo: r_lo - f.dr,
        r_hi: r_hi + f.dr,
        t_hi: t_hi + f.dt,
        area: live.len() as f64 * cell,
        flux: flux * cell,
        live,
        land_min,
        land_max,
        probe: probe.clone(),
        throughput: throughput.cloned(),
        irradiance: Default::default(),
        extent: Default::default(),
        source_map: Default::default(),
    })
}

/// Field angle of a unit direction toward an emitter (`fieldOfDirection`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldOfDirection {
    pub theta: f64,
    pub tan: f64,
    pub axis: [f64; 2],
    pub slope: [f64; 2],
    /// Probe bucket at or below theta.
    pub k: i64,
    /// Weight toward the next bucket.
    pub w: f64,
}

/// Field angle, bucket, weight, and radial axis of a unit direction, or None at or behind the lens plane.
pub fn field_of_direction(dir: &[f64; 3]) -> Option<FieldOfDirection> {
    if !(dir[2] < 0.0) {
        return None;
    }
    let sx = dir[0] / dir[2];
    let sy = dir[1] / dir[2];
    let tan = hypot2(sx, sy);
    let axis = if tan > 0.0 { [sx / tan, sy / tan] } else { [1.0, 0.0] };
    let theta = tan.atan();
    let step = (FIELD_STEP_DEG * std::f64::consts::PI) / 180.0;
    let k = (theta / step).floor();
    Some(FieldOfDirection { theta, tan, axis, slope: [sx, sy], k: k as i64, w: theta / step - k })
}

/// What a path at a field bucket lacks in a table (`table.missing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Geometry,
    Throughput,
}

/// Throughput states a table keeps (`keepThroughputStates`).
pub const THROUGHPUT_STATES: usize = 4;

// The throughput of the fine samples for one set of coatings, with the rim loss ledgers that read it.
struct ThroughputState {
    id: u64,
    // The caller's name of the state (set_throughput_named), None for a state keyed by its lens alone.
    name: Option<String>,
    // The lens the state was traced with, without the fields no probe reads (throughput_key).
    key: Lens,
    arrays: FastMap<(i64, usize), Rc<Vec<f64>>>,
    rims: HashMap<(i64, usize, u64), Option<Rc<RimLoss>>>,
    ledger: HashMap<(i64, usize), Rc<Vec<f64>>>,
}

// The lens without lens.barrel and the other extra fields, which no probe reads.
fn throughput_key(lens: &Lens) -> Lens {
    let mut key = lens.clone();
    key.extra = Default::default();
    key
}

/// The lens without what only the throughput of a path reads: every coating, the sensor's reflectance, and its IR cut filter.
/// Two lenses with the same value have the same geometry probes.
pub fn geometry_key(lens: &Lens) -> Lens {
    let mut key = throughput_key(lens);
    for s in key.surfaces.iter_mut() {
        s.coating = Default::default();
    }
    if let Some(p) = key.sensor_plane.as_mut() {
        p.reflectance = 0.0;
        p.ir_cut = Default::default();
    }
    key
}

/// A field table of a lens and its paths (`createFieldTable`).
/// A missing probe is traced on first use, geometry and throughput, which is the reference behavior.
/// While `deferred` is set only the direct path is traced on first use: another path's missing geometry probe is taken from the nearest bucket that has one, and its fit is provisional until `insert` supplies the probe.
/// Throughput belongs to a throughput state, one per set of coatings (`set_throughput`); a geometry probe without throughput in the current state takes the throughput of the state switched from, also provisional, or none (flux NaN).
pub struct FieldTable {
    /// The lens of the current throughput state.
    pub lens: Lens,
    pub paths: Vec<Option<GhostPath>>,
    pub ctx: FieldContext,
    pub last_bucket: i64,
    /// Index of the direct path, if the table has one.
    pub direct_index: Option<usize>,
    /// True when only the direct path is traced on first use.
    pub deferred: bool,
    /// The paths traced on first use, by path index, when set; it takes the place of `deferred` (`options.sync` of createFieldTable).
    pub sync_mask: Option<Vec<bool>>,
    /// The throughput states kept, THROUGHPUT_STATES by default (`options.keepThroughputStates`).
    pub keep_states: usize,
    /// The provisional fits returned so far; the caller resets it.
    pub provisional_count: u64,
    // Counts every probe inserted and every change of the throughput state.
    version: u64,
    next_state: u64,
    geometry: FastMap<(i64, usize), Rc<FieldProbe>>,
    // The throughput states, the current one last.
    states: Vec<ThroughputState>,
    // The id of the state switched from.
    previous: Option<u64>,
    // Fits by source bucket, path, iris radius, and the throughput they were fitted with (0 current, 1 previous, 2 none).
    fits: FastMap<(i64, usize, u64, u8), Option<Rc<FieldFit>>>,
    ledger_blocks: HashMap<i64, Rc<ProbeBlock>>,
}

impl FieldTable {
    /// Creates a table for a lens and paths (None for the direct path).
    pub fn new(lens: Lens, paths: Vec<Option<GhostPath>>, ctx: FieldContext) -> Self {
        let step = (FIELD_STEP_DEG * std::f64::consts::PI) / 180.0;
        let last_bucket = ((0.5 * std::f64::consts::PI) / step).ceil() as i64 - 1;
        let direct_index = paths.iter().position(Option::is_none);
        let state = ThroughputState { id: 0, name: None, key: throughput_key(&lens), arrays: FastMap::default(), rims: HashMap::new(), ledger: HashMap::new() };
        FieldTable {
            lens,
            paths,
            ctx,
            last_bucket,
            direct_index,
            deferred: false,
            sync_mask: None,
            keep_states: THROUGHPUT_STATES,
            provisional_count: 0,
            version: 0,
            next_state: 1,
            geometry: FastMap::default(),
            states: vec![state],
            previous: None,
            fits: FastMap::default(),
            ledger_blocks: HashMap::new(),
        }
    }

    /// The table of a normalized rig with every path it renders.
    pub fn for_rig(rig: &Rig) -> Result<Self, ParaxialError> {
        let ctx = field_context(rig)?;
        Ok(FieldTable::new(rig.lens.clone(), rig_paths(rig).0, ctx))
    }

    fn current(&self) -> &ThroughputState {
        self.states.last().expect("a table has a throughput state")
    }

    fn current_mut(&mut self) -> &mut ThroughputState {
        self.states.last_mut().expect("a table has a throughput state")
    }

    /// True for a path traced on first use.
    pub fn sync(&self, path_index: usize) -> bool {
        match &self.sync_mask {
            Some(mask) => mask.get(path_index).copied().unwrap_or(false),
            None => !self.deferred || Some(path_index) == self.direct_index,
        }
    }

    /// True when some bucket holds a geometry probe of the path.
    pub fn has_geometry_anywhere(&self, path_index: usize) -> bool {
        self.geometry.keys().any(|&(_, i)| i == path_index)
    }

    /// The caller's name of the current throughput state, None when it has none.
    pub fn state_name(&self) -> Option<&str> {
        self.current().name.as_deref()
    }

    /// The id of the throughput state named `name`, when the table keeps it.
    pub fn state_named(&self, name: &str) -> Option<u64> {
        self.states.iter().find(|s| s.name.as_deref() == Some(name)).map(|s| s.id)
    }

    /// Names the current throughput state.
    pub fn name_state(&mut self, name: &str) {
        self.current_mut().name = Some(name.to_string());
    }

    /// Switches to the throughput state named `name`, traced with `lens`, and returns its id (`setThroughput(key, lens)` of createFieldTable).
    /// The current state's name keeps the state and takes the lens; another name keeps the state switched from as the provisional fallback, and at most `keep_states` states are kept.
    pub fn set_throughput_named(&mut self, name: &str, lens: &Lens) -> u64 {
        self.lens = lens.clone();
        if self.current().name.as_deref() == Some(name) {
            self.current_mut().key = throughput_key(lens);
            return self.current().id;
        }
        let previous = self.current().id;
        self.previous = Some(previous);
        let mut next = match self.states.iter().position(|s| s.name.as_deref() == Some(name)) {
            Some(at) => self.states.remove(at),
            None => {
                self.next_state += 1;
                ThroughputState {
                    id: self.next_state - 1,
                    name: Some(name.to_string()),
                    key: throughput_key(lens),
                    arrays: FastMap::default(),
                    rims: HashMap::new(),
                    ledger: HashMap::new(),
                }
            }
        };
        next.key = throughput_key(lens);
        let id = next.id;
        self.states.push(next);
        while self.states.len() > self.keep_states.max(1) {
            let Some(at) = self.states.iter().position(|s| s.id != id && s.id != previous) else { break };
            self.states.remove(at);
        }
        self.fits.clear();
        self.version += 1;
        id
    }

    /// The id of the current throughput state.
    pub fn state(&self) -> u64 {
        self.current().id
    }

    /// A number that changes with every probe inserted and every change of the throughput state.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Switches to the throughput state of `lens`, a lens with the geometry of the table's and any coatings, and returns its id (`setThroughput`).
    /// The state switched from stays as the provisional fallback, and at most THROUGHPUT_STATES states are kept.
    pub fn set_throughput(&mut self, lens: &Lens) -> u64 {
        let key = throughput_key(lens);
        self.lens = lens.clone();
        if self.current().key == key {
            return self.current().id;
        }
        let previous = self.current().id;
        self.previous = Some(previous);
        let next = match self.states.iter().position(|s| s.key == key) {
            Some(at) => self.states.remove(at),
            None => {
                self.next_state += 1;
                ThroughputState { id: self.next_state - 1, name: None, key, arrays: FastMap::default(), rims: HashMap::new(), ledger: HashMap::new() }
            }
        };
        let id = next.id;
        self.states.push(next);
        while self.states.len() > self.keep_states.max(1) {
            let Some(at) = self.states.iter().position(|s| s.id != id && s.id != previous) else { break };
            self.states.remove(at);
        }
        self.fits.clear();
        self.version += 1;
        id
    }

    /// What path `path_index` lacks at bucket k in the current throughput state, None when it has both probes or k is outside the table (`missing`).
    pub fn missing(&self, k: i64, path_index: usize) -> Option<Missing> {
        if k < 0 || k > self.last_bucket || path_index >= self.paths.len() {
            return None;
        }
        if !self.geometry.contains_key(&(k, path_index)) {
            return Some(Missing::Geometry);
        }
        if self.current().arrays.contains_key(&(k, path_index)) {
            None
        } else {
            Some(Missing::Throughput)
        }
    }

    /// The geometry probe of a path at bucket k, when the table holds it (`geometryProbe`).
    pub fn geometry_probe(&self, k: i64, path_index: usize) -> Option<Rc<FieldProbe>> {
        self.geometry.get(&(k, path_index)).cloned()
    }

    /// Adds a probe traced elsewhere, with its throughput for the throughput state `state` (`insert`).
    /// A geometry probe the table already holds stays; a throughput for a state the table no longer keeps is dropped.
    pub fn insert(&mut self, k: i64, path_index: usize, probe: Option<FieldProbe>, throughput: Option<Vec<f64>>, state: u64) {
        if k < 0 || k > self.last_bucket || path_index >= self.paths.len() {
            return;
        }
        if let Some(p) = probe {
            if let std::collections::hash_map::Entry::Vacant(e) = self.geometry.entry((k, path_index)) {
                e.insert(Rc::new(p));
                self.version += 1;
            }
        }
        if let (Some(t), Some(s)) = (throughput, self.states.iter_mut().find(|s| s.id == state)) {
            s.arrays.insert((k, path_index), Rc::new(t));
            self.version += 1;
        }
    }

    // Nearest bucket to k holding a geometry probe of the path (`nearest`).
    fn nearest(&self, k: i64, path_index: usize) -> Option<i64> {
        for d in 1..=self.last_bucket {
            let (lo, hi) = (k - d, k + d);
            if hi <= self.last_bucket && self.geometry.contains_key(&(hi, path_index)) {
                return Some(hi);
            }
            if lo >= 0 && self.geometry.contains_key(&(lo, path_index)) {
                return Some(lo);
            }
            if lo < 0 && hi > self.last_bucket {
                break;
            }
        }
        None
    }

    // Traces the geometry probe of a path at bucket k and enters it.
    fn trace_geometry(&mut self, k: i64, path_index: usize) -> Result<(), TraceError> {
        let step = (FIELD_STEP_DEG * std::f64::consts::PI) / 180.0;
        let _span = crate::profile::span("cutoff.probeGeometry");
        let p = Rc::new(probe_field_geometry(&self.lens, self.paths[path_index].as_ref(), &self.ctx, (k as f64 * step).tan())?);
        self.geometry.insert((k, path_index), p);
        Ok(())
    }

    /// Fit of path `path_index` at field angle k * FIELD_STEP_DEG and an iris radius, tracing the probe on first use for a path traced on first use.
    /// For another path whose probe has not arrived the fit is that of the nearest probed bucket, None when no bucket has one.
    pub fn fit(&mut self, k: i64, path_index: usize, iris_radius: f64) -> Result<Option<Rc<FieldFit>>, TraceError> {
        if k < 0 || k > self.last_bucket {
            return Ok(None);
        }
        let sync = self.sync(path_index);
        if sync && !self.geometry.contains_key(&(k, path_index)) {
            self.trace_geometry(k, path_index)?;
        }
        let source = if self.geometry.contains_key(&(k, path_index)) {
            k
        } else {
            match self.nearest(k, path_index) {
                Some(s) => s,
                None => {
                    // No bucket has a probe of the path yet: the answer may change when one arrives.
                    self.provisional_count += 1;
                    return Ok(None);
                }
            }
        };
        let probe = self.geometry[&(source, path_index)].clone();
        let (tp, tag) = match self.current().arrays.get(&(source, path_index)) {
            Some(t) => (Some(t.clone()), 0u8),
            None if sync => {
                let _span = crate::profile::span("cutoff.probeThroughput");
                let t = Rc::new(probe_throughput(&self.lens, self.paths[path_index].as_ref(), &self.ctx, &probe)?);
                self.current_mut().arrays.insert((source, path_index), t.clone());
                (Some(t), 0)
            }
            None => match self.previous.and_then(|id| self.states.iter().find(|s| s.id == id)).and_then(|s| s.arrays.get(&(source, path_index))) {
                Some(t) => (Some(t.clone()), 1),
                None => (None, 2),
            },
        };
        if source != k || tag != 0 {
            self.provisional_count += 1;
        }
        let key = (source, path_index, iris_radius.to_bits(), tag);
        if let Some(f) = self.fits.get(&key) {
            return Ok(f.clone());
        }
        let span = crate::profile::span("cutoff.fit");
        let fit = fit_field(&probe, iris_radius, if probe.empty { None } else { tp.as_ref() }).map(Rc::new);
        span.end();
        self.fits.insert(key, fit.clone());
        Ok(fit)
    }

    /// Traces the probes the (bucket, path index) keys lack in the current throughput state across cores, and enters them in the order of `keys`, as `fit` enters them on first use.
    /// The probes are the values `fit` traces, so the table and every fit taken from it are the same as without this call.
    /// A key outside the table, and a key whose probe fails, is left for `fit`, which traces it and returns its error; a deferred table traces nothing here.
    pub fn probe_missing(&mut self, keys: &[(i64, usize)]) {
        if self.deferred {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let todo: Vec<(i64, usize)> = keys.iter().copied().filter(|&(k, i)| self.missing(k, i).is_some() && seen.insert((k, i))).collect();
        if todo.is_empty() {
            return;
        }
        let _span = crate::profile::span("cutoff.probeMissing");
        let step = (FIELD_STEP_DEG * std::f64::consts::PI) / 180.0;
        type Traced = Option<(Option<FieldProbe>, Option<Vec<f64>>)>;
        let results: Vec<Traced> = {
            // The geometry probes the table already holds, for the keys that lack only their throughput.
            let held: Vec<Option<&FieldProbe>> = todo.iter().map(|key| self.geometry.get(key).map(|p| p.as_ref())).collect();
            let (lens, paths, ctx) = (&self.lens, &self.paths, &self.ctx);
            let trace = |j: usize| -> Traced {
                let (k, i) = todo[j];
                let path = paths[i].as_ref();
                match held[j] {
                    Some(probe) => Some((None, probe_throughput(lens, path, ctx, probe).ok())),
                    None => {
                        let probe = probe_field_geometry(lens, path, ctx, (k as f64 * step).tan()).ok()?;
                        let throughput = probe_throughput(lens, path, ctx, &probe).ok();
                        Some((Some(probe), throughput))
                    }
                }
            };
            let threads = crate::bands::workers(todo.len());
            if threads <= 1 {
                (0..todo.len()).map(trace).collect()
            } else {
                // Workers take the next key from a shared counter, so a slow probe does not hold the others back.
                let mut results: Vec<Traced> = Vec::new();
                results.resize_with(todo.len(), || None);
                let next = std::sync::atomic::AtomicUsize::new(0);
                let done: Vec<Vec<(usize, Traced)>> = std::thread::scope(|scope| {
                    let workers: Vec<_> = (0..threads)
                        .map(|_| {
                            scope.spawn(|| {
                                let mut out = Vec::new();
                                loop {
                                    let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    if j >= todo.len() {
                                        break;
                                    }
                                    out.push((j, trace(j)));
                                }
                                out
                            })
                        })
                        .collect();
                    workers.into_iter().map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
                });
                for (j, r) in done.into_iter().flatten() {
                    results[j] = r;
                }
                results
            }
        };
        for (&key, r) in todo.iter().zip(results) {
            let Some((probe, throughput)) = r else { continue };
            if let Some(p) = probe {
                self.geometry.insert(key, Rc::new(p));
            }
            if let Some(t) = throughput {
                self.current_mut().arrays.insert(key, Rc::new(t));
            }
        }
    }

    /// Traces what path `path_index` lacks at bucket k on this thread, whether or not the table is deferred, and returns the error of the trace.
    pub fn trace_now(&mut self, k: i64, path_index: usize) -> Result<(), TraceError> {
        if self.missing(k, path_index) == Some(Missing::Geometry) {
            self.trace_geometry(k, path_index)?;
        }
        if self.missing(k, path_index) == Some(Missing::Throughput) {
            let probe = self.geometry[&(k, path_index)].clone();
            let t = Rc::new(probe_throughput(&self.lens, self.paths[path_index].as_ref(), &self.ctx, &probe)?);
            self.current_mut().arrays.insert((k, path_index), t);
            self.version += 1;
        }
        Ok(())
    }

    /// Throughput of the fine samples of path `path_index` at field angle k in the current throughput state, once the table holds it.
    pub fn throughput(&self, k: i64, path_index: usize) -> Option<Rc<Vec<f64>>> {
        self.current().arrays.get(&(k, path_index)).cloned()
    }

    /// Rim loss ledger of a path at field angle k, as fractions of the pupil flux: the light the direct path passes on axis at the same iris, with the probed irradiance on the entrance plane falling as cos(theta) (`table.rimLoss`).
    /// None outside the table, without a direct path, or while the geometry probe of a path that is not traced on first use has not arrived.
    pub fn rim_loss(&mut self, k: i64, path_index: usize, iris_radius: f64) -> Result<Option<Rc<RimLoss>>, TraceError> {
        let Some(di) = self.direct_index else { return Ok(None) };
        if k < 0 || k > self.last_bucket {
            return Ok(None);
        }
        let key = (k, path_index, iris_radius.to_bits());
        if let Some(r) = self.current().rims.get(&key) {
            return Ok(r.clone());
        }
        if !self.geometry.contains_key(&(k, path_index)) {
            if !self.sync(path_index) {
                return Ok(None);
            }
            // fit traces the probe and its throughput on first use.
            self.fit(k, path_index, iris_radius)?;
        }
        let Some(axis) = self.fit(0, di, iris_radius)? else { return Ok(None) };
        if !(axis.area > 0.0) {
            return Ok(None);
        }
        let _span = crate::profile::span("cutoff.rimLoss");
        let probe = self.geometry[&(k, path_index)].clone();
        let path = self.paths[path_index].clone();
        let step = (FIELD_STEP_DEG * std::f64::consts::PI) / 180.0;
        let block = if probe.ledger.dense {
            if !self.ledger_blocks.contains_key(&k) {
                let b = Rc::new(ledger_block(&self.lens, &self.ctx, (k as f64 * step).tan())?);
                self.ledger_blocks.insert(k, b);
            }
            Some(self.ledger_blocks[&k].clone())
        } else {
            None
        };
        if !self.current().ledger.contains_key(&(k, path_index)) {
            let t = Rc::new(ledger_throughput(&self.lens, path.as_ref(), &self.ctx, &probe, block.as_deref())?);
            self.current_mut().ledger.insert((k, path_index), t);
        }
        let tp = self.current().ledger[&(k, path_index)].clone();
        let sequence = encounter_sequence(&self.lens, path.as_ref())?;
        let scale = (k as f64 * step).cos() / axis.area;
        let mut surfaces = vec![0.0; self.lens.surfaces.len() + 1];
        let mut iris = 0.0;
        if let Some((enc, ir)) = rim_loss(&probe, iris_radius, Some(&tp), block.as_deref()) {
            for (e, v) in enc.iter().enumerate() {
                // An encounter with a wall of lens.walls has an index past the sensor plane and no entry of the ledger, which lists the rims of the surfaces.
                if let Some(slot) = surfaces.get_mut(sequence[e].surface) {
                    *slot += v * scale;
                }
            }
            iris = ir * scale;
        }
        let r = Some(Rc::new(RimLoss { surfaces, iris }));
        self.current_mut().rims.insert(key, r.clone());
        Ok(r)
    }
}

/// Rim loss ledger of an emitter at unit direction `dir` (`rimLossAt`), interpolated linearly between the two probed angles around its field angle; `path_indices` None takes every path.
pub fn rim_loss_at(table: &mut FieldTable, dir: &[f64; 3], iris_radius: f64, path_indices: Option<&[usize]>) -> Result<Option<RimLossAt>, TraceError> {
    let Some(di) = table.direct_index else { return Ok(None) };
    let Some(f) = field_of_direction(dir).filter(|f| f.k <= table.last_bucket) else { return Ok(None) };
    let indices: Vec<usize> = path_indices.map_or_else(|| (0..table.paths.len()).collect(), |p| p.to_vec());
    let n = table.lens.surfaces.len() + 1;
    let mut direct = vec![0.0; n];
    let mut ghosts = vec![0.0; n];
    let mut iris = 0.0;
    let mut paths = vec![];
    let mut complete = true;
    let zero = Rc::new(RimLoss { surfaces: vec![0.0; n], iris: 0.0 });
    for index in indices {
        let a = table.rim_loss(f.k, index, iris_radius)?;
        let b = if f.k < table.last_bucket { table.rim_loss(f.k + 1, index, iris_radius)? } else { Some(zero.clone()) };
        let (Some(a), Some(b)) = (a, b) else {
            complete = false;
            continue;
        };
        let surfaces: Vec<f64> = (0..n).map(|s| a.surfaces[s] * (1.0 - f.w) + b.surfaces[s] * f.w).collect();
        let ir = a.iris * (1.0 - f.w) + b.iris * f.w;
        let into = if index == di { &mut direct } else { &mut ghosts };
        for s in 0..n {
            into[s] += surfaces[s];
        }
        iris += ir;
        paths.push((index, RimLoss { surfaces, iris: ir }));
    }
    Ok(Some(RimLossAt { field_deg: f.theta.to_degrees(), direct, ghosts, iris, complete, paths }))
}

/// Whether a surviving sample of a fit lands inside the sensor rectangle grown by `margin`, with the probe rotated to the radial axis (`landsOnSensor`).
pub fn lands_on_sensor(fit: Option<&FieldFit>, axis: [f64; 2], sensor: [f64; 2], margin: f64) -> bool {
    let Some(fit) = fit else { return false };
    let hw = 0.5 * sensor[0] + margin;
    let hh = 0.5 * sensor[1] + margin;
    if fit.land_max <= hw.min(hh) {
        return true;
    }
    if fit.land_min > hypot2(hw, hh) {
        return false;
    }
    let Some(f) = fit.probe.fine.as_ref() else { return false };
    let [ax, ay] = axis;
    for &k in &fit.live {
        let u = f.sx[k];
        let v = f.sy[k];
        for sv in [v, -v] {
            let x = ax * u - ay * sv;
            let y = ay * u + ax * sv;
            if x.abs() <= hw && y.abs() <= hh {
                return true;
            }
        }
    }
    false
}

/// Options of field_reach.
#[derive(Debug, Clone, Default)]
pub struct ReachOptions {
    /// Iris radius in stop UV units, 1 when None.
    pub iris_radius: Option<f64>,
    /// Sensor width and height in millimeters, the table context's when None.
    pub sensor: Option<[f64; 2]>,
    /// Margin added to the sensor rectangle in millimeters.
    pub margin_mm: f64,
    /// Paths to test, every path of the table when None.
    pub path_indices: Option<Vec<usize>>,
}

/// Reach of one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathReach {
    pub index: usize,
    pub survives: bool,
    pub on_sensor: bool,
}

/// Result of field_reach.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldReach {
    /// True when no tested path survives the lens.
    pub vignetted: bool,
    /// True when some surviving ray of a tested path lands on the sensor.
    pub on_sensor: bool,
    pub paths: Vec<PathReach>,
    /// The direct path's surviving entrance plane area over its on axis area, None without a direct path.
    pub pupil_fraction: Option<f64>,
}

/// The fits of a path at the probed angles k - 1, k, k + 1, and k + 2 around field f, None where vignetted or outside the table, fieldWindow in core/cutoff.js.
/// A path counts at f when any of them survives; the ray trace of the mesh decides how much of it reaches the sensor.
pub fn field_window(table: &mut FieldTable, f: &FieldOfDirection, index: usize, iris: f64) -> Result<[Option<Rc<FieldFit>>; 4], TraceError> {
    let below = if f.k > 0 { table.fit(f.k - 1, index, iris)? } else { None };
    let a = table.fit(f.k, index, iris)?;
    let b = table.fit(f.k + 1, index, iris)?;
    let above = if f.k < table.last_bucket { table.fit(f.k + 2, index, iris)? } else { None };
    Ok([below, a, b, above])
}

/// Whether an emitter at unit direction `dir` (lens frame, toward the emitter) still reaches the sensor (`fieldReach`), the single vignetting test.
/// A path survives when any probe of its window (field_window) survives, and lands when the survivors of any of them do.
pub fn field_reach(table: &mut FieldTable, dir: &[f64; 3], options: &ReachOptions) -> Result<FieldReach, TraceError> {
    let iris = options.iris_radius.unwrap_or(1.0);
    let sensor = options.sensor.unwrap_or(table.ctx.sensor);
    let margin = options.margin_mm;
    let indices: Vec<usize> = options.path_indices.clone().unwrap_or_else(|| (0..table.paths.len()).collect());
    let di = table.direct_index;
    let f = match field_of_direction(dir) {
        Some(f) if f.k <= table.last_bucket => f,
        _ => {
            return Ok(FieldReach {
                vignetted: true,
                on_sensor: false,
                paths: indices.iter().map(|&index| PathReach { index, survives: false, on_sensor: false }).collect(),
                pupil_fraction: di.map(|_| 0.0),
            })
        }
    };
    let mut paths = vec![];
    let mut vignetted = true;
    let mut on_sensor = false;
    for &index in &indices {
        let fits = field_window(table, &f, index, iris)?;
        let survives = fits.iter().any(|x| x.is_some());
        let lands = survives && fits.iter().any(|x| lands_on_sensor(x.as_deref(), f.axis, sensor, margin));
        if survives {
            vignetted = false;
        }
        if lands {
            on_sensor = true;
        }
        paths.push(PathReach { index, survives, on_sensor: lands });
    }
    let pupil_fraction = match di {
        None => None,
        Some(di) => {
            let axis_fit = table.fit(0, di, iris)?;
            let a = table.fit(f.k, di, iris)?;
            let b = table.fit(f.k + 1, di, iris)?;
            let area = a.as_ref().map_or(0.0, |x| x.area) * (1.0 - f.w) + b.as_ref().map_or(0.0, |x| x.area) * f.w;
            Some(axis_fit.map_or(0.0, |x| area / x.area))
        }
    };
    Ok(FieldReach { vignetted, on_sensor, paths, pupil_fraction })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_traced_across_cores_fill_the_table_the_serial_fits_fill() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lenses/patents/photo/JP2001-083421_Example01P.json");
        let rig = Rig::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut serial = FieldTable::for_rig(&rig).unwrap();
        let mut parallel = FieldTable::for_rig(&rig).unwrap();
        let n = serial.paths.len().min(40);
        // Buckets in and around the table, a repeat, and one past its end, for every path.
        let keys: Vec<(i64, usize)> =
            [3i64, 0, 1, 2, 3, 12, serial.last_bucket, serial.last_bucket + 1, -1].iter().flat_map(|&k| (0..n).map(move |i| (k, i))).collect();
        parallel.probe_missing(&keys[..keys.len() / 2]);
        parallel.probe_missing(&keys);
        for &(k, i) in &keys {
            let a = serial.fit(k, i, 0.8).unwrap();
            let b = parallel.fit(k, i, 0.8).unwrap();
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "fit {k} {i}");
        }
        assert_eq!(serial.geometry.len(), parallel.geometry.len());
        assert_eq!(serial.current().arrays.len(), parallel.current().arrays.len());
        for (key, p) in &serial.geometry {
            // Debug prints every float with the digits that read back to the same bits.
            assert_eq!(format!("{p:?}"), format!("{:?}", parallel.geometry[key]), "probe {key:?}");
            let bits = |t: &Rc<Vec<f64>>| t.iter().map(|v| v.to_bits()).collect::<Vec<u64>>();
            assert_eq!(bits(&serial.current().arrays[key]), bits(&parallel.current().arrays[key]), "throughput {key:?}");
        }
    }
}
