//! The image of a point source as the diffraction pattern of a pupil built from rays traced through the prescription.
//!
//! Model (scalar field, paraxial propagation from the pupil plane to the sensor):
//! - Rays from the source are traced through every surface of the normalized rig without clipping (crate::trace::trace_apertures), each with its margin at the hood's opening, every rim, and every wall of the barrel, and its point at the stop.
//!   The rays start on a square grid on the plane of the first vertex about the chief ray, as wide as the bundle that reaches the iris edge plus a guard band, so a stopped down iris has as many rays across it as an open one.
//! - Each ray's distance in the pupil plane to the nearest of those apertures is its margin over the margin's gradient across the pupil, from its neighbors on the ray grid; the iris is tested at the stop point of each sample.
//!   The pupil is cut where the nearer of the iris edge and the other apertures' edges lies, smoothed over the same width at each, so the hood and the barrel vignette the image and diffract at their edges as the iris does.
//!   Rays up to 25 percent of the beam's radius beyond an edge are kept, so the smoothed edge has rays under it.
//! - The pupil plane is the paraxial exit pupil. Each ray gives its pupil point xi (the exit ray extended back to the plane), its stop point, and its sensor point X.
//! - With the converging phase to a reference distance zi taken out, a field of phase phi on the pupil plane sends the ray from xi to
//!   X = xi (1 - d / zi) + (lambda d / 2 pi) grad phi(xi), d the distance from the pupil plane to the sensor.
//!   phi is taken as the phase whose rays land where the traced rays land, grad phi = (2 pi / (lambda d)) (X - xi (1 - d / zi)), integrated over the ray grid from its central ray, so the geometrical limit of the pattern is the traced image.
//!   zi is the distance from the pupil plane to the paraxial image of an axial source at the source's distance.
//! - The pupil's amplitude is sqrt(entrance area / pupil plane area) of each cell of rays: the light entering through a cell crosses the pupil plane over the cell's image there.
//! - The field on the sensor is the Fresnel diffraction integral of that pupil (Goodman, Introduction to Fourier Optics, sections 4.2 and 5.2), with 1 / L = 1 / d - 1 / zi:
//!   far from focus by the transfer function exp(-i pi lambda L f^2) over L, read at (X - c0) / m with m = d / L and c0 the central ray's sensor point, valid while the sample spacing dx >= lambda |L| / side (Voelz, Computational Fourier Optics, 2011, section 5.2);
//!   near focus by one Fourier transform of the pupil times exp(i pi xi^2 / (lambda L)), read at the frequency (X - c0) / (lambda d), valid while |L| >= 2 a dx / lambda, a the pupil's radius.
//! - The image holds the light diffracted up to a reach past the traced image: light at distance r comes from pupil detail of lambda d / r, so the pupil spacing is at most lambda d / (2 r), and the iris edge is smoothed over a width that grows as 1 / r, so the diffracted light fades out by the reach instead of meeting the window's edge or folding back across it.
//!   The spacing also resolves the pupil's phase at two samples per pi of phase step, the first Fresnel fringes of the edge (sqrt(lambda |L|) / 3), and 64 samples across the pupil; the window holds the traced image and 1.25 reaches on each side.
//!   The reach is the largest, up to the frame's half width, that a method affords within the largest grid; the method of the longer reach is used, so the reach runs on through the change of method (WaveImage::reach_mm).
//!   The edge is smoothed over 2 lambda d / reach at the longest wavelength, and the reach is at most the room between the traced image and the frame's edge.
//!   Departure: light the apertures' edges diffract past the reach is left out, and the diffracted light fades over the reach in place of falling as the edge's own pattern does.
//! - The iris edge is smoothed at the stop over the pupil plane's width divided by the scale of the stop to pupil map fitted to the rays, so every aperture's edge is smoothed over the same width in the pupil plane.
//! - The plan also returns the outline of the traced pupil at the middle wavelength (WavePlan::outline), from which the starburst draws the far field the image leaves out.
//! - Values are irradiance on the sensor over the irradiance entering at the first surface, per wavelength, summed with the weights given.
//!
//! Assumptions: uniform irradiance over the entrance grid; no coating or absorption losses; the walls absorb what they cut (their reflections are the wall paths of the ghost layer); an aperture cuts the pupil as the traced rays' shadow on the pupil plane.

use std::f64::consts::PI;

use crate::iris::{iris_edge_radius, lens_iris_scale};
use crate::lens::{Lens, SurfaceType};
use crate::rig::Rig;
use crate::sensor::paraxial_trace;
use crate::trace::{medium_indices, normalize, trace_apertures, ApertureTrace};

/// Wavelength at which the pupil plane and the reference image are taken, the auto focus wavelength of the rig.
const REFERENCE_LAMBDA_NM: f64 = 550.0;
/// Rays beyond an aperture's edge by this share of the beam's radius in the pupil plane are kept, so the smoothed edges have rays under them.
const KEEP_BEYOND: f64 = 0.25;
/// Samples across the pupil at least.
const MIN_PUPIL_SAMPLES: f64 = 64.0;
/// The window of the field holds the traced image and this many reaches on each side, so light the periodic transform folds back lands past the reach.
const REACH_GUARD: f64 = 1.25;
/// The iris edge is smoothed over this many times lambda d / reach at the longest wavelength, so the light it diffracts has faded out by the reach at every wavelength.
const EDGE_FADE: f64 = 2.0;
/// Bisections of the largest reach a method affords, each halving the ratio between the reach that fits and the one that does not, on a logarithmic scale.
const REACH_BISECTIONS: usize = 40;
/// Points per side at which a pixel reads the field when the field's samples are coarser than the pixel over this count; finer fields deposit their samples.
const MAX_PIXEL_POINTS: usize = 12;
/// Threads that deposit a field far finer than the pixels at most, each into an image of its own.
const DEPOSIT_THREADS: usize = 8;
/// The ray grid reaches this share of the iris bundle's half width past it on each side, so the rays kept beyond the edges and their neighbors lie on the grid.
const BUNDLE_GUARD: f64 = 0.5;
/// Azimuths at which the iris bundle's extent on the entrance plane is found.
const BUNDLE_AZIMUTHS: usize = 32;

/// The propagation method of a wave image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaveMethod {
    /// The transfer function over L, far from focus.
    Transfer,
    /// One Fourier transform of the pupil with the defocus phase, near focus.
    Single,
}

/// What a wave image is drawn of and how.
#[derive(Clone, Debug)]
pub struct WaveOptions {
    /// Distance of the source in front of the first vertex in mm; 1e8 or more is a source at infinity.
    pub source_mm: f64,
    /// Tangents of the source's field angle in x and y: the light travels along (tx, ty, 1).
    pub field: [f64; 2],
    /// Pixels per side of the frame.
    pub out: usize,
    /// Half width of the frame in mm; None frames the traced rays' own extent.
    pub half_mm: Option<f64>,
    /// Center of the frame on the sensor in mm; None centers on the traced rays.
    pub center: Option<[f64; 2]>,
    /// Samples per side of the pupil grid at most, a power of two; the grid used is the smallest power of two the sampling rules ask for, up to this.
    pub grid: usize,
    /// Rays per side of the entrance grid.
    pub rays: usize,
    /// Wavelengths in nm and the weight of each in the three channels.
    pub lambdas: Vec<f64>,
    pub weights: Vec<[f64; 3]>,
    /// Forces a propagation method; None chooses by the sampling rules.
    pub method: Option<WaveMethod>,
    /// Sets the reach in mm, as a sequence of frames does to keep one reach; None takes the largest the grid affords. A reach the method cannot afford within the grid is cut to the largest it affords.
    pub reach_mm: Option<f64>,
}

/// A wave image: `rgb` holds out * out pixels of three channels, row 0 at the top (+y), column 0 at -x.
#[derive(Clone, Debug)]
pub struct WaveImage {
    pub out: usize,
    pub rgb: Vec<f64>,
    pub center: [f64; 2],
    pub half_mm: f64,
    pub method: WaveMethod,
    /// The largest closure of the phase around a cell of rays, in waves: 0 for rays that form one wavefront.
    pub closure_waves: f64,
    /// The light through the pupil at the first wavelength drawn, in entrance irradiance times mm^2.
    pub pupil_light: f64,
    /// The extent of the traced rays on the sensor, [x0, x1, y0, y1] mm.
    pub extent: [f64; 4],
    /// Effective propagation distance L in mm and the pupil's radius about its central ray in mm.
    pub distance: f64,
    pub pupil_radius: f64,
    /// Side of the square on the sensor about the central ray that the field covers at the middle wavelength, in mm; the image is 0 outside it.
    pub window_mm: f64,
    /// Samples per side of the pupil grid used.
    pub grid: usize,
    /// Distance past the traced image up to which the image holds diffracted light, in mm.
    pub reach_mm: f64,
}

