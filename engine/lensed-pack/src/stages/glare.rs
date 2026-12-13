// Glare stage tables: the radial kernel, the halos, and the parameters with the veil (core/glare.js).

use lensed_core::rig::AUTO_FOCUS_LAMBDA_NM;
use lensed_core::util::hypot2;
use lensed_core::{paraxial_trace, Emitter, Rig};

use crate::bytes::{f32_bytes, padded16};
use crate::incremental::Recent;
use crate::optics::{emitter_energy_with, glare_center, source_share};
use std::collections::HashMap;
use crate::scene::{self, Blob};
use crate::stages::StageContext;
use crate::Error;

// Number of radial samples in the kernel texture, GLARE_KERNEL_SIZE in core/glare.js.
pub const GLARE_KERNEL_SIZE: usize = 1024;

// Fraction of the support radius, at its outer end, over which the raised cosine window takes the profile to zero, GLARE_TAPER in core/glare.js.
pub const GLARE_TAPER: f64 = 0.25;

// Half width of the Gaussian pixel filter's integration window in standard deviations, FILTER_REACH in core/glare.js.
const FILTER_REACH: f64 = 8.0;

// Simpson intervals for the normalization and for each convolution sample, NORM_STEPS and CONV_STEPS in core/glare.js.
const NORM_STEPS: usize = 8192;
const CONV_STEPS: usize = 256;

// Bytes of one Halo in kernels/glare.wgsl.
pub const HALO_BYTES: usize = 32;

// Bytes of Params in kernels/glare.wgsl.
pub const PARAMS_BYTES: usize = 48;

// The unnormalized glare profile 1 / (theta^2 + theta0^2)^(n / 2) for angles in radians, glareProfile in core/glare.js.
pub fn glare_profile(theta: f64, exponent: f64, theta_zero: f64) -> f64 {
    (theta * theta + theta_zero * theta_zero).powf(-0.5 * exponent)
}

// Raised cosine window over the outer GLARE_TAPER of the support radius, taper in core/glare.js.
fn taper(r: f64, radius: f64) -> f64 {
    if r >= radius {
        return 0.0;
    }
    let start = (1.0 - GLARE_TAPER) * radius;
    if r <= start {
        return 1.0;
    }
    0.5 * (1.0 + ((std::f64::consts::PI * (r - start)) / (radius - start)).cos())
}

// Integral of f(r) over [a, b] with the substitution u = ln(1 + r / rs), composite Simpson rule with `steps` intervals made even, integrateLog in core/glare.js.
fn integrate_log(f: impl Fn(f64) -> f64, a: f64, b: f64, rs: f64, steps: usize) -> f64 {
    if !(b > a) {
        return 0.0;
    }
    let n = steps + steps % 2;
    let ua = (a / rs).ln_1p();
    let ub = (b / rs).ln_1p();
    let du = (ub - ua) / n as f64;
    let mut sum = 0.0;
    for i in 0..=n {
        let u = ua + i as f64 * du;
        let r = rs * u.exp_m1();
        let w = if i == 0 || i == n {
            1.0
        } else if i % 2 == 1 {
            4.0
        } else {
            2.0
        };
        sum += w * f(r) * (r + rs);
    }
    (sum * du) / 3.0
}

// exp(-x) I0(x) for x >= 0 by the polynomial approximations 9.8.1 and 9.8.2 of Abramowitz and Stegun, besselI0e in core/glare.js.
pub(crate) fn bessel_i0e(x: f64) -> f64 {
    if x <= 3.75 {
        let t = (x / 3.75) * (x / 3.75);
        let i0 = 1.0 + t * (3.5156229 + t * (3.0899424 + t * (1.2067492 + t * (0.2659732 + t * (0.0360768 + t * 0.0045813)))));
        return i0 * (-x).exp();
    }
    let t = 3.75 / x;
    let p = 0.39894228
        + t * (0.01328592
            + t * (0.00225319 + t * (-0.00157565 + t * (0.00916281 + t * (-0.02057706 + t * (0.02635537 + t * (-0.01647633 + t * 0.00392377)))))));
    p / x.sqrt()
}

// Glare geometry of a normalized rig for a layer of cols by rows pixels, glareGeometry in core/glare.js.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub efl: f64,
    // Support radius R, the sensor diagonal, in mm.
    pub radius_mm: f64,
    // Pixel filter standard deviation, half a layer pixel, in mm.
    pub sigma_mm: f64,
    // Core width efl * tan(theta0) in mm.
    pub core_mm: f64,
    pub theta_zero: f64,
    pub exponent: f64,
    pub fraction: f64,
}

