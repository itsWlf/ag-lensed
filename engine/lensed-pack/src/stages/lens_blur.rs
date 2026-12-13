// Lens blur stage tables: the field varying PSF atlas and its taps (core/psf.js).
// buildPsfAtlas traces a spot per field node and wavelength, bins it into a kernel per node and channel, and packs the kernels into a tap list and an rgba16float 3D texture.

use std::f64::consts::PI;

use lensed_core::color::{spectral_rgb_weights, WorkingSpace};
use lensed_core::iris::iris_edge_radius;
use lensed_core::rig::LENS_BLUR_MAX_RADIUS_PX;
use lensed_core::sensor::pixel_to_sensor;
use lensed_core::trace::{intersect_surface, trace_sequence, Encounter, Vec3};
use lensed_core::util::{hypot2, hypot3};
use lensed_core::{encounter_sequence, medium_indices, propagate_to_z, Lens, Rig, SurfaceType};

use crate::bytes::padded_to;
use crate::incremental::Recent;
use crate::optics::iris_scale_of;
use crate::scene;
use crate::stages::StageContext;
use crate::stmap::{chief_ray_from_sensor, stmap_setup, trace_forward, StmapSetup, CHROMATIC_LAMBDAS_NM, SOLVER, STMAP_LAMBDA_NM};
use crate::Error;

// Object distances at or beyond this many millimeters are a parallel beam, FOCUS_INFINITY_MM in core/psf.js.
pub const FOCUS_INFINITY_MM: f64 = 1e15;

// The aim region starts at this multiple of the linearized iris outline, AIM_MARGIN in core/psf.js.
pub const AIM_MARGIN: f64 = 1.1;

// A surviving ray whose linearized stop hit lies beyond this fraction of the aim region grows the region, AIM_BORDER in core/psf.js.
pub const AIM_BORDER: f64 = 0.92;

// Growth factor of the aim region per retry, AIM_GROWTH in core/psf.js.
pub const AIM_GROWTH: f64 = 1.5;

// Retries of the aim region per node at most, AIM_RETRIES in core/psf.js.
pub const AIM_RETRIES: u32 = 3;

// The Airy pattern is cut at this dark ring, AIRY_ZEROS in core/psf.js.
pub const AIRY_ZEROS: usize = 4;

// First zeros of J1 (Abramowitz and Stegun, Handbook of Mathematical Functions, table 9.5), J1_ZEROS in core/psf.js.
const J1_ZEROS: [f64; 6] = [3.831706, 7.015587, 10.173468, 13.323692, 16.470630, 19.615859];

// Subsamples per axis of a texel for the Airy pattern, AIRY_SUBSAMPLES in core/psf.js.
pub const AIRY_SUBSAMPLES: usize = 4;

// Largest lensBlur.maxRadiusPx, PSF_MAX_RADIUS_PX in core/psf.js.
pub const PSF_MAX_RADIUS_PX: f64 = LENS_BLUR_MAX_RADIUS_PX;

// The lens_blur section of the packed scene for a frame whose rig enables the stage.
// The atlas is built for the rig at the size the plate effects are drawn at (at_plate_effects_size).
// A build that fails leaves the stage without an atlas, so the section is None.
pub fn pack(ctx: &StageContext) -> Result<Option<scene::LensBlur>, Error> {
    pack_cached(ctx, &mut AtlasCache::default())
}

// The sections of the last two rigs packed, without their mix and edge, keyed on the parts of the rig their atlas was built from (crate::incremental::lens_blur_key).
// While `deferred` is set, an atlas the cache lacks is left to a job of the host (crate::probes): the pack has no section, so the plate draws without the blur, and `pending` names the key it waits for.
#[derive(Default)]
pub struct AtlasCache {
    atlases: Recent<Rig, Option<scene::LensBlur>>,
    pub(crate) deferred: bool,
    pub(crate) pending: Option<Rig>,
    // The jobs handed out, by number.
    jobs: Vec<(u32, Rig)>,
    next_job: u32,
}

impl AtlasCache {
    // The number of the job that builds the atlas the last pack lacked, when none is out for it.
    pub(crate) fn next_job(&mut self) -> Option<u32> {
        let key = self.pending.as_ref()?;
        if self.jobs.iter().any(|(_, k)| k == key) {
            return None;
        }
        self.next_job = self.next_job.wrapping_add(1);
        self.jobs.push((self.next_job, key.clone()));
        Some(self.next_job)
    }

    // Keeps the section job `id` built (atlas_job), or forgets the job with None; true when the last pack waited for it.
    pub(crate) fn insert(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        let Some(at) = self.jobs.iter().position(|(n, _)| *n == id) else { return Ok(false) };
        let (_, key) = self.jobs.remove(at);
        let Some(bytes) = bytes else { return Ok(false) };
        let (echo, section): (String, Option<scene::LensBlur>) = scene::tables_from_bytes(bytes.to_vec())?;
        if echo != serde_json::to_string(&key).unwrap_or_default() {
            return Err(Error::new("lens blur job: the atlas was built for another rig"));
        }
        let waited = self.pending.as_ref() == Some(&key);
        if waited {
            self.pending = None;
        }
        self.atlases.insert(key, section, 2);
        Ok(waited)
    }
}