/// One wavelength of a plan: its channel weights, its triangles of traced rays (three vertices each of pupil x and y in mm about the central ray, phase, stop x and y in mm, the triangle's amplitude, and the distance in the pupil plane to the nearest aperture other than the iris in mm), and the central ray's point on the sensor.
#[derive(Clone, Debug)]
pub struct WavePass {
    pub lambda_nm: f64,
    pub weight: [f64; 3],
    pub vertices: Vec<[f64; 7]>,
    pub c0: [f64; 2],
}

/// What a wave image is drawn from: the frame, the method and its sampling, the pupil's geometry, and one pass per wavelength, the middle wavelength first.
#[derive(Clone, Debug)]
pub struct WavePlan {
    pub out: usize,
    pub center: [f64; 2],
    pub half_mm: f64,
    pub method: WaveMethod,
    pub closure_waves: f64,
    pub extent: [f64; 4],
    pub distance: f64,
    pub pupil_radius: f64,
    pub window_mm: f64,
    /// Samples per side of the pupil grid, the grid's side and spacing in mm, the distance from the pupil plane to the sensor in mm, and 1 / L in 1 / mm.
    pub grid: usize,
    pub reach_mm: f64,
    pub side: f64,
    pub dx: f64,
    pub d: f64,
    pub inv_l: f64,
    /// The iris edge's smoothing width at the stop in mm, the stop's semi diameter in mm, and the iris's blade count, rotation, roundness, and scale.
    pub ramp_stop: f64,
    /// The smoothing width of every aperture edge in the pupil plane in mm: the iris's at the stop is ramp_stop.
    pub ramp: f64,
    /// True when no method samples the pupil's phase as the rules ask within the largest grid, and the plan takes the largest grid with coarser sampling.
    pub undersampled: bool,
    pub stop_sd: f64,
    pub iris: [f64; 4],
    /// The outline of the traced pupil at the middle wavelength in the pupil plane, in mm about the central ray's pupil point, counterclockwise (traced_outline): the iris and the edges of the other apertures that cut the beam.
    pub outline: Vec<[f64; 2]>,
    /// Per point of the outline, true where its edges meet at an angle (a corner of the iris polygon, or where a cut meets the iris) and false where they follow one smooth edge (a rounded blade, a round iris, or a cut).
    pub outline_corners: Vec<bool>,
    pub passes: Vec<WavePass>,
}

/// Why a wave image could not be drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveError(pub String);