// The glare geometry of a normalized rig for a layer of cols by rows pixels, glareGeometry in core/glare.js.
pub fn glare_geometry(rig: &Rig, cols: u32, rows: u32) -> Result<Geometry, Error> {
    let g = &rig.glare;
    let efl = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?.efl.abs();
    let theta_zero = (g.theta_zero * std::f64::consts::PI) / 180.0;
    let pixel = ((rig.sensor.width / cols as f64) * (rig.sensor.height / rows as f64)).sqrt();
    Ok(Geometry {
        efl,
        radius_mm: hypot2(rig.sensor.width, rig.sensor.height),
        sigma_mm: 0.5 * pixel,
        core_mm: efl * theta_zero.tan(),
        theta_zero,
        exponent: g.exponent,
        fraction: g.fraction,
    })
}

// The constant for which it times the windowed profile integrates to 1 over the disk of radius R on the sensor, glareNormalization in core/glare.js.
pub fn glare_normalization(geo: &Geometry) -> f64 {
    let f = |r: f64| 2.0 * std::f64::consts::PI * r * taper(r, geo.radius_mm) * glare_profile((r / geo.efl).atan(), geo.exponent, geo.theta_zero);
    let total = integrate_log(f, 0.0, geo.radius_mm, geo.core_mm, NORM_STEPS);
    if total > 0.0 {
        1.0 / total
    } else {
        0.0
    }
}

// The unfiltered glare density at distance r mm from the emitter's image, as a fraction of the emitter's energy per mm^2, glareDensity in core/glare.js.
pub fn glare_density(r: f64, geo: &Geometry, norm: f64) -> f64 {
    let w = taper(r, geo.radius_mm);
    if w == 0.0 {
        return 0.0;
    }
    geo.fraction * norm * w * glare_profile((r / geo.efl).atan(), geo.exponent, geo.theta_zero)
}

// The radial kernel texture of a glare layer, glareKernel in core/glare.js.
pub struct Kernel {
    // Filtered density at radius scale_mm * (exp(i * u_max / (count - 1)) - 1), in float32 as the Float32Array of the JavaScript.
    pub data: Vec<f32>,
    pub count: usize,
    pub scale_mm: f64,
    pub u_max: f64,
    pub extent_mm: f64,
}

// Builds the radial kernel texture of a normalized rig for a glare layer of cols by rows pixels, glareKernel in core/glare.js.
pub fn glare_kernel(rig: &Rig, cols: u32, rows: u32, count: usize) -> Result<Kernel, Error> {
    Ok(kernel_of(&glare_geometry(rig, cols, rows)?, count))
}

// The radial kernel of a glare geometry, which is everything the kernel reads of the rig and the layer.
fn kernel_of(geo: &Geometry, count: usize) -> Kernel {
    let geo = *geo;
    let norm = glare_normalization(&geo);
    let sigma = geo.sigma_mm;
    let radius = geo.radius_mm;
    let extent = radius + FILTER_REACH * sigma;
    let scale = sigma;
    let u_max = (extent / scale).ln_1p();
    let rs_conv = geo.core_mm.min(sigma);
    let inv2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut data = vec![0.0f32; count];
    for i in 0..count {
        let r = scale * ((i as f64 * u_max) / (count - 1) as f64).exp_m1();
        // Radial form of the 2D Gaussian convolution: K_c(r) = integral of rho K(rho) / sigma^2 exp(-(r - rho)^2 / (2 sigma^2)) I0e(r rho / sigma^2) d rho.
        let f = |rho: f64| {
            let d = r - rho;
            (rho * glare_density(rho, &geo, norm) * (-d * d * inv2s2).exp() * bessel_i0e((r * rho) / (sigma * sigma))) / (sigma * sigma)
        };
        let a = (r - FILTER_REACH * sigma).max(0.0);
        let b = radius.min(r + FILTER_REACH * sigma);
        data[i] = integrate_log(f, a, b, rs_conv, CONV_STEPS) as f32;
    }
    Kernel { data, count, scale_mm: scale, u_max, extent_mm: extent }
}

// One halo of glareSources in core/glare.js: its sensor center in mm and its color, glare.gain times the energy the emitter's direct path delivers times the share the lens contamination lets through.
#[derive(Clone, Copy, Debug)]
pub struct Halo {
    pub x: f64,
    pub y: f64,
    pub color: [f64; 3],
}