// The bytes AtlasCache::insert takes for the lens blur section of a rig, built on any thread: the parts of the rig the atlas reads as JSON text, and the section.
pub fn atlas_job(rig: &Rig) -> Result<Vec<u8>, Error> {
    let echo = serde_json::to_string(&crate::incremental::lens_blur_key(rig)).map_err(|e| Error::new(e.to_string()))?;
    scene::tables_to_bytes(&(echo, build_section(rig)))
}

// As pack, building the atlas only when the parts of the rig it reads differ from those `cache` holds it for.
pub fn pack_cached(ctx: &StageContext, cache: &mut AtlasCache) -> Result<Option<scene::LensBlur>, Error> {
    let rig = ctx.rig;
    let key = crate::incremental::lens_blur_key(rig);
    if !cache.atlases.touch(&key) {
        if cache.deferred {
            // The host builds the atlas; until it arrives the plate draws without the blur.
            cache.pending = Some(key);
            return Ok(None);
        }
        cache.atlases.insert(key, build_section(rig), 2);
    }
    cache.pending = None;
    let section = cache.atlases.first().expect("the atlas of the rig");
    Ok(section.clone().map(|mut s| {
        s.mix = rig.lens_blur.mix as f32;
        s.edge = u32::from(rig.lens_blur.edge == "repeat");
        s
    }))
}

// The rig with its sensor resolution at render.plateEffectsOutput, the size the lens blur is drawn at and its atlas is built for.
pub fn at_plate_effects_size(rig: &Rig) -> Rig {
    let mut r = rig.clone();
    let s = rig.render.plate_effects_output;
    r.sensor.cols = lensed_core::resample::scaled(rig.sensor.cols, s);
    r.sensor.rows = lensed_core::resample::scaled(rig.sensor.rows, s);
    r
}

// The section without its mix and edge, or None when the build fails.
fn build_section(rig: &Rig) -> Option<scene::LensBlur> {
    let atlas = build_psf_atlas(&at_plate_effects_size(rig)).ok()?;
    let taps: Vec<u8> = atlas.taps.iter().flat_map(|v| v.to_le_bytes()).collect();
    let data: Vec<u8> = atlas.half.iter().flat_map(|v| v.to_le_bytes()).collect();
    Some(scene::LensBlur {
        cols: atlas.cols,
        rows: atlas.rows,
        mix: 0.0,
        edge: 0,
        // The psfTaps buffer is created at max(8, bytes) and written with the taps.
        taps: scene::Blob(padded_to(taps, 8)),
        atlas: scene::PsfAtlas {
            field_cols: atlas.field_cols as u32,
            field_rows: atlas.field_rows as u32,
            tap_count: atlas.tap_count as u32,
            data: scene::Blob(data),
        },
    })
}

// The parts of a PSF atlas the GPU reads, from buildPsfAtlas in core/psf.js.
#[derive(Clone, Debug)]
pub struct PsfAtlas {
    pub cols: u32,
    pub rows: u32,
    pub field_cols: usize,
    pub field_rows: usize,
    pub radius: usize,
    pub size: usize,
    // Node (i, j) at (j * fieldCols + i), then channel, then texel row and column, as `kernels` in core/psf.js.
    pub kernels: Vec<f64>,
    pub tap_count: usize,
    // Pixel offsets (dcol, drow) per tap.
    pub taps: Vec<i32>,
    // Float16 bits per tap, node row, node column, and channel (with a zero fourth channel).
    pub half: Vec<u16>,
    // Number of representative nodes traced.
    pub traced_nodes: usize,
}

// Bessel function J1 by the polynomial approximations of Abramowitz and Stegun 9.4.4 and 9.4.6, besselJ1 in core/psf.js.
pub fn bessel_j1(x: f64) -> f64 {
    let ax = x.abs();
    if ax <= 3.0 {
        let t = (x / 3.0) * (x / 3.0);
        return x * (0.5 + t * (-0.56249985 + t * (0.21093573 + t * (-0.03954289 + t * (0.00443319 + t * (-0.00031761 + t * 0.00001109))))));
    }
    let t = 3.0 / ax;
    let f1 = 0.79788456 + t * (0.00000156 + t * (0.01659667 + t * (0.00017105 + t * (-0.00249511 + t * (0.00113653 + t * -0.00020033)))));
    let th = ax - 2.35619449 + t * (0.12499612 + t * (0.0000565 + t * (-0.00637879 + t * (0.00074348 + t * (0.00079824 + t * -0.00029166)))));
    let j = (f1 * th.cos()) / ax.sqrt();
    if x < 0.0 {
        -j
    } else {
        j
    }
}

// Airy intensity (2 J1(v) / v)^2, 1 at v = 0, airy in core/psf.js.
pub fn airy(v: f64) -> f64 {
    if v.abs() < 1e-8 {
        return 1.0;
    }
    let a = (2.0 * bessel_j1(v)) / v;
    a * a
}