impl std::fmt::Display for WaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// In place radix 2 Fourier transform of one row of n values, with tw[k] = exp(-+2 pi i k / n) for k < n / 2.
fn fft_row(re: &mut [f64], im: &mut [f64], tw: &[(f64, f64)]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (h, step) = (len / 2, n / len);
        let mut i = 0;
        while i < n {
            for k in 0..h {
                let (cr, ci) = tw[k * step];
                let (a, b) = (i + k, i + k + h);
                let xr = re[b] * cr - im[b] * ci;
                let xi = re[b] * ci + im[b] * cr;
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// Calls f(row index, real row, imaginary row) for every row of an n by n grid, the rows spread over the available cores in bands.
fn rows2(re: &mut [f64], im: &mut [f64], n: usize, f: impl Fn(usize, &mut [f64], &mut [f64]) + Sync) {
    let threads = crate::bands::workers(n);
    if threads == 1 {
        for (j, (r, i)) in re.chunks_mut(n).zip(im.chunks_mut(n)).enumerate() {
            f(j, r, i);
        }
        return;
    }
    let band = n.div_ceil(threads);
    std::thread::scope(|scope| {
        for (k, (rb, ib)) in re.chunks_mut(band * n).zip(im.chunks_mut(band * n)).enumerate() {
            let f = &f;
            scope.spawn(move || {
                for (j, (r, i)) in rb.chunks_mut(n).zip(ib.chunks_mut(n)).enumerate() {
                    f(k * band + j, r, i);
                }
            });
        }
    });
}

/// Transforms every row of an n by n grid.
fn fft_rows(re: &mut [f64], im: &mut [f64], n: usize, tw: &[(f64, f64)]) {
    rows2(re, im, n, |_, r, i| fft_row(r, i, tw));
}

/// Transposes an n by n grid in place, in square tiles so each tile stays in cache.
fn transpose(v: &mut [f64], n: usize) {
    const TILE: usize = 32;
    for bi in (0..n).step_by(TILE) {
        for bj in (bi..n).step_by(TILE) {
            for i in bi..(bi + TILE).min(n) {
                let j0 = if bi == bj { i + 1 } else { bj };
                for j in j0..(bj + TILE).min(n) {
                    v.swap(i * n + j, j * n + i);
                }
            }
        }
    }
}

/// Transposes the real and the imaginary grid, on two threads where there are threads.
fn transpose_pair(re: &mut [f64], im: &mut [f64], n: usize) {
    if crate::bands::workers(2) == 1 {
        transpose(re, n);
        transpose(im, n);
        return;
    }
    std::thread::scope(|scope| {
        scope.spawn(|| transpose(re, n));
        transpose(im, n);
    });
}

/// In place Fourier transform of an n by n grid; the inverse divides by n^2.
/// The rows are transformed, the grid transposed, the rows of the transpose (the columns) transformed, and the grid transposed back.
pub fn fft2(re: &mut [f64], im: &mut [f64], n: usize, inverse: bool) {
    let sign = if inverse { 2.0 } else { -2.0 };
    let tw: Vec<(f64, f64)> = (0..n / 2).map(|k| { let a = sign * PI * k as f64 / n as f64; (a.cos(), a.sin()) }).collect();
    fft_rows(re, im, n, &tw);
    transpose_pair(re, im, n);
    fft_rows(re, im, n, &tw);
    transpose_pair(re, im, n);
    if inverse {
        let k = 1.0 / (n * n) as f64;
        for v in re.iter_mut() {
            *v *= k;
        }
        for v in im.iter_mut() {
            *v *= k;
        }
    }
}

/// A traced ray after the last surface, its point at the stop, and its margins at the lens's apertures (crate::trace::trace_apertures).
type Traced = ApertureTrace;

/// Traces a ray through every surface without clipping, with its margin at the hood's opening, every rim, and every wall; None when it misses a surface or is totally reflected.
fn trace(lens: &Lens, n: &[f64], pos: [f64; 3], dir: [f64; 3]) -> Option<Traced> {
    trace_apertures(lens, &pos, &dir, n)
}

/// True for a ray that passes every aperture of the lens.
fn passes(r: &Traced) -> bool {
    r.margins.iter().all(|&m| m >= 0.0)
}

/// The ray's point on the plane z.
fn at(r: &Traced, z: f64) -> [f64; 2] {
    let t = (z - r.pos[2]) / r.dir[2];
    [r.pos[0] + t * r.dir[0], r.pos[1] + t * r.dir[1]]
}

/// The start and direction of the source's ray through the point (x, y) of the plane at the first vertex.
fn source_ray(lens: &Lens, o: &WaveOptions, x: f64, y: f64) -> ([f64; 3], [f64; 3]) {
    let v0 = lens.surfaces[0].vz();
    let [tx, ty] = o.field;
    if o.source_mm >= 1e8 {
        return ([x - 5.0 * tx, y - 5.0 * ty, v0 - 5.0], normalize(&[tx, ty, 1.0]));
    }
    let p = [-o.source_mm * tx, -o.source_mm * ty, v0 - o.source_mm];
    (p, normalize(&[x - p[0], y - p[1], o.source_mm]))
}

/// The square on the plane of the first vertex over which the source's rays are traced, its center and half side in mm, at the indices n.
/// It is centered on the chief ray, the ray through the stop's center found by Newton's method from the paraxial ray to the entrance pupil's center (z ep_z).
/// Its half side is the largest offset from the chief ray at which a ray meets the iris edge (edge(azimuth) in mm at the stop) along BUNDLE_AZIMUTHS azimuths, by the secant method from the chief ray's jacobian, times 1 + BUNDLE_GUARD.
/// It is the square of the first surface's semi diameter when the chief ray is not found or the bundle is wider.
fn entrance_square(lens: &Lens, o: &WaveOptions, n: &[f64], edge: &dyn Fn(f64) -> f64, ep_z: f64) -> ([f64; 2], f64) {
    let sd = lens.surfaces[0].semi_diameter;
    let full = ([0.0, 0.0], sd);
    let stop_of = |q: [f64; 2]| -> Option<[f64; 2]> {
        let (p, d) = source_ray(lens, o, q[0], q[1]);
        trace(lens, n, p, d).map(|r| r.stop)
    };
    let h = 1e-6 * sd;
    // The jacobian of the stop point by the entrance point, by central differences.
    let jacobian = |q: [f64; 2]| -> Option<[[f64; 2]; 2]> {
        let (a, b) = (stop_of([q[0] + h, q[1]])?, stop_of([q[0] - h, q[1]])?);
        let (c, e) = (stop_of([q[0], q[1] + h])?, stop_of([q[0], q[1] - h])?);
        Some([[(a[0] - b[0]) / (2.0 * h), (c[0] - e[0]) / (2.0 * h)], [(a[1] - b[1]) / (2.0 * h), (c[1] - e[1]) / (2.0 * h)]])
    };
    let solve = |j: [[f64; 2]; 2], r: [f64; 2]| -> Option<[f64; 2]> {
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        (det.abs() > 0.0 && det.is_finite()).then(|| [(j[1][1] * r[0] - j[0][1] * r[1]) / det, (j[0][0] * r[1] - j[1][0] * r[0]) / det])
    };
    let v0 = lens.surfaces[0].vz();
    let mut q = if o.source_mm >= 1e8 {
        [-o.field[0] * (ep_z - v0), -o.field[1] * (ep_z - v0)]
    } else {
        let s = o.source_mm / (ep_z - v0 + o.source_mm);
        [-o.source_mm * o.field[0] * (1.0 - s), -o.source_mm * o.field[1] * (1.0 - s)]
    };
    let mut r = match stop_of(q).or_else(|| {
        q = [0.0, 0.0];
        stop_of(q)
    }) {
        Some(r) => r,
        None => return full,
    };
    let tolerance = 1e-9 * edge(0.0);
    for _ in 0..40 {
        if r[0].hypot(r[1]) <= tolerance {
            break;
        }
        let Some(dq) = jacobian(q).and_then(|j| solve(j, r)) else { return full };
        // Damped: the step is halved until the stop point moves closer to the center.
        let mut t = 1.0;
        loop {
            let c = [q[0] - t * dq[0], q[1] - t * dq[1]];
            if let Some(rc) = stop_of(c).filter(|rc| rc[0].hypot(rc[1]) < r[0].hypot(r[1])) {
                q = c;
                r = rc;
                break;
            }
            t *= 0.5;
            if t < 1e-6 {
                return full;
            }
        }
    }
    if r[0].hypot(r[1]) > 1e-6 * edge(0.0) {
        return full;
    }
    let Some(j) = jacobian(q) else { return full };
    let mut half = 0.0f64;
    for k in 0..BUNDLE_AZIMUTHS {
        let a = 2.0 * PI * k as f64 / BUNDLE_AZIMUTHS as f64;
        let Some(v) = solve(j, [a.cos(), a.sin()]) else { return full };
        let target = edge(a);
        // The offset t along v at which the stop point's distance from the center is the edge's, from the linear estimate t = target.
        let reach = |t: f64| stop_of([q[0] + t * v[0], q[1] + t * v[1]]).map(|s| s[0].hypot(s[1]) - target);
        let (mut t0, mut t1) = (0.0, target);
        let (mut f0, mut f1) = (-target, reach(t1));
        for _ in 0..8 {
            let Some(g1) = f1 else { break };
            if g1.abs() <= 1e-6 * target || g1 == f0 {
                break;
            }
            let t2 = t1 - g1 * (t1 - t0) / (g1 - f0);
            if !(t2 > 0.0) {
                break;
            }
            (t0, f0, t1) = (t1, g1, t2);
            f1 = reach(t1);
        }
        half = half.max((t1 * v[0]).abs()).max((t1 * v[1]).abs());
    }
    let half = half * (1.0 + BUNDLE_GUARD);
    if !(half > 0.0) || half >= sd {
        return full;
    }
    (q, half)
}

/// Where the source's rays through the iris land on the sensor at one wavelength: [x, y, light] per ray of the entrance grid, the light the entrance irradiance times the area of the ray's cell.
/// The geometrical image the wave image is checked against.
pub fn traced_spots(rig: &Rig, o: &WaveOptions, lambda_nm: f64) -> Result<Vec<[f64; 3]>, WaveError> {
    let lens = &rig.lens;
    let para = paraxial_trace(lens, REFERENCE_LAMBDA_NM).map_err(|e| WaveError(e.to_string()))?;
    let stop_sd = lens.surfaces.iter().find(|s| s.kind == SurfaceType::Stop).map(|s| s.semi_diameter).ok_or_else(|| WaveError("wave image: the lens has no stop".into()))?;
    let scale = lens_iris_scale(lens, &para, rig.iris.f_number);
    let n = medium_indices(lens, lambda_nm).map_err(|e| WaveError(e.to_string()))?;
    let edge = |a: f64| iris_edge_radius(&rig.iris, scale, a) * stop_sd;
    let ([qx, qy], half) = entrance_square(lens, o, &n, &edge, para.entrance_pupil_z);
    let g = o.rays;
    let step = (2.0 * half) / (g - 1) as f64;
    let sensor_z = rig.sensor.z.mm();
    let mut out = vec![];
    for j in 0..g {
        for i in 0..g {
            let (p, dir) = source_ray(lens, o, qx - half + i as f64 * step, qy - half + j as f64 * step);
            let Some(ray) = trace(lens, &n, p, dir) else { continue };
            if !passes(&ray) || iris_edge_radius(&rig.iris, scale, ray.stop[1].atan2(ray.stop[0])) * stop_sd < ray.stop[0].hypot(ray.stop[1]) {
                continue;
            }
            let x = at(&ray, sensor_z);
            out.push([x[0], x[1], step * step]);
        }
    }
    Ok(out)
}

/// Rays within this share of the beam's radius of an aperture's edge in the pupil plane fit that edge (traced_outline).
const EDGE_FIT_BAND: f64 = 0.3;
/// Points per edge of the iris polygon at which traced_outline looks for the other apertures' edges, and the largest angle about the pupil's center between points of a cut edge in radians.
const OUTLINE_PROBES: usize = 48;
const OUTLINE_ARC_STEP: f64 = 0.035;

/// The rays of one wavelength of a plan, as traced_outline reads them: the grid's side, the apertures other than the iris, which rays traced, each ray's distance in the pupil plane to the iris edge and to each other aperture's edge, its margins, its pupil and stop points, the central ray's pupil point, and the beam's radius in the pupil plane.
struct OutlineRays<'a> {
    g: usize,
    apertures: usize,
    ok: &'a [bool],
    iris_dist: &'a [f64],
    each: &'a [f64],
    margins: &'a [f64],
    xi: &'a [f64],
    st: &'a [f64],
    pc: [f64; 2],
    beam: f64,
}

/// The solution of the n by n system a x = b by Gaussian elimination with partial pivoting, a row major; None when it is singular.
fn solve_system(mut a: Vec<f64>, mut b: Vec<f64>, n: usize) -> Option<Vec<f64>> {
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i * n + c].abs().total_cmp(&a[j * n + c].abs()))?;
        if !(a[p * n + c].abs() > 1e-300) {
            return None;
        }
        for k in 0..n {
            a.swap(c * n + k, p * n + k);
        }
        b.swap(c, p);
        for r in c + 1..n {
            let f = a[r * n + c] / a[c * n + c];
            for k in c..n {
                a[r * n + k] -= f * a[c * n + k];
            }
            b[r] -= f * b[c];
        }
    }
    let mut x = vec![0.0; n];
    for c in (0..n).rev() {
        let s: f64 = (c + 1..n).map(|k| a[c * n + k] * x[k]).sum();
        x[c] = (b[c] - s) / a[c * n + c];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// The least squares fit of values v over the features f(point) of the points, None without enough points or for a singular fit.
fn least_squares(points: &[([f64; 2], f64)], f: &dyn Fn([f64; 2]) -> Vec<f64>) -> Option<Vec<f64>> {
    let n = f([0.0, 0.0]).len();
    if points.len() < 2 * n {
        return None;
    }
    let mut a = vec![0.0; n * n];
    let mut b = vec![0.0; n];
    for (p, v) in points {
        let row = f(*p);
        for i in 0..n {
            b[i] += row[i] * v;
            for j in 0..n {
                a[i * n + j] += row[i] * row[j];
            }
        }
    }
    solve_system(a, b, n)
}

/// The outline of the traced pupil in the pupil plane, in mm about the central ray's pupil point, counterclockwise.
/// The iris is its polygon (edge(phi) the radius in mm at the stop at azimuth phi: one point per corner for straight blades, 24 per blade for rounded ones, 96 for a round iris) taken from the stop to the pupil plane by the affine map that fits the rays inside it by least squares.
/// Each other aperture that cuts rays inside the iris is the zero set of a quadratic fit of its margin over the pupil point, from the rays within EDGE_FIT_BAND of the beam's radius of its edge.
/// The outline follows the iris polygon where every cut keeps it, so its straight edges stay single edges, and the cut edges between, at most OUTLINE_ARC_STEP apart in angle about the pupil's center.
/// It is the iris polygon alone when no aperture cuts it, and empty when the iris map cannot be fitted.
/// Each point comes with whether its edges meet at an angle: the iris polygon's corners (every point for straight blades, the blade ends for rounded ones, none for a round iris) and the points where a cut meets the iris.
/// Also returns the scale of the stop to pupil map, the square root of its determinant (0 when it cannot be fitted).
fn traced_outline(r: &OutlineRays, edge: &dyn Fn(f64) -> f64, blades: u32, rotation: f64, roundness: f64) -> (Vec<([f64; 2], bool)>, f64) {
    let (g, apertures) = (r.g, r.apertures);
    let pupil = |q: usize| [r.xi[q * 2] - r.pc[0], r.xi[q * 2 + 1] - r.pc[1]];
    let beam = r.beam.max(1e-9);
    // The stop to pupil map, x = a s + b per coordinate, from the rays inside the iris.
    let inside_iris: Vec<usize> = (0..g * g).filter(|&q| r.ok[q] && r.iris_dist[q] >= 0.0).collect();
    let affine = |s: [f64; 2]| vec![s[0], s[1], 1.0];
    let fit = |c: usize| least_squares(&inside_iris.iter().map(|&q| ([r.st[q * 2], r.st[q * 2 + 1]], pupil(q)[c])).collect::<Vec<_>>(), &affine);
    let (Some(mx), Some(my)) = (fit(0), fit(1)) else { return (vec![], 0.0) };
    let map_scale = (mx[0] * my[1] - mx[1] * my[0]).abs().sqrt();
    let count = if blades < 3 { 96 } else if roundness > 0.0 { 24 * blades as usize } else { blades as usize };
    let mut poly: Vec<[f64; 2]> = (0..count)
        .map(|k| {
            let phi = rotation + 2.0 * PI * k as f64 / count as f64;
            let s = [edge(phi) * phi.cos(), edge(phi) * phi.sin()];
            [mx[0] * s[0] + mx[1] * s[1] + mx[2], my[0] * s[0] + my[1] * s[1] + my[2]]
        })
        .collect();
    let mut sharp: Vec<bool> = (0..count).map(|k| blades >= 3 && (roundness <= 0.0 || k % 24 == 0)).collect();
    let area: f64 = (0..poly.len()).map(|k| { let (a, b) = (poly[k], poly[(k + 1) % poly.len()]); a[0] * b[1] - b[0] * a[1] }).sum();
    if area < 0.0 {
        poly.reverse();
        sharp.reverse();
    }
    let center = poly.iter().fold([0.0, 0.0], |c, p| [c[0] + p[0] / poly.len() as f64, c[1] + p[1] / poly.len() as f64]);
    // The cuts: the quadratic margin of each aperture that cuts rays inside the iris, in coordinates about the center over the beam's radius.
    let quad = |p: [f64; 2]| { let (x, y) = ((p[0] - center[0]) / beam, (p[1] - center[1]) / beam); vec![1.0, x, y, x * x, x * y, y * y] };
    let mut cuts: Vec<Vec<f64>> = vec![];
    for a in 0..apertures {
        let cutting = inside_iris.iter().filter(|&&q| r.each[q * apertures + a] < 0.0).count();
        if cutting == 0 {
            continue;
        }
        let band: Vec<([f64; 2], f64)> = (0..g * g)
            .filter(|&q| r.ok[q] && r.each[q * apertures + a].abs() <= EDGE_FIT_BAND * beam)
            .map(|q| (pupil(q), r.margins[q * apertures + a]))
            .collect();
        if let Some(c) = least_squares(&band, &quad) {
            if c[0] > 0.0 {
                cuts.push(c);
            }
        }
    }
    if cuts.is_empty() {
        return (poly.into_iter().zip(sharp).collect(), map_scale);
    }
    let margin = |p: [f64; 2]| cuts.iter().map(|c| quad(p).iter().zip(c).map(|(f, k)| f * k).sum::<f64>()).fold(f64::INFINITY, f64::min);
    // The distance from the center along the azimuth theta to the nearest of the cut edges and the iris polygon.
    let reach = |theta: f64| -> f64 {
        let u = [theta.cos(), theta.sin()];
        let mut best = f64::INFINITY;
        for c in &cuts {
            let (ux, uy) = (u[0] / beam, u[1] / beam);
            let (qa, qb, qc) = (c[3] * ux * ux + c[4] * ux * uy + c[5] * uy * uy, c[1] * ux + c[2] * uy, c[0]);
            let roots: Vec<f64> = if qa.abs() < 1e-300 { vec![-qc / qb] } else { let disc = qb * qb - 4.0 * qa * qc; if disc < 0.0 { vec![] } else { vec![(-qb - disc.sqrt()) / (2.0 * qa), (-qb + disc.sqrt()) / (2.0 * qa)] } };
            for t in roots {
                if t > 0.0 && t < best {
                    best = t;
                }
            }
        }
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            let e = [b[0] - a[0], b[1] - a[1]];
            let den = u[0] * e[1] - u[1] * e[0];
            if den.abs() < 1e-300 {
                continue;
            }
            let w = [a[0] - center[0], a[1] - center[1]];
            let t = (w[0] * e[1] - w[1] * e[0]) / den;
            let s = (w[0] * u[1] - w[1] * u[0]) / den;
            if t > 0.0 && (0.0..=1.0).contains(&s) && t < best {
                best = t;
            }
        }
        best
    };
    let at = |theta: f64| { let t = reach(theta); [center[0] + t * theta.cos(), center[1] + t * theta.sin()] };
    let angle = |p: [f64; 2]| (p[1] - center[1]).atan2(p[0] - center[0]);
    // The polygon's perimeter at OUTLINE_PROBES points per edge, each with whether every cut keeps it, and for a polygon point whether it is a corner.
    let mut probes: Vec<([f64; 2], bool, Option<bool>)> = vec![];
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        for i in 0..OUTLINE_PROBES {
            let t = i as f64 / OUTLINE_PROBES as f64;
            let p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
            probes.push((p, margin(p) >= 0.0, (i == 0).then_some(sharp[k])));
        }
    }
    let Some(start) = probes.iter().position(|p| p.1) else {
        // Every cut edge lies inside the iris: the outline is the cut edges all around.
        let n = (2.0 * PI / OUTLINE_ARC_STEP).ceil() as usize;
        return ((0..n).map(|k| (at(2.0 * PI * k as f64 / n as f64), false)).collect(), map_scale);
    };
    // The point where the cuts' margin crosses zero between a kept probe and a cut one, by bisection.
    let crossing = |kept: [f64; 2], cut: [f64; 2]| {
        let (mut a, mut b) = (kept, cut);
        for _ in 0..48 {
            let m = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            if margin(m) >= 0.0 { a = m } else { b = m }
        }
        [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
    };
    let mut out: Vec<([f64; 2], bool)> = vec![];
    let mut left: Option<f64> = None;
    let n = probes.len();
    if let Some(c) = probes[start].2 {
        out.push((probes[start].0, c));
    }
    for j in 0..n {
        let (p, kp, _) = probes[(start + j) % n];
        let (q, kq, corner) = probes[(start + j + 1) % n];
        match (kp, kq) {
            (true, true) => {
                if let Some(c) = corner.filter(|_| (start + j + 1) % n != start) {
                    out.push((q, c));
                }
            }
            (true, false) => {
                let x = crossing(p, q);
                left = Some(angle(x));
                out.push((x, true));
            }
            (false, true) => {
                let x = crossing(q, p);
                if let Some(a0) = left.take() {
                    let span = (angle(x) - a0).rem_euclid(2.0 * PI);
                    let steps = (span / OUTLINE_ARC_STEP).ceil() as usize;
                    for i in 1..steps {
                        out.push((at(a0 + span * i as f64 / steps as f64), false));
                    }
                }
                out.push((x, true));
                if let Some(c) = corner.filter(|_| (start + j + 1) % n != start) {
                    out.push((q, c));
                }
            }
            (false, false) => {}
        }
    }
    (out, map_scale)
}