// The halos and the veil of a normalized rig for an emitter list, ignoring inFrame, glareSources in core/glare.js.
// `transmitted` is the share of the light the lens contamination's screen lets through, specular and scattered (Shares::transmitted), 1 without contamination: the light it blocks never reaches the surfaces that scatter the glare.
// A halo is the scatter of the light the source's direct path carries, so it takes the share that path delivers, as the disk it is taken from, or all of it for a source the plate holds (optics::source_share); the veil also gathers the light the rims and the iris stop, so it takes the energy entering the lens.
// `delivered` keeps the delivered shares by field bucket and must belong to the rig's lens and iris.
pub fn glare_sources(rig: &Rig, emitters: &[Emitter], transmitted: f64, plate_loaded: bool, delivered: &mut HashMap<i64, f64>) -> Result<(Vec<Halo>, [f64; 3]), Error> {
    let g = &rig.glare;
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let efl = para.efl.abs();
    // The image scale of a source at sources.assumedDistanceMm places a halo whose chief ray misses the sensor.
    let [across, down] = lensed_core::sensor::image_scale(rig, Some(rig.sources.assumed_distance_mm))?;
    let mut halos = vec![];
    let mut total = [0.0; 3];
    // A lamp emitter's energy is that of the color its spectrum traces to at the rig's wavelength samples (emitterLayerColor).
    let lambdas = lensed_core::color::wavelength_samples(rig.render.wavelengths as usize);
    for e in emitters {
        let color = lensed_core::spectra::emitter_layer_color(e.radiance, e.spectrum.as_deref(), &lambdas, lensed_core::WorkingSpace::Rec709);
        let Some(energy) = emitter_energy_with(rig, e, efl, color) else { continue };
        for c in 0..3 {
            total[c] += energy[c];
        }
        if g.fraction > 0.0 {
            let [x, y] = glare_center(rig, e, down.abs(), across.abs())?;
            let share = source_share(rig, e, plate_loaded, delivered)?;
            halos.push(Halo { x, y, color: energy.map(|v| g.gain * transmitted * share * v) });
        }
    }
    let area = rig.sensor.width * rig.sensor.height;
    Ok((halos, total.map(|v| (g.gain * g.veil * transmitted * v) / area)))
}

// The glare section of the packed scene for an export frame.
// The halos draw into a layer at the sensor size with pre-scale 1.
pub fn pack(ctx: &StageContext) -> Result<scene::Glare, Error> {
    Ok(pack_cached(ctx, &mut KernelCache::default(), 1.0)?.expect("a cache that builds its kernels has one"))
}

impl Geometry {
    fn values(&self) -> [f64; 7] {
        [self.efl, self.radius_mm, self.sigma_mm, self.core_mm, self.theta_zero, self.exponent, self.fraction]
    }

    fn of(v: &[f64]) -> Option<Geometry> {
        let &[efl, radius_mm, sigma_mm, core_mm, theta_zero, exponent, fraction] = v else { return None };
        Some(Geometry { efl, radius_mm, sigma_mm, core_mm, theta_zero, exponent, fraction })
    }
}

// The bytes KernelCache::insert takes for the radial kernel of a glare geometry (the seven values KernelCache::next_job gave), built on any thread: the geometry, the kernel's three numbers, and its samples.
pub fn kernel_job(geometry: &[f64]) -> Result<Vec<u8>, Error> {
    let geo = Geometry::of(geometry).ok_or_else(|| Error::new("glare job: a geometry is seven numbers"))?;
    let kernel = kernel_of(&geo, GLARE_KERNEL_SIZE);
    let mut out = Vec::with_capacity(80 + kernel.data.len() * 4);
    for v in geo.values().into_iter().chain([kernel.scale_mm, kernel.u_max, kernel.extent_mm]) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&f32_bytes(&kernel.data));
    Ok(out)
}

impl KernelCache {
    // The job that builds the kernel the last pack lacked, when none is out for it: its number and the seven values of its geometry.
    pub(crate) fn next_job(&mut self) -> Option<(u32, [f64; 7])> {
        let geo = self.pending?;
        if self.jobs.iter().any(|(_, g)| *g == geo) {
            return None;
        }
        self.next_job = self.next_job.wrapping_add(1);
        self.jobs.push((self.next_job, geo));
        Some((self.next_job, geo.values()))
    }