// Rounds a number to the nearest float16 and returns its bits (round to nearest even, overflow to infinity), toHalfBits in core/psf.js.
// The number is first stored in a Float32Array, so it is rounded to float32 before float16.
pub fn to_half_bits(value: f64) -> u16 {
    let x = (value as f32).to_bits();
    let sign = (x >> 16) & 0x8000;
    let exp = ((x >> 23) & 0xff) as i32;
    let mut mant = x & 0x7fffff;
    if exp == 0xff {
        return (sign | 0x7c00 | if mant != 0 { 0x200 } else { 0 }) as u16;
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return (sign | 0x7c00) as u16;
    }
    if e <= 0 {
        if e < -10 {
            return sign as u16;
        }
        mant |= 0x800000;
        let shift = (14 - e) as u32;
        let mut half = mant >> shift;
        let rest = mant & ((1 << shift) - 1);
        let mid = 1 << (shift - 1);
        if rest > mid || (rest == mid && (half & 1) != 0) {
            half += 1;
        }
        return (sign | half) as u16;
    }
    let mut half = ((e as u32) << 10) | (mant >> 13);
    let rest = mant & 0x1fff;
    if rest > 0x1000 || (rest == 0x1000 && (half & 1) != 0) {
        half += 1;
    }
    (sign | half) as u16
}

// The number a float16 bit pattern holds, fromHalfBits in core/psf.js.
pub fn from_half_bits(h: u16) -> f64 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let mant = (h & 0x3ff) as f64;
    if exp == 0 {
        return sign * mant * 2f64.powi(-24);
    }
    if exp == 0x1f {
        return if mant != 0.0 { f64::NAN } else { sign * f64::INFINITY };
    }
    sign * (1.0 + mant / 1024.0) * 2f64.powi(exp - 15)
}

// Rounds a number to the nearest float16 value, roundHalf in core/psf.js.
pub fn round_half(value: f64) -> f64 {
    from_half_bits(to_half_bits(value))
}

// Mirror symmetry of the lens and iris across x = 0 and across y = 0, psfSymmetry in core/psf.js.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Symmetry {
    pub mirror_x: bool,
    pub mirror_y: bool,
}

pub fn psf_symmetry(rig: &Rig) -> Symmetry {
    let mut lens_mirror = true;
    for s in &rig.lens.surfaces {
        if matches!(s.kind, SurfaceType::Cylinder | SurfaceType::Biconic) && (2.0 * s.axis.unwrap_or(0.0)).sin().abs() > 1e-12 {
            lens_mirror = false;
        }
    }
    let iris = &rig.iris;
    let mut iris_x = true;
    let mut iris_y = true;
    if iris.blades >= 3 {
        let steps = 720;
        for k in 0..steps {
            let phi = (2.0 * PI * (k as f64 + 0.5)) / steps as f64;
            let r = iris_edge_radius(iris, 1.0, phi);
            if (iris_edge_radius(iris, 1.0, PI - phi) - r).abs() > 1e-9 {
                iris_x = false;
            }
            if (iris_edge_radius(iris, 1.0, -phi) - r).abs() > 1e-9 {
                iris_y = false;
            }
        }
    }
    Symmetry { mirror_x: lens_mirror && iris_x, mirror_y: lens_mirror && iris_y }
}

// The sensor pixel (col, row) of node (i, j) of a fieldCols by fieldRows grid, psfNodePixel in core/psf.js.
pub fn psf_node_pixel(cols: u32, rows: u32, field_cols: usize, field_rows: usize, i: usize, j: usize) -> [f64; 2] {
    [(i as f64 * cols as f64) / (field_cols as f64 - 1.0), (j as f64 * rows as f64) / (field_rows as f64 - 1.0)]
}

// Inverse of a 2 by 2 matrix [a, b, c, d] (row major), invert2 in core/psf.js.
fn invert2(m: [f64; 4]) -> Option<[f64; 4]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !(det.abs() > 0.0) || !det.is_finite() {
        return None;
    }
    Some([m[3] / det, -m[1] / det, -m[2] / det, m[0] / det])
}

// One wavelength of the trace and its media, an entry of `waves` in buildPsfAtlas.
struct Wave {
    lambda: f64,
    media: Vec<f64>,
}

// What the node traces read, ctx in buildPsfAtlas.
struct Ctx<'a> {
    rig: &'a Rig,
    lens: &'a Lens,
    setup: StmapSetup,
    waves: Vec<Wave>,
    sequence: Vec<Encounter>,
    n550: Vec<f64>,
    stop: usize,
    stop_sd: f64,
    iris_scale: f64,
    pupil_samples: usize,
    pitch_x: f64,
    pitch_y: f64,
    n_image: f64,
}

// The surviving rays of one wavelength: sensor hit, weight, and image space direction cosines.
#[derive(Default, Clone)]
struct Hits {
    x: Vec<f64>,
    y: Vec<f64>,
    w: Vec<f64>,
    dx: Vec<f64>,
    dy: Vec<f64>,
}

// The spot of one node at every wavelength, the result of traceNode in core/psf.js.
struct Node {
    d: Vec3,
    aim: [f64; 2],
    hits: Vec<Hits>,
    chief: [[f64; 2]; 3],
    empty: bool,
}