/// The plan of the image of the point source of `o` on its frame, for a normalized rig: the traced rays, the pupil's phase, and the sampling, without the transforms.
pub fn wave_plan(rig: &Rig, o: &WaveOptions) -> Result<WavePlan, WaveError> {
    let lens = &rig.lens;
    let (cap, g, out) = (o.grid, o.rays, o.out);
    let mut n_grid = cap;
    if !cap.is_power_of_two() || cap < 16 || g < 8 || out < 2 || o.lambdas.is_empty() || o.lambdas.len() != o.weights.len() {
        return Err(WaveError("wave image: the grid must be a power of two of at least 16, with at least 8 rays per side, 2 pixels per side, and a weight per wavelength".into()));
    }
    let err = |e: crate::glass::GlassError| WaveError(e.to_string());
    let para = paraxial_trace(lens, REFERENCE_LAMBDA_NM).map_err(|e| WaveError(e.to_string()))?;
    let zxp = para.exit_pupil_z;
    let sensor_z = rig.sensor.z.mm();
    let d = sensor_z - zxp;
    let stop_sd = lens.surfaces.iter().find(|s| s.kind == SurfaceType::Stop).map(|s| s.semi_diameter).ok_or_else(|| WaveError("wave image: the lens has no stop".into()))?;
    let scale = lens_iris_scale(lens, &para, rig.iris.f_number);
    let h_iris = scale * stop_sd;
    // Distance inside the iris edge at a stop point, in mm along the radius.
    let in_iris = |sx: f64, sy: f64| iris_edge_radius(&rig.iris, scale, sy.atan2(sx)) * stop_sd - sx.hypot(sy);
    let n_ref = medium_indices(lens, REFERENCE_LAMBDA_NM).map_err(err)?;
    // The reference image: where a ray close to the axis from an axial source at the source's distance crosses the axis.
    let axial = WaveOptions { field: [0.0, 0.0], ..o.clone() };
    let (p0, d0) = source_ray(lens, &axial, 0.0, 1e-3);
    let near = trace(lens, &n_ref, p0, d0).ok_or_else(|| WaveError("wave image: the axial ray does not pass the lens".into()))?;
    if near.dir[1] == 0.0 {
        return Err(WaveError("wave image: the source's image is at infinity".into()));
    }
    let zi = near.pos[2] - (near.pos[1] / near.dir[1]) * near.dir[2] - zxp;
    let inv_l = 1.0 / d - 1.0 / zi;

    // The ray grid covers the bundle through the iris at the reference wavelength, the same for every wavelength.
    let edge = |a: f64| iris_edge_radius(&rig.iris, scale, a) * stop_sd;
    let ([qx, qy], square) = entrance_square(lens, o, &n_ref, &edge, para.entrance_pupil_z);
    let step = (2.0 * square) / (g - 1) as f64;
    let apertures = crate::trace::aperture_names(lens).len();
    // A margin beyond this many mm is not near enough an edge to need a distance: the largest rim's semi diameter.
    let far = lens.surfaces.iter().fold(0.0f64, |m, s| m.max(s.semi_diameter));
    let mut passes: Vec<WavePass> = Vec::with_capacity(o.lambdas.len());
    let (mut window, mut reach, mut ramp) = (0.0f64, 0.0f64, 0.0f64);
    let mut undersampled = false;
    let (mut side, mut dx, mut half, mut pupil_radius) = (0.0f64, 0.0f64, o.half_mm.unwrap_or(0.0), 0.0f64);
    let mut center = o.center;
    let mut method = WaveMethod::Transfer;
    let mut closure = 0.0f64;
    let mut extent = [0.0f64; 4];
    let mut outline: Vec<[f64; 2]> = vec![];
    let mut outline_corners: Vec<bool> = vec![];
    let mut stop_to_pupil = 0.0f64;

    // The middle wavelength is drawn first: it sets the frame and the grid.
    let mid = o.lambdas.len() >> 1;
    let order: Vec<usize> = std::iter::once(mid).chain((0..o.lambdas.len()).filter(|&i| i != mid)).collect();
    for (pass, &w) in order.iter().enumerate() {
        let lambda = o.lambdas[w];
        let n = medium_indices(lens, lambda).map_err(err)?;
        let mut xi = vec![0.0f64; g * g * 2];
        let mut xs = vec![0.0f64; g * g * 2];
        let mut st = vec![0.0f64; g * g * 2];
        let mut ok = vec![false; g * g];
        let mut mg = vec![0.0f64; g * g * apertures];
        // The rays of rows j0 on, written from row j0 of each table; bands of rows trace on threads of their own.
        let trace_rows = |j0: usize, xi: &mut [f64], xs: &mut [f64], st: &mut [f64], ok: &mut [bool], mg: &mut [f64]| {
            for r in 0..ok.len() / g {
                let j = j0 + r;
                for i in 0..g {
                    let (p, dir) = source_ray(lens, o, qx - square + i as f64 * step, qy - square + j as f64 * step);
                    let Some(ray) = trace(lens, &n, p, dir) else { continue };
                    let q = r * g + i;
                    ok[q] = true;
                    mg[q * apertures..(q + 1) * apertures].copy_from_slice(&ray.margins);
                    let (a, b) = (at(&ray, zxp), at(&ray, sensor_z));
                    xi[q * 2] = a[0];
                    xi[q * 2 + 1] = a[1];
                    xs[q * 2] = b[0];
                    xs[q * 2 + 1] = b[1];
                    st[q * 2] = ray.stop[0];
                    st[q * 2 + 1] = ray.stop[1];
                }
            }
        };
        let threads = crate::bands::workers(g);
        if threads == 1 {
            trace_rows(0, &mut xi, &mut xs, &mut st, &mut ok, &mut mg);
        } else {
            let band = g.div_ceil(threads);
            std::thread::scope(|scope| {
                let tables = xi.chunks_mut(band * g * 2).zip(xs.chunks_mut(band * g * 2)).zip(st.chunks_mut(band * g * 2)).zip(ok.chunks_mut(band * g)).zip(mg.chunks_mut(band * g * apertures));
                for (k, ((((a, b), c), d), e)) in tables.enumerate() {
                    let trace_rows = &trace_rows;
                    scope.spawn(move || trace_rows(k * band, a, b, c, d, e));
                }
            });
        }
        // Each ray's distance in the pupil plane to the nearest aperture other than the iris, in mm, positive inside: its margin over the margin's gradient across the pupil, from its neighbors on the ray grid (the margins vary smoothly with the ray, so the first order distance holds near an edge).
        let mut dist = vec![f64::INFINITY; g * g];
        let mut iris_dist = vec![f64::INFINITY; g * g];
        let mut each = vec![f64::INFINITY; g * g * apertures];
        let margin_of = |q: usize, a: usize| if a == apertures { in_iris(st[q * 2], st[q * 2 + 1]) } else { mg[q * apertures + a] };
        for q in 0..g * g {
            if !ok[q] {
                continue;
            }
            // Without a gradient (no neighbor on a side, or a degenerate Jacobian) a ray is inside by the signs of its margins alone: past an edge it is dropped, inside it is taken as far from every edge.
            let no_gradient = |dist: &mut [f64]| {
                if (0..=apertures).any(|a| margin_of(q, a) < 0.0) {
                    dist[q] = f64::NEG_INFINITY;
                }
            };
            let (i, j) = (q % g, q / g);
            let side = |di: isize, dj: isize| -> Option<usize> {
                let (a, b) = (i as isize + di, j as isize + dj);
                (a >= 0 && b >= 0 && a < g as isize && b < g as isize && ok[b as usize * g + a as usize]).then(|| b as usize * g + a as usize)
            };
            let span = |m: Option<usize>, p: Option<usize>| match (m, p) {
                (Some(a), Some(b)) => Some((a, b, 2.0)),
                (Some(a), None) => Some((a, q, 1.0)),
                (None, Some(b)) => Some((q, b, 1.0)),
                _ => None,
            };
            let (Some((ia, ib, _)), Some((ja, jb, _))) = (span(side(-1, 0), side(1, 0)), span(side(0, -1), side(0, 1))) else {
                no_gradient(&mut dist);
                continue;
            };
            // The pupil's Jacobian over the ray grid, and its inverse transpose taking the margin's grid differences to its pupil gradient.
            let (xu, yu) = (xi[ib * 2] - xi[ia * 2], xi[ib * 2 + 1] - xi[ia * 2 + 1]);
            let (xv, yv) = (xi[jb * 2] - xi[ja * 2], xi[jb * 2 + 1] - xi[ja * 2 + 1]);
            let det = xu * yv - xv * yu;
            if det.abs() < 1e-18 {
                no_gradient(&mut dist);
                continue;
            }
            for a in 0..=apertures {
                let m = margin_of(q, a);
                if a < apertures && m > far {
                    continue;
                }
                let (du, dv) = (margin_of(ib, a) - margin_of(ia, a), margin_of(jb, a) - margin_of(ja, a));
                let (gxm, gym) = ((du * yv - dv * yu) / det, (dv * xu - du * xv) / det);
                let d_pupil = m / gxm.hypot(gym).max(1e-12);
                if a == apertures {
                    iris_dist[q] = d_pupil;
                } else {
                    dist[q] = dist[q].min(d_pupil);
                    each[q * apertures + a] = d_pupil;
                }
            }
        }
        // Rays within KEEP_BEYOND of the pupil's radius past an aperture are kept, so the smoothed edges have rays under them.
        let beam = {
            let inside: Vec<usize> = (0..g * g).filter(|&q| ok[q] && dist[q] >= 0.0 && iris_dist[q] >= 0.0).collect();
            let (cx, cy) = inside.iter().fold((0.0, 0.0), |(x, y), &q| (x + xi[q * 2], y + xi[q * 2 + 1]));
            let c = [cx / inside.len().max(1) as f64, cy / inside.len().max(1) as f64];
            inside.iter().fold(0.0f64, |r, &q| r.max((xi[q * 2] - c[0]).hypot(xi[q * 2 + 1] - c[1])))
        };
        for q in 0..g * g {
            if ok[q] && dist[q].min(iris_dist[q]) < -KEEP_BEYOND * beam {
                ok[q] = false;
            }
        }
        let inside = |q: usize| ok[q] && dist[q] >= 0.0 && iris_dist[q] >= 0.0;
        let k = (2.0 * PI) / (lambda * 1e-6 * d);
        let mut gx = vec![0.0f64; g * g];
        let mut gy = vec![0.0f64; g * g];
        let (mut mx, mut my, mut count) = (0.0, 0.0, 0usize);
        for q in 0..g * g {
            if ok[q] {
                gx[q] = k * (xs[q * 2] - xi[q * 2] * (1.0 - d / zi));
                gy[q] = k * (xs[q * 2 + 1] - xi[q * 2 + 1] * (1.0 - d / zi));
                mx += (q % g) as f64;
                my += (q / g) as f64;
                count += 1;
            }
        }
        if count == 0 {
            return Err(WaveError("wave image: no ray of the source passes the lens".into()));
        }
        // The central ray: the valid ray nearest the middle of the valid set.
        let (mut seed, mut best) = (0usize, f64::INFINITY);
        for q in 0..g * g {
            if ok[q] {
                let v = ((q % g) as f64 - mx / count as f64).powi(2) + ((q / g) as f64 - my / count as f64).powi(2);
                if v < best {
                    best = v;
                    seed = q;
                }
            }
        }
        let step_phi = |a: usize, b: usize| 0.5 * (gx[a] + gx[b]) * (xi[b * 2] - xi[a * 2]) + 0.5 * (gy[a] + gy[b]) * (xi[b * 2 + 1] - xi[a * 2 + 1]);
        // phi by integration over the grid, breadth first from the central ray.
        let mut phi = vec![0.0f64; g * g];
        let mut seen = vec![false; g * g];
        let mut queue = vec![seed];
        seen[seed] = true;
        let mut head = 0;
        while head < queue.len() {
            let a = queue[head];
            head += 1;
            let (i, j) = ((a % g) as isize, (a / g) as isize);
            for (di, dj) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                let (ii, jj) = (i + di, j + dj);
                if ii < 0 || jj < 0 || ii >= g as isize || jj >= g as isize {
                    continue;
                }
                let b = jj as usize * g + ii as usize;
                if !ok[b] || seen[b] {
                    continue;
                }
                phi[b] = phi[a] + step_phi(a, b);
                seen[b] = true;
                queue.push(b);
            }
        }
        let pc = [xi[seed * 2], xi[seed * 2 + 1]];
        let c0 = [xs[seed * 2], xs[seed * 2 + 1]];
        let tilt = [gx[seed], gy[seed]];
        if pass == 0 {
            let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
            for q in 0..g * g {
                if inside(q) {
                    x0 = x0.min(xs[q * 2]);
                    x1 = x1.max(xs[q * 2]);
                    y0 = y0.min(xs[q * 2 + 1]);
                    y1 = y1.max(xs[q * 2 + 1]);
                    pupil_radius = pupil_radius.max((xi[q * 2] - pc[0]).hypot(xi[q * 2 + 1] - pc[1]));
                }
            }
            if !(x1 >= x0) || !(pupil_radius > 0.0) {
                return Err(WaveError("wave image: no ray of the source passes the iris".into()));
            }
            extent = [x0, x1, y0, y1];
            let rays = OutlineRays { g, apertures, ok: &ok, iris_dist: &iris_dist, each: &each, margins: &mg, xi: &xi, st: &st, pc, beam };
            let (traced, map_scale) = traced_outline(&rays, &|phi| crate::iris::polygon_edge_radius(rig.iris.blades, rig.iris.rotation, rig.iris.roundness, scale, phi) * stop_sd, rig.iris.blades, rig.iris.rotation, rig.iris.roundness);
            outline = traced.iter().map(|p| p.0).collect();
            outline_corners = traced.iter().map(|p| p.1).collect();
            stop_to_pupil = map_scale;
            if center.is_none() {
                center = Some([(x0 + x1) / 2.0, (y0 + y1) / 2.0]);
            }
            if !(half > 0.0) {
                half = 0.75 * (x1 - x0).max(y1 - y0).max(0.02);
            }
            // The sampling the light asks for, at the shortest wavelength for spacings and the longest for the transfer function's own sampling.
            let own = 3.4 * pupil_radius;
            let (lmin, lmax) = o.lambdas.iter().fold((f64::INFINITY, 0.0f64), |(a, b), &l| (a.min(l * 1e-6), b.max(l * 1e-6)));
            let mut slope = 0.0f64;
            let mut span = 0.0f64;
            for q in 0..g * g {
                if inside(q) {
                    slope = slope.max((gx[q] - tilt[0]).hypot(gy[q] - tilt[1]));
                    span = span.max(2.0 * (xs[q * 2] - c0[0]).abs().max((xs[q * 2 + 1] - c0[1]).abs()));
                }
            }
            slope *= (lambda * 1e-6) / lmin;
            let dx_phase = if slope > 0.0 { PI / (2.0 * slope) } else { f64::INFINITY };
            let dx_pupil = (2.0 * pupil_radius) / MIN_PUPIL_SAMPLES;
            let dx_chirp = if inv_l == 0.0 { f64::INFINITY } else { lmin / (2.0 * inv_l.abs() * pupil_radius) };
            let pow2 = |x: f64| if x.is_finite() && x > 16.0 { (x.ceil() as usize).next_power_of_two() } else { 16 };
            // The plan of a method for a reach r: its grid, the pupil grid's side, and its spacing.
            // Light reaching r past the traced image comes from pupil detail of lambda d / r, so the spacing is at most lambda d / (2 r); the window holds the traced image and REACH_GUARD reaches on each side.
            let plan = |method: WaveMethod, r: f64| -> Option<(usize, f64, f64)> {
                let window = span + 2.0 * REACH_GUARD * r;
                match method {
                    WaveMethod::Transfer => {
                        if inv_l == 0.0 {
                            return None;
                        }
                        let (l, m) = (1.0 / inv_l.abs(), d * inv_l.abs());
                        let dx = dx_phase.min(dx_pupil).min((lmin * l).sqrt() / 3.0).min(lmin * d / (2.0 * r));
                        let side = own.max(window / m).max(lmax * l / dx);
                        let n = pow2(side / dx);
                        (n <= cap).then_some((n, side, side / n as f64))
                    }
                    WaveMethod::Single => {
                        let dx = dx_phase.min(dx_pupil).min(dx_chirp).min(lmin * d / (2.0 * r)).min(lmin * d / window);
                        let n = pow2(own / dx);
                        (n <= cap).then_some((n, own, own / n as f64))
                    }
                }
            };
            // The largest reach that each method affords within the largest grid, up to the room between the traced image and the frame's edge.
            let r_max = o.reach_mm.filter(|r| *r > 0.0).unwrap_or((half - span / 2.0).max(0.05 * half).max(1e-6));
            // A longer reach asks for a finer spacing and a wider window, so the reaches a method affords run from 0 up to one largest reach, found by bisection: the reach then follows the focus continuously.
            let best = |method: WaveMethod| -> Option<(f64, usize, f64, f64)> {
                if let Some((n, side, dx)) = plan(method, r_max) {
                    return Some((r_max, n, side, dx));
                }
                let (mut lo, mut hi) = (r_max * 1e-3, r_max);
                plan(method, lo)?;
                for _ in 0..REACH_BISECTIONS {
                    let mid = (lo * hi).sqrt();
                    if plan(method, mid).is_some() {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                plan(method, lo).map(|(n, side, dx)| (lo, n, side, dx))
            };
            let (t, sg) = (best(WaveMethod::Transfer), best(WaveMethod::Single));
            // The method of the longer reach, or of the smaller grid at the same reach, so the reach runs on through a change of method.
            let chosen = match o.method {
                Some(forced) => forced,
                None => match (t, sg) {
                    (Some(a), Some(b)) => if b.0 > a.0 * 1.001 || (b.0 >= a.0 * 0.999 && b.1 <= a.1) { WaveMethod::Single } else { WaveMethod::Transfer },
                    (Some(_), None) => WaveMethod::Transfer,
                    (None, Some(_)) => WaveMethod::Single,
                    // Neither method samples the pupil's phase within the largest grid: the one transform method on the largest grid while it holds (|L| >= 2 a dx / lambda at the pupil's own grid), else the transfer function method, whose window holds the traced image.
                    (None, None) => {
                        if inv_l == 0.0 || 1.0 / inv_l.abs() >= 2.0 * pupil_radius * (own / cap as f64) / lmin {
                            WaveMethod::Single
                        } else {
                            WaveMethod::Transfer
                        }
                    }
                },
            };
            let (r, n, s, step_dx) = match (chosen, t, sg) {
                (WaveMethod::Transfer, Some(a), _) => a,
                (WaveMethod::Single, _, Some(b)) => b,
                // Past the largest grid at every reach: the largest grid with the phase sampled coarser than the rule asks.
                // The transfer function method takes a window that holds the traced image and a twentieth of the largest reach on each side; the one transform method, at focus, the pupil's own grid.
                (WaveMethod::Transfer, None, _) if inv_l != 0.0 => {
                    let (l, m) = (1.0 / inv_l.abs(), d * inv_l.abs());
                    let r = 0.05 * r_max;
                    let s = own.max((span + 2.0 * REACH_GUARD * r) / m).max((cap as f64 * lmax * l).sqrt());
                    undersampled = true;
                    ((lmin * d * cap as f64 / (2.0 * s)).min(r), cap, s, s / cap as f64)
                }
                _ => {
                    undersampled = true;
                    (lmin * d * cap as f64 / (2.0 * own), cap, own, own / cap as f64)
                }
            };
            method = chosen;
            n_grid = n;
            side = s;
            dx = step_dx;
            reach = r;
            ramp = (EDGE_FADE * lmax * d / r).max(2.0 * dx);
            window = if method == WaveMethod::Transfer { side * d * inv_l.abs() } else { (lambda * 1e-6) * d / dx };
        }
        for j in 0..g - 1 {
            for i in 0..g - 1 {
                let (a, b, e, f) = (j * g + i, j * g + i + 1, (j + 1) * g + i, (j + 1) * g + i + 1);
                if inside(a) && inside(b) && inside(e) && inside(f) {
                    closure = closure.max((step_phi(a, b) + step_phi(b, f) + step_phi(f, e) + step_phi(e, a)).abs() / (2.0 * PI));
                }
            }
        }
        // The triangles of the pupil about the central ray, the central ray's tilt taken out of phi: three vertices each of pupil x and y in mm about the central ray, phase, and stop x and y in mm, with the triangle's amplitude sqrt(entrance area / pupil plane area).
        let mut vertices: Vec<[f64; 7]> = vec![];
        let vertex = |k: usize| {
            let (x, y) = (xi[k * 2] - pc[0], xi[k * 2 + 1] - pc[1]);
            [x, y, phi[k] - tilt[0] * x - tilt[1] * y, st[k * 2], st[k * 2 + 1], dist[k].min(1e6)]
        };
        for j in 0..g - 1 {
            for i in 0..g - 1 {
                let (a, b, e, f) = (j * g + i, j * g + i + 1, (j + 1) * g + i, (j + 1) * g + i + 1);
                if !(ok[a] && ok[b] && ok[e] && ok[f]) {
                    continue;
                }
                for [p, q, r] in [[a, b, f], [a, f, e]] {
                    let (va, vb, ve) = (vertex(p), vertex(q), vertex(r));
                    let area = (vb[0] - va[0]) * (ve[1] - va[1]) - (ve[0] - va[0]) * (vb[1] - va[1]);
                    if area.abs() < 1e-12 {
                        continue;
                    }
                    let amp = ((step * step) / area.abs()).sqrt();
                    for v in [va, vb, ve] {
                        vertices.push([v[0], v[1], v[2], v[3], v[4], amp, v[5]]);
                    }
                }
            }
        }
        passes.push(WavePass { lambda_nm: lambda, weight: o.weights[w], vertices, c0 });
    }
    Ok(WavePlan {
        out,
        center: center.unwrap_or([0.0, 0.0]),
        half_mm: half,
        method,
        closure_waves: closure,
        extent,
        distance: if inv_l == 0.0 { f64::INFINITY } else { 1.0 / inv_l },
        pupil_radius,
        window_mm: window,
        grid: n_grid,
        reach_mm: reach,
        side,
        dx,
        d,
        inv_l,
        // The iris edge's smoothing at the stop: the pupil plane's width over the scale of the stop to pupil map, so the iris and the other apertures are smoothed over the same width in the pupil plane, as the far field's fade takes them (traced_outline); the pupil's radius over the iris's when the map is not fitted.
        ramp_stop: if stop_to_pupil > 0.0 { ramp / stop_to_pupil } else { (ramp * h_iris) / pupil_radius.max(1e-9) },
        ramp,
        undersampled,
        stop_sd,
        iris: [rig.iris.blades as f64, rig.iris.rotation, rig.iris.roundness, scale],
        outline,
        outline_corners,
        passes,
    })
}

/// How the field of a pass reads into the image: the field's sample spacing on the sensor, its intensity scale, the transfer function method's magnification and phase per squared frequency bin, the one transform method's defocus phase factor, the points per pixel side at which a pixel reads the field (0 to sum the samples that land in it), and where a sample lands: at pixel floor(s scale + bx) across and floor(t scale + by) down, s and t its positions (its bins for the one transform method, i + 0.5 - n / 2 and j + 0.5 - n / 2 for the transfer function method).
#[derive(Clone, Copy, Debug)]
pub struct Readout {
    pub pitch: f64,
    pub gain: f64,
    pub m: f64,
    pub kk_bin: f64,
    pub chirp: f64,
    pub points: usize,
    pub px: f64,
    pub scale: f64,
    pub bx: f64,
    pub by: f64,
}

/// The readout of a pass of a plan.
pub fn readout(plan: &WavePlan, pass: &WavePass) -> Readout {
    let lambda = pass.lambda_nm * 1e-6;
    let (d, side, dx) = (plan.d, plan.side, plan.dx);
    let px = (2.0 * plan.half_mm) / plan.out as f64;
    let (pitch, gain, m, kk_bin, chirp) = match plan.method {
        WaveMethod::Single => ((lambda * d) / side, ((dx * dx) / (lambda * d)).powi(2), 0.0, 0.0, (PI * plan.inv_l) / lambda),
        WaveMethod::Transfer => {
            let l = 1.0 / plan.inv_l;
            let m = d / l;
            (dx * m.abs(), 1.0 / (m * m), m, (-PI * lambda * l) / (side * side), 0.0)
        }
    };
    let points = (px / pitch).ceil() as usize + 1;
    let scale = if plan.method == WaveMethod::Single { pitch / px } else { (m * dx) / px };
    let bx = (pass.c0[0] - plan.center[0] + plan.half_mm) / px;
    let by = (plan.center[1] + plan.half_mm - pass.c0[1]) / px;
    Readout { pitch, gain, m, kk_bin, chirp, points: if points > MAX_PIXEL_POINTS { 0 } else { points }, px, scale, bx, by }
}

/// The image of a plan, rendered on the CPU: the reference of the GPU render (kernels/wave_render.wgsl).
pub fn render_plan(plan: &WavePlan) -> WaveImage {
    let (n_grid, out, half, dx, method) = (plan.grid, plan.out, plan.half_mm, plan.dx, plan.method);
    let center = plan.center;
    let half_n = n_grid as f64 / 2.0;
    let mut rgb = vec![0.0f64; out * out * 3];
    let mut ur = vec![0.0f64; n_grid * n_grid];
    let mut ui = vec![0.0f64; n_grid * n_grid];
    let mut pupil_light = 0.0;
    let in_iris = |sx: f64, sy: f64| crate::iris::polygon_edge_radius(plan.iris[0] as u32, plan.iris[1], plan.iris[2], plan.iris[3], sy.atan2(sx)) * plan.stop_sd - sx.hypot(sy);
    for (pass_index, pass) in plan.passes.iter().enumerate() {
        let rd = readout(plan, pass);
        let (c0, chirp, weight) = (pass.c0, rd.chirp, pass.weight);
        let triangles = pass.vertices.len() / 3;
        // The pupil on the grid about the central ray, the central ray's tilt taken out of phi; the one transform method adds the defocus phase pi xi^2 / (lambda L).
        // Draws one triangle of rays into the rows [r0, r1) of the grid, held from row r0 on in ur and ui, and returns the light it passes.
        let tri = |t: usize, ur: &mut [f64], ui: &mut [f64], (r0, r1): (usize, usize)| -> f64 {
            let mut passed = 0.0;
            let (va, vb, ve) = (pass.vertices[t * 3], pass.vertices[t * 3 + 1], pass.vertices[t * 3 + 2]);
            let ([ax, ay, pa], [bx, by, pb], [ex, ey, pe]) = ([va[0], va[1], va[2]], [vb[0], vb[1], vb[2]], [ve[0], ve[1], ve[2]]);
            let area = (bx - ax) * (ey - ay) - (ex - ax) * (by - ay);
            let amp_t = va[5];
            let i0 = ((ax.min(bx).min(ex) / dx + half_n).floor().max(0.0)) as usize;
            let i1 = ((ax.max(bx).max(ex) / dx + half_n).ceil().min(n_grid as f64 - 1.0)).max(0.0) as usize;
            let j0 = (((half_n - ay.max(by).max(ey) / dx).floor().max(0.0)) as usize).max(r0);
            let j1 = (((half_n - ay.min(by).min(ey) / dx).ceil().min(n_grid as f64 - 1.0)).max(0.0) as usize).min(r1.saturating_sub(1));
            if r1 == 0 || j0 > j1 {
                return 0.0;
            }
            for j in j0..=j1 {
                let y = (half_n - j as f64 - 0.5) * dx;
                for i in i0..=i1 {
                    let x = (i as f64 + 0.5 - half_n) * dx;
                    let wb = ((x - ax) * (ey - ay) - (ex - ax) * (y - ay)) / area;
                    let we = ((bx - ax) * (y - ay) - (x - ax) * (by - ay)) / area;
                    let wa = 1.0 - wb - we;
                    if wa < -1e-9 || wb < -1e-9 || we < -1e-9 {
                        continue;
                    }
                    let sx = wa * va[3] + wb * vb[3] + we * ve[3];
                    let sy = wa * va[4] + wb * vb[4] + we * ve[4];
                    // The iris edge, smoothed over the ramp width lambda d / reach mapped to the stop, so the light it diffracts fades out by the reach.
                    let other = wa * va[6] + wb * vb[6] + we * ve[6];
                    let t = (0.5 + (in_iris(sx, sy) / plan.ramp_stop).min(other / plan.ramp)).clamp(0.0, 1.0);
                    let mask = t * t * (3.0 - 2.0 * t);
                    if mask <= 0.0 {
                        continue;
                    }
                    let ph = wa * pa + wb * pb + we * pe + chirp * (x * x + y * y);
                    let amp = mask * amp_t;
                    let q = (j - r0) * n_grid + i;
                    ur[q] = amp * ph.cos();
                    ui[q] = amp * ph.sin();
                    passed += amp * amp * dx * dx;
                }
            }
            passed
        };
        // Each band of rows of the grid is cleared and drawn on a thread of its own; a band's sum of light is added in band order.
        let band_light = |k: usize, band: usize, ur: &mut [f64], ui: &mut [f64]| -> f64 {
            ur.fill(0.0);
            ui.fill(0.0);
            let rows = (k * band, k * band + ur.len() / n_grid);
            (0..triangles).map(|t| tri(t, ur, ui, rows)).sum()
        };
        let threads = crate::bands::workers(n_grid);
        let band = n_grid.div_ceil(threads);
        let passed: f64 = if threads == 1 {
            band_light(0, n_grid, &mut ur, &mut ui)
        } else {
            std::thread::scope(|scope| {
                let jobs: Vec<_> = ur
                    .chunks_mut(band * n_grid)
                    .zip(ui.chunks_mut(band * n_grid))
                    .enumerate()
                    .map(|(k, (rb, ib))| {
                        let band_light = &band_light;
                        scope.spawn(move || band_light(k, band, rb, ib))
                    })
                    .collect();
                jobs.into_iter().map(|j| j.join().expect("a band of the pupil grid")).sum()
            })
        };
        if pass_index == 0 {
            pupil_light = passed;
        }
        fft2(&mut ur, &mut ui, n_grid, false);
        let px = rd.px;
        // Field sample (i, j) of either method lands at to_sensor; from_sensor reads the field between its samples at a sensor point; `pitch` is the samples' spacing on the sensor and `gain` the intensity scale.
        let (pitch, gain, m) = (rd.pitch, rd.gain, rd.m);
        match method {
            WaveMethod::Single => {}
            WaveMethod::Transfer => {
                let kk = rd.kk_bin;
                rows2(&mut ur, &mut ui, n_grid, |j, ur, ui| {
                    let fy = if j < n_grid / 2 { j as f64 } else { j as f64 - n_grid as f64 };
                    for i in 0..n_grid {
                        let fx = if i < n_grid / 2 { i as f64 } else { i as f64 - n_grid as f64 };
                        let ph = kk * (fx * fx + fy * fy);
                        let (cs, sn) = (ph.cos(), ph.sin());
                        let re = ur[i] * cs - ui[i] * sn;
                        ui[i] = ur[i] * sn + ui[i] * cs;
                        ur[i] = re;
                    }
                });
            }
        }
        if method == WaveMethod::Transfer {
            fft2(&mut ur, &mut ui, n_grid, true);
        }
        let value = |q: usize| ur[q] * ur[q] + ui[q] * ui[q];
        let bin = |q: usize| if q < n_grid / 2 { q as f64 } else { q as f64 - n_grid as f64 };
        let to_sensor = |i: usize, j: usize| -> [f64; 2] {
            match method {
                // Row j of the pupil grid runs toward -y, so frequency bin j is the sensor's -y.
                WaveMethod::Single => [c0[0] + bin(i) * pitch, c0[1] - bin(j) * pitch],
                WaveMethod::Transfer => [c0[0] + m * (i as f64 + 0.5 - half_n) * dx, c0[1] + m * (half_n - j as f64 - 0.5) * dx],
            }
        };
        let from_sensor = |x: f64, y: f64| -> f64 {
            match method {
                WaveMethod::Single => {
                    let (fx, fy) = ((x - c0[0]) / pitch, -(y - c0[1]) / pitch);
                    let (i0, j0) = (fx.floor(), fy.floor());
                    if i0.abs() >= half_n - 1.0 || j0.abs() >= half_n - 1.0 {
                        return 0.0;
                    }
                    let (tx, ty) = (fx - i0, fy - j0);
                    let nn = n_grid as isize;
                    let at = |a: isize, b: isize| value((((b % nn) + nn) % nn) as usize * n_grid + (((a % nn) + nn) % nn) as usize);
                    let (a, b) = (i0 as isize, j0 as isize);
                    (at(a, b) * (1.0 - tx) + at(a + 1, b) * tx) * (1.0 - ty) + (at(a, b + 1) * (1.0 - tx) + at(a + 1, b + 1) * tx) * ty
                }
                WaveMethod::Transfer => {
                    let gxp = (x - c0[0]) / m / dx + half_n - 0.5;
                    let gyp = half_n - 0.5 - (y - c0[1]) / m / dx;
                    let (i0, j0) = (gxp.floor(), gyp.floor());
                    if i0 < 0.0 || j0 < 0.0 || i0 >= n_grid as f64 - 1.0 || j0 >= n_grid as f64 - 1.0 {
                        return 0.0;
                    }
                    let (tx, ty) = (gxp - i0, gyp - j0);
                    let q = j0 as usize * n_grid + i0 as usize;
                    (value(q) * (1.0 - tx) + value(q + 1) * tx) * (1.0 - ty) + (value(q + n_grid) * (1.0 - tx) + value(q + n_grid + 1) * tx) * ty
                }
            }
        };
        // A pixel is the mean of the field over its area: read at points no farther apart than the field's samples, or, for a field far finer than the pixels, the field's samples deposited where they land.
        let points = (px / pitch).ceil() as usize + 1;
        if points > MAX_PIXEL_POINTS {
            let share = (pitch * pitch) / (px * px);
            // Each band of grid rows deposits into an image of its own, and the images are added in band order.
            let deposit = |j0: usize, j1: usize| -> Vec<f64> {
                let mut acc = vec![0.0f64; out * out];
                for j in j0..j1 {
                    for i in 0..n_grid {
                        let v = value(j * n_grid + i);
                        if v <= 0.0 {
                            continue;
                        }
                        let [x, y] = to_sensor(i, j);
                        let (oi, oj) = (((x - center[0] + half) / px).floor(), ((center[1] + half - y) / px).floor());
                        if oi < 0.0 || oj < 0.0 || oi >= out as f64 || oj >= out as f64 {
                            continue;
                        }
                        acc[oj as usize * out + oi as usize] += v;
                    }
                }
                acc
            };
            let threads = crate::bands::workers(n_grid).min(DEPOSIT_THREADS);
            let band = n_grid.div_ceil(threads);
            let parts: Vec<Vec<f64>> = if threads == 1 {
                vec![deposit(0, n_grid)]
            } else {
                std::thread::scope(|scope| {
                    let jobs: Vec<_> = (0..threads).map(|k| { let deposit = &deposit; scope.spawn(move || deposit(k * band, ((k + 1) * band).min(n_grid))) }).collect();
                    jobs.into_iter().map(|j| j.join().expect("a band of the field")).collect()
                })
            };
            for part in &parts {
                for (p, v) in part.iter().enumerate() {
                    for ch in 0..3 {
                        rgb[p * 3 + ch] += weight[ch] * gain * v * share;
                    }
                }
            }
        } else {
            crate::bands::for_rows(&mut rgb, out * 3, |j, row| {
                for i in 0..out {
                    let mut v = 0.0;
                    for b in 0..points {
                        for a in 0..points {
                            v += from_sensor(center[0] - half + (i as f64 + (a as f64 + 0.5) / points as f64) * px, center[1] + half - (j as f64 + (b as f64 + 0.5) / points as f64) * px);
                        }
                    }
                    v *= gain / (points * points) as f64;
                    for ch in 0..3 {
                        row[i * 3 + ch] += weight[ch] * v;
                    }
                }
            });
        }
    }
    WaveImage { out, rgb, center, half_mm: half, method, closure_waves: plan.closure_waves, pupil_light, extent: plan.extent, distance: plan.distance, pupil_radius: plan.pupil_radius, window_mm: plan.window_mm, grid: n_grid, reach_mm: plan.reach_mm }
}

/// The image of the point source of `o` on its frame, for a normalized rig.
pub fn point_image(rig: &Rig, o: &WaveOptions) -> Result<WaveImage, WaveError> {
    Ok(render_plan(&wave_plan(rig, o)?))
}