    // Keeps the kernel job `id` built (kernel_job), or forgets the job with None; true when the last pack waited for it.
    pub(crate) fn insert(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        let Some(at) = self.jobs.iter().position(|(n, _)| *n == id) else { return Ok(false) };
        let (_, geo) = self.jobs.remove(at);
        let Some(bytes) = bytes else { return Ok(false) };
        if bytes.len() < 80 || (bytes.len() - 80) % 4 != 0 {
            return Err(Error::new("glare job: the bytes end early"));
        }
        let head: Vec<f64> = bytes[..80].as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect();
        if head[..7].iter().map(|v| v.to_bits()).ne(geo.values().iter().map(|v| v.to_bits())) {
            return Err(Error::new("glare job: the kernel was built for another geometry"));
        }
        let data: Vec<f32> = bytes[80..].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        let kernel = Kernel { count: data.len(), data, scale_mm: head[7], u_max: head[8], extent_mm: head[9] };
        let waited = self.pending == Some(geo);
        if waited {
            self.pending = None;
        }
        // A kernel the last pack did not wait for is kept behind the one it drew.
        let first = if waited { None } else { self.kernels.0.first().map(|(g, _)| *g) };
        self.kernels.insert(geo, kernel, GLARE_KERNELS);
        if let Some(g) = first {
            self.kernels.touch(&g);
        }
        Ok(waited)
    }
}

// Kernels kept, most recently used first.
pub const GLARE_KERNELS: usize = 4;

// The radial kernels of the last GLARE_KERNELS glare geometries packed (glare_geometry of the rig and the layer size).
// While `deferred` is set, a kernel the cache lacks is left to a job of the host (crate::probes): the pack draws the halos with the most recent kernel, or has no section before the first, and `pending` names the geometry it waits for.
#[derive(Default)]
pub struct KernelCache {
    kernels: Recent<Geometry, Kernel>,
    pub(crate) deferred: bool,
    pub(crate) pending: Option<Geometry>,
    // The jobs handed out, by number.
    jobs: Vec<(u32, Geometry)>,
    next_job: u32,
    // The delivered shares of the halos and the lens and iris they belong to.
    delivered: Option<(lensed_core::Lens, lensed_core::rig::Iris, HashMap<i64, f64>)>,
}

// As pack, building the radial kernel only when the parts of the rig it reads or the layer size differ from those the cache holds it for; None while the cache has no kernel and waits for the first.
// `transmitted` is the share of the light the lens contamination lets through (glare_sources).
pub fn pack_cached(ctx: &StageContext, cache: &mut KernelCache, transmitted: f64) -> Result<Option<scene::Glare>, Error> {
    let rig = ctx.rig;
    let pre_scale = 1.0;
    let [cols, rows] = ctx.pattern_size;
    let geo = glare_geometry(rig, cols, rows)?;
    if cache.kernels.touch(&geo) {
        cache.pending = None;
    } else if cache.deferred {
        cache.pending = Some(geo);
    } else {
        cache.pending = None;
        cache.kernels.insert(geo, kernel_of(&geo, GLARE_KERNEL_SIZE), GLARE_KERNELS);
    }
    let Some(kernel) = cache.kernels.first() else { return Ok(None) };
    // updateHalos: one Halo per source, at least one zero Halo.
    if !cache.delivered.as_ref().is_some_and(|(l, i, _)| *l == rig.lens && *i == rig.iris) {
        cache.delivered = Some((rig.lens.clone(), rig.iris.clone(), HashMap::new()));
    }
    let delivered = &mut cache.delivered.as_mut().expect("delivered shares").2;
    let (halos, veil) = glare_sources(rig, ctx.emitters, transmitted, ctx.plate.is_some(), delivered)?;
    let stride = HALO_BYTES / 4;
    let mut data = vec![0.0f32; halos.len().max(1) * stride];
    for (k, h) in halos.iter().enumerate() {
        let o = k * stride;
        data[o] = h.x as f32;
        data[o + 1] = h.y as f32;
        data[o + 4] = (h.color[0] * pre_scale) as f32;
        data[o + 5] = (h.color[1] * pre_scale) as f32;
        data[o + 6] = (h.color[2] * pre_scale) as f32;
    }
    let veil = veil.map(|v| v * pre_scale);
    let params =
        [rig.sensor.width, rig.sensor.height, kernel.scale_mm, kernel.u_max, kernel.extent_mm, kernel.count as f64, 0.0, 0.0, veil[0], veil[1], veil[2], 0.0];
    let params: Vec<f32> = params.iter().map(|&v| v as f32).collect();
    debug_assert_eq!(params.len() * 4, PARAMS_BYTES);
    Ok(Some(scene::Glare {
        params: Blob(f32_bytes(&params)),
        halos: Blob(padded16(f32_bytes(&data))),
        count: halos.len() as u32,
        kernel: scene::Kernel1d { count: kernel.count as u32, data: Blob(f32_bytes(&kernel.data)) },
    }))
}