// Stop plane hit of a ray from `origin` along `dir`, traced without clipping, stopPoint in core/psf.js.
fn stop_point(lens: &Lens, n: &[f64], stop: usize, origin: Vec3, dir: Vec3) -> Option<[f64; 2]> {
    let ray = trace_forward(lens, n, origin, dir, 0, stop)?;
    let t = intersect_surface(&lens.surfaces[stop], &ray.p, &ray.d);
    if t < 0.0 {
        return None;
    }
    Some([ray.p[0] + t * ray.d[0], ray.p[1] + t * ray.d[1]])
}

// A ray from the object point (or the parallel beam) through an aim, rayFor in traceNode.
struct AimRay {
    o: Vec3,
    dir: Vec3,
    weight: f64,
}

// Traces the spot of one node at every wavelength, traceNode in core/psf.js.
// Returns None when the node has no chief ray, and an error when the focus plane lies in front of the aim plane.
fn trace_node(ctx: &Ctx, x: f64, y: f64) -> Result<Option<Node>, Error> {
    let lens = ctx.lens;
    let setup = &ctx.setup;
    let rig = ctx.rig;
    let Some(back) = chief_ray_from_sensor(lens, setup, x, y, &ctx.n550) else { return Ok(None) };
    let d = back.d;
    let za = setup.start_z;
    let w = [-d[0], -d[1], -d[2]];
    // The chief ray's aim: where its object space line crosses the aim plane.
    let ta = (za - back.p[2]) / d[2];
    let chief_q = [back.p[0] + ta * d[0], back.p[1] + ta * d[1]];
    let f = rig.sensor.focus_distance_mm;
    let mut p: Option<Vec3> = None;
    if f.is_finite() && f < FOCUS_INFINITY_MM {
        let t = (-f - za) / w[2];
        let pp = [chief_q[0] + w[0] * t, chief_q[1] + w[1] * t, -f];
        if !(pp[2] < za) {
            return Err(Error::new("lensBlur: sensor.focusDistanceMm lies in front of the aim plane of the lens"));
        }
        p = Some(pp);
    }
    let ray_for = |ax: f64, ay: f64| -> AimRay {
        match p {
            None => AimRay { o: [ax, ay, za], dir: w, weight: 1.0 },
            Some(pp) => {
                let v = [ax - pp[0], ay - pp[1], za - pp[2]];
                let r = hypot3(v[0], v[1], v[2]);
                AimRay { o: pp, dir: [v[0] / r, v[1] / r, v[2] / r], weight: (v[2] / (r * r * r)) * (pp[2] * pp[2]) }
            }
        }
    };
    let a0 = chief_q;
    let s0r = ray_for(a0[0], a0[1]);
    let s0 = stop_point(lens, &ctx.n550, ctx.stop, s0r.o, s0r.dir);
    let eps = SOLVER.offset_step;
    let sxr = ray_for(a0[0] + eps, a0[1]);
    let syr = ray_for(a0[0], a0[1] + eps);
    let sx = stop_point(lens, &ctx.n550, ctx.stop, sxr.o, sxr.dir);
    let sy = stop_point(lens, &ctx.n550, ctx.stop, syr.o, syr.dir);
    let (Some(s0), Some(sx), Some(sy)) = (s0, sx, sy) else { return Ok(None) };
    let j = [(sx[0] - s0[0]) / eps, (sy[0] - s0[0]) / eps, (sx[1] - s0[1]) / eps, (sy[1] - s0[1]) / eps];
    let Some(ji) = invert2(j) else { return Ok(None) };
    let r_stop = ctx.iris_scale * ctx.stop_sd;
    let n = ctx.pupil_samples;
    let mut margin = AIM_MARGIN;
    let mut attempt = 0;
    loop {
        let rr = margin * r_stop;
        let hx = rr * hypot2(ji[0], ji[1]);
        let hy = rr * hypot2(ji[2], ji[3]);
        let mut hits = vec![Hits::default(); ctx.waves.len()];
        let mut border = 0usize;
        for gy in 0..n {
            let ty = -1.0 + (2.0 * gy as f64 + 1.0) / n as f64;
            for gx in 0..n {
                let tx = -1.0 + (2.0 * gx as f64 + 1.0) / n as f64;
                let da = [tx * hx, ty * hy];
                let lx = j[0] * da[0] + j[1] * da[1];
                let ly = j[2] * da[0] + j[3] * da[1];
                let lr = hypot2(lx, ly);
                if lr > rr {
                    continue;
                }
                let edge = iris_edge_radius(&rig.iris, ctx.iris_scale, ly.atan2(lx)) * ctx.stop_sd;
                if lr > margin * edge {
                    continue;
                }
                let ray = ray_for(a0[0] + da[0], a0[1] + da[1]);
                for (k, wave) in ctx.waves.iter().enumerate() {
                    let res = trace_sequence(lens, &ray.o, &ray.dir, wave.lambda, &wave.media, &ctx.sequence, false);
                    if !res.alive {
                        continue;
                    }
                    let Some([u, v]) = res.stop_uv else { continue };
                    if hypot2(u, v) > iris_edge_radius(&rig.iris, ctx.iris_scale, v.atan2(u)) {
                        continue;
                    }
                    let Some(hit) = propagate_to_z(&res.pos, &res.dir, rig.sensor.z.mm()) else { continue };
                    let h = &mut hits[k];
                    h.x.push(hit[0]);
                    h.y.push(hit[1]);
                    h.w.push(ray.weight);
                    h.dx.push(res.dir[0]);
                    h.dy.push(res.dir[1]);
                    if lr > AIM_BORDER * margin * edge {
                        border += 1;
                    }
                }
            }
        }
        if border > 0 && attempt < AIM_RETRIES {
            margin *= AIM_GROWTH;
            attempt += 1;
            continue;
        }
        // traceNode also reports node.transmission, which the GPU tables do not carry.
        return Ok(Some(Node { d, aim: a0, hits, chief: [[x, y]; 3], empty: false }));
    }
}

// Sensor point of the chief ray of a node's direction at another wavelength, traced without clipping, chiefSensorPoint in core/psf.js.
fn chief_sensor_point(ctx: &Ctx, node: &Node, lambda_nm: f64) -> Result<Option<[f64; 2]>, Error> {
    let lens = ctx.lens;
    let setup = &ctx.setup;
    let n = medium_indices(lens, lambda_nm)?;
    let za = setup.start_z;
    let w = [-node.d[0], -node.d[1], -node.d[2]];
    let res = |q: [f64; 2]| stop_point(lens, &n, ctx.stop, [q[0], q[1], za], w);
    let mut q = node.aim;
    let Some(mut r) = res(q) else { return Ok(None) };
    let h = SOLVER.offset_step;
    let mut it = 0;
    while it < SOLVER.iterations && hypot2(r[0], r[1]) >= SOLVER.converged_mm {
        let (Some(rx), Some(ry)) = (res([q[0] + h, q[1]]), res([q[0], q[1] + h])) else { return Ok(None) };
        let Some(inv) = invert2([(rx[0] - r[0]) / h, (ry[0] - r[0]) / h, (rx[1] - r[1]) / h, (ry[1] - r[1]) / h]) else { return Ok(None) };
        q = [q[0] - (inv[0] * r[0] + inv[1] * r[1]), q[1] - (inv[2] * r[0] + inv[3] * r[1])];
        let Some(next) = res(q) else { return Ok(None) };
        r = next;
        it += 1;
    }
    if hypot2(r[0], r[1]) > SOLVER.accept_mm {
        return Ok(None);
    }
    let Some(ray) = trace_forward(lens, &n, [q[0], q[1], za], w, 0, lens.surfaces.len()) else { return Ok(None) };
    if !(ray.d[2] > 0.0) {
        return Ok(None);
    }
    let s = (setup.sensor_z - ray.p[2]) / ray.d[2];
    Ok(if s >= 0.0 { Some([ray.p[0] + s * ray.d[0], ray.p[1] + s * ray.d[1]]) } else { None })
}

// Elliptical Airy kernel of one spot on a (2 A + 1)^2 texel grid in sensor pixels, airyKernel in core/psf.js.
// Returns (A, data) or None when the cone is degenerate.
fn airy_kernel(ctx: &Ctx, h: &Hits, lambda_nm: f64, a: usize) -> Option<(usize, Vec<f64>)> {
    let mut sw = 0.0;
    let mut mx = 0.0;
    let mut my = 0.0;
    for i in 0..h.w.len() {
        sw += h.w[i];
        mx += h.w[i] * h.dx[i];
        my += h.w[i] * h.dy[i];
    }
    if !(sw > 0.0) {
        return None;
    }
    mx /= sw;
    my /= sw;
    let mut cxx = 0.0;
    let mut cxy = 0.0;
    let mut cyy = 0.0;
    for i in 0..h.w.len() {
        let ex = h.dx[i] - mx;
        let ey = h.dy[i] - my;
        cxx += h.w[i] * ex * ex;
        cxy += h.w[i] * ex * ey;
        cyy += h.w[i] * ey * ey;
    }
    cxx /= sw;
    cxy /= sw;
    cyy /= sw;
    // Eigen decomposition of the 2 by 2 covariance.
    let tr = cxx + cyy;
    let disc = (((cxx - cyy) * (cxx - cyy)) / 4.0 + cxy * cxy).max(0.0).sqrt();
    let l1 = tr / 2.0 + disc;
    let l2 = (tr / 2.0 - disc).max(0.0);
    let ang = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let e1 = [ang.cos(), ang.sin()];
    let e2 = [-e1[1], e1[0]];
    let n_img = ctx.n_image;
    let na1 = n_img * 2.0 * l1.sqrt();
    let na2 = n_img * 2.0 * l2.sqrt();
    if !(na2 > 0.0) {
        return None;
    }
    let lambda_mm = lambda_nm * 1e-6;
    let k = (2.0 * PI) / lambda_mm;
    let v_max = J1_ZEROS[AIRY_ZEROS - 1];
    let size = 2 * a + 1;
    let mut data = vec![0.0; size * size];
    let s = AIRY_SUBSAMPLES;
    let ai = a as i64;
    let mut sum = 0.0;
    for r in -ai..=ai {
        for c in -ai..=ai {
            let mut acc = 0.0;
            for sy in 0..s {
                for sx in 0..s {
                    let pc = c as f64 - 0.5 + (sx as f64 + 0.5) / s as f64;
                    let pr = r as f64 - 0.5 + (sy as f64 + 0.5) / s as f64;
                    // Pixel offsets to sensor millimeters: col grows with -x, row grows with +y.
                    let qx = -pc * ctx.pitch_x;
                    let qy = pr * ctx.pitch_y;
                    let v = k * hypot2(na1 * (qx * e1[0] + qy * e1[1]), na2 * (qx * e2[0] + qy * e2[1]));
                    if v <= v_max {
                        acc += airy(v);
                    }
                }
            }
            data[((r + ai) as usize) * size + (c + ai) as usize] = acc;
            sum += acc;
        }
    }
    if !(sum > 0.0) {
        return None;
    }
    for x in data.iter_mut() {
        *x /= sum;
    }
    Some((a, data))
}

// Airy support radius in pixels of a spot, airyRadiusPx in core/psf.js.
fn airy_radius_px(ctx: &Ctx, h: &Hits, lambda_nm: f64) -> f64 {
    let mut sw = 0.0;
    let mut mx = 0.0;
    let mut my = 0.0;
    for i in 0..h.w.len() {
        sw += h.w[i];
        mx += h.w[i] * h.dx[i];
        my += h.w[i] * h.dy[i];
    }
    if !(sw > 0.0) {
        return 0.0;
    }
    mx /= sw;
    my /= sw;
    let mut cxx = 0.0;
    let mut cxy = 0.0;
    let mut cyy = 0.0;
    for i in 0..h.w.len() {
        let ex = h.dx[i] - mx;
        let ey = h.dy[i] - my;
        cxx += h.w[i] * ex * ex;
        cxy += h.w[i] * ex * ey;
        cyy += h.w[i] * ey * ey;
    }
    let tr = (cxx + cyy) / sw;
    let disc = (((cxx - cyy) / sw).powi(2) / 4.0 + (cxy / sw).powi(2)).max(0.0).sqrt();
    let l2 = (tr / 2.0 - disc).max(0.0);
    let na2 = ctx.n_image * 2.0 * l2.sqrt();
    if !(na2 > 0.0) {
        return PSF_MAX_RADIUS_PX;
    }
    let r_mm = (J1_ZEROS[AIRY_ZEROS - 1] * lambda_nm * 1e-6) / (2.0 * PI * na2);
    (r_mm / ctx.pitch_x.min(ctx.pitch_y)).ceil() + 1.0
}

// Convolves a size by size spot with an Airy kernel and keeps the size by size center, convolveCrop in core/psf.js.
fn convolve_crop(spot: &[f64], size: usize, ak: &(usize, Vec<f64>)) -> Vec<f64> {
    let mut out = vec![0.0; size * size];
    let a = ak.0 as i64;
    let as_ = (2 * a + 1) as usize;
    let sz = size as i64;
    for r in 0..sz {
        for c in 0..sz {
            let v = spot[(r * sz + c) as usize];
            if v == 0.0 {
                continue;
            }
            for br in -a..=a {
                let rr = r + br;
                if rr < 0 || rr >= sz {
                    continue;
                }
                for bc in -a..=a {
                    let cc = c + bc;
                    if cc < 0 || cc >= sz {
                        continue;
                    }
                    out[(rr * sz + cc) as usize] += v * ak.1[((br + a) as usize) * as_ + (bc + a) as usize];
                }
            }
        }
    }
    out
}

// Sets negative texels of one channel to 0 and normalizes it to 1; an empty channel becomes a delta, normalizeChannel in core/psf.js.
fn normalize_channel(k: &mut [f64], o: usize, area: usize, radius: usize) {
    let mut sum = 0.0;
    for t in 0..area {
        if k[o + t] < 0.0 {
            k[o + t] = 0.0;
        }
        sum += k[o + t];
    }
    if sum > 0.0 {
        for t in 0..area {
            k[o + t] /= sum;
        }
    } else {
        let size = 2 * radius + 1;
        k[o + radius * size + radius] = 1.0;
    }
}

// Writes a representative kernel into the atlas, mirrored in columns (fx) and rows (fy), writeMirrored in core/psf.js.
fn write_mirrored(dst: &mut [f64], o: usize, src: &[f64], size: usize, fx: bool, fy: bool) {
    let area = size * size;
    for c in 0..3 {
        for r in 0..size {
            let sr = if fy { size - 1 - r } else { r };
            for q in 0..size {
                let sq = if fx { size - 1 - q } else { q };
                dst[o + c * area + r * size + q] = src[c * area + sr * size + sq];
            }
        }
    }
}

// A traced representative node, the entries of `traced` in buildPsfAtlas.
struct Traced {
    node: Option<Node>,
}

// Builds the PSF atlas of a normalized rig at its sensor cols and rows, buildPsfAtlas in core/psf.js with default options.
pub fn build_psf_atlas(rig: &Rig) -> Result<PsfAtlas, Error> {
    let lb = &rig.lens_blur;
    let cols = rig.sensor.cols;
    let rows = rig.sensor.rows;
    let field_cols = lb.field_samples[0] as usize;
    let field_rows = lb.field_samples[1] as usize;
    let lens = &rig.lens;
    let setup = stmap_setup(rig)?;
    let lambdas = lensed_core::color::wavelength_samples(rig.render.wavelengths as usize);
    let spectral = spectral_rgb_weights(&lambdas, WorkingSpace::Rec709);
    let sequence = encounter_sequence(lens, None)?;
    let mut waves = Vec::with_capacity(lambdas.len());
    for &lambda in &lambdas {
        waves.push(Wave { lambda, media: medium_indices(lens, lambda)? });
    }
    let n550 = medium_indices(lens, STMAP_LAMBDA_NM)?;
    let n_image = n550[lens.surfaces.len()];
    let ctx = Ctx {
        rig,
        lens,
        setup,
        waves,
        sequence,
        n550,
        stop: setup.stop,
        stop_sd: lens.surfaces[setup.stop].semi_diameter,
        iris_scale: iris_scale_of(rig)?,
        pupil_samples: lb.pupil_samples as usize,
        pitch_x: rig.sensor.width / cols as f64,
        pitch_y: rig.sensor.height / rows as f64,
        n_image,
    };
    let symmetry = psf_symmetry(rig);

    // Representative node of (i, j) under the symmetry, and whether it is mirrored in x and in y.
    let rep_of = |i: usize, j: usize| -> (usize, usize, bool, bool) {
        let (mut ri, mut rj, mut fx, mut fy) = (i, j, false, false);
        if symmetry.mirror_x && 2 * i < field_cols - 1 {
            ri = field_cols - 1 - i;
            fx = true;
        }
        if symmetry.mirror_y && 2 * j < field_rows - 1 {
            rj = field_rows - 1 - j;
            fy = true;
        }
        (ri, rj, fx, fy)
    };

    // Trace the representative nodes, keyed rj * fieldCols + ri, in the order the JavaScript Map holds them.
    let node_count = field_cols * field_rows;
    let mut traced: Vec<Option<Traced>> = (0..node_count).map(|_| None).collect();
    let mut order: Vec<usize> = vec![];
    for j in 0..field_rows {
        for i in 0..field_cols {
            let (ri, rj, _, _) = rep_of(i, j);
            let key = rj * field_cols + ri;
            if traced[key].is_some() {
                continue;
            }
            let [col, row] = psf_node_pixel(cols, rows, field_cols, field_rows, ri, rj);
            let [x, y] = pixel_to_sensor(rig, col, row);
            let mut node = trace_node(&ctx, x, y)?;
            if let Some(nd) = node.as_mut() {
                for (c, &lc) in CHROMATIC_LAMBDAS_NM.iter().enumerate() {
                    let p = if lc == STMAP_LAMBDA_NM { Some([x, y]) } else { chief_sensor_point(&ctx, nd, lc)? };
                    nd.chief[c] = p.unwrap_or([x, y]);
                }
                if nd.hits.iter().all(|h| h.x.is_empty()) {
                    nd.empty = true;
                }
            }
            traced[key] = Some(Traced { node });
            order.push(key);
        }
    }

    // Kernel radius from the largest offset of any ray, plus the Airy support.
    let mut need = 0.0f64;
    let mut airy_need = 0.0f64;
    for &key in &order {
        let Some(node) = traced[key].as_ref().and_then(|t| t.node.as_ref()) else { continue };
        if node.empty {
            continue;
        }
        for k in 0..ctx.waves.len() {
            let h = &node.hits[k];
            for c in 0..3 {
                let [cx, cy] = node.chief[c];
                for m in 0..h.x.len() {
                    let dc = (h.x[m] - cx).abs() / ctx.pitch_x;
                    let dr = (h.y[m] - cy).abs() / ctx.pitch_y;
                    need = need.max(dc.max(dr).ceil() + 1.0);
                }
            }
            if lb.diffraction {
                airy_need = airy_need.max(airy_radius_px(&ctx, h, lambdas[k]));
            }
        }
    }
    let radius = 0.0f64.max((lb.max_radius_px as f64).min(need + airy_need)) as usize;
    let size = 2 * radius + 1;
    let area = size * size;

    // Kernels of the representative nodes.
    let mut rep_kernels: Vec<Option<Vec<f64>>> = vec![None; node_count];
    let mut spot = vec![0.0; area];
    for &key in &order {
        let Some(node) = traced[key].as_ref().and_then(|t| t.node.as_ref()) else { continue };
        if node.empty {
            continue;
        }
        let mut out = vec![0.0; 3 * area];
        for k in 0..ctx.waves.len() {
            let h = &node.hits[k];
            let mut total = 0.0;
            for m in 0..h.w.len() {
                total += h.w[m];
            }
            if !(total > 0.0) {
                continue;
            }
            let ak = if lb.diffraction { airy_kernel(&ctx, h, lambdas[k], (radius as f64).min(airy_radius_px(&ctx, h, lambdas[k])) as usize) } else { None };
            for c in 0..3 {
                let wc = spectral[k][c];
                if wc == 0.0 {
                    continue;
                }
                spot.fill(0.0);
                let [cx, cy] = node.chief[c];
                for m in 0..h.x.len() {
                    let fc = -(h.x[m] - cx) / ctx.pitch_x + radius as f64;
                    let fr = (h.y[m] - cy) / ctx.pitch_y + radius as f64;
                    let c0 = fc.floor();
                    let r0 = fr.floor();
                    let tx = fc - c0;
                    let ty = fr - r0;
                    let wgt = h.w[m] / total;
                    for b in 0..2 {
                        let rr = r0 + b as f64;
                        if rr < 0.0 || rr >= size as f64 {
                            continue;
                        }
                        let wy = if b == 1 { ty } else { 1.0 - ty };
                        for a in 0..2 {
                            let cc = c0 + a as f64;
                            if cc < 0.0 || cc >= size as f64 {
                                continue;
                            }
                            spot[rr as usize * size + cc as usize] += wgt * wy * if a == 1 { tx } else { 1.0 - tx };
                        }
                    }
                }
                let o = c * area;
                match &ak {
                    Some(ak) => {
                        let src = convolve_crop(&spot, size, ak);
                        for t in 0..area {
                            out[o + t] += wc * src[t];
                        }
                    }
                    None => {
                        for t in 0..area {
                            out[o + t] += wc * spot[t];
                        }
                    }
                }
            }
        }
        for c in 0..3 {
            normalize_channel(&mut out, c * area, area, radius);
        }
        rep_kernels[key] = Some(out);
    }

    // Fill every node, mirroring representative kernels, and give nodes without a kernel the nearest valid one.
    let mut kernels = vec![0.0; node_count * 3 * area];
    let mut valid: Vec<(usize, usize)> = vec![];
    let mut invalid: Vec<(usize, usize)> = vec![];
    for j in 0..field_rows {
        for i in 0..field_cols {
            let (ri, rj, fx, fy) = rep_of(i, j);
            let key = rj * field_cols + ri;
            match &rep_kernels[key] {
                Some(base) => {
                    write_mirrored(&mut kernels, (j * field_cols + i) * 3 * area, base, size, fx, fy);
                    valid.push((i, j));
                }
                None => invalid.push((i, j)),
            }
        }
    }
    for &(ni, nj) in &invalid {
        let o = (nj * field_cols + ni) * 3 * area;
        if valid.is_empty() {
            for c in 0..3 {
                kernels[o + c * area + radius * size + radius] = 1.0;
            }
            continue;
        }
        let mut best = valid[0];
        let mut bd = f64::INFINITY;
        for &v in &valid {
            let di = v.0 as f64 - ni as f64;
            let dj = v.1 as f64 - nj as f64;
            let dd = di * di + dj * dj;
            if dd < bd {
                bd = dd;
                best = v;
            }
        }
        let from = (best.1 * field_cols + best.0) * 3 * area;
        kernels.copy_within(from..from + 3 * area, o);
    }

    let (tap_count, taps, half) = pack_taps(field_cols, field_rows, size, radius, &kernels);
    Ok(PsfAtlas { cols, rows, field_cols, field_rows, radius, size, kernels, tap_count, taps, half, traced_nodes: order.len() })
}

// Packs the kernels of an atlas into the tap list and float16 texture layout, packTaps in core/psf.js.
// Returns (tapCount, taps, half).
fn pack_taps(field_cols: usize, field_rows: usize, size: usize, radius: usize, kernels: &[f64]) -> (usize, Vec<i32>, Vec<u16>) {
    let area = size * size;
    let node_count = field_cols * field_rows;
    let mut taps = vec![];
    let mut index = vec![];
    for r in 0..size {
        for c in 0..size {
            let t = r * size + c;
            let mut any = r == radius && c == radius;
            let mut n = 0;
            while n < node_count && !any {
                for ch in 0..3 {
                    if round_half(kernels[(n * 3 + ch) * area + t]) != 0.0 {
                        any = true;
                        break;
                    }
                }
                n += 1;
            }
            if any {
                taps.push(c as i32 - radius as i32);
                taps.push(r as i32 - radius as i32);
                index.push(t);
            }
        }
    }
    let tap_count = index.len();
    let mut half = vec![0u16; tap_count * node_count * 4];
    for n in 0..node_count {
        for ch in 0..3 {
            let o = (n * 3 + ch) * area;
            let mut sum = 0.0;
            let mut largest = 0;
            for t in 0..tap_count {
                let bits = to_half_bits(kernels[o + index[t]]);
                half[(t * node_count + n) * 4 + ch] = bits;
                sum += from_half_bits(bits);
                if kernels[o + index[t]] > kernels[o + index[largest]] {
                    largest = t;
                }
            }
            // The largest tap absorbs the float16 rounding of the channel sum.
            let at = (largest * node_count + n) * 4 + ch;
            half[at] = to_half_bits(from_half_bits(half[at]) + (1.0 - sum));
        }
    }
    (tap_count, taps, half)
}
