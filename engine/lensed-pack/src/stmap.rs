// STMap geometry for relensing a plate (core/stmap.js): the setup the chief ray solvers read, the solver settings kernels/stmap.wgsl shares, and the chief ray traces core/psf.js imports.

use lensed_core::rig::Rig;
use lensed_core::trace::{intersect_surface, normalize, refract, surface_normal, Vec3};
use lensed_core::util::hypot2;
use lensed_core::{paraxial_trace, Lens, Surface, SurfaceType};

use crate::Error;

// Wavelength of the mono maps, in nanometers.
pub const STMAP_LAMBDA_NM: f64 = 550.0;

// Wavelengths of the chromatic maps (red, green, blue): red is the long wavelength.
pub const CHROMATIC_LAMBDAS_NM: [f64; 3] = [650.0, 550.0, 450.0];

// The ideal pinhole uses the paraxial efl at this wavelength for every map.
pub const STMAP_EFL_LAMBDA_NM: f64 = 550.0;

// Value written to u and v of a pixel whose chief ray could not be traced.
pub const INVALID_UV: f64 = -1.0;

// Settings of the chief ray solver, SOLVER in core/stmap.js.
pub struct Solver {
    // Newton iterations at most.
    pub iterations: u32,
    // Difference step for ray slopes traced from the sensor.
    pub slope_step: f64,
    // Difference step in millimeters for ray offsets traced from the scene.
    pub offset_step: f64,
    // A stop hit within this many millimeters of the stop center ends the iteration early.
    pub converged_mm: f64,
    // A chief ray whose final stop hit is farther than this many millimeters from the stop center is invalid.
    pub accept_mm: f64,
}

pub const SOLVER: Solver = Solver { iterations: 8, slope_step: 1e-3, offset_step: 1e-2, converged_mm: 1e-9, accept_mm: 1e-3 };

// The geometry the CPU and GPU solvers read for a normalized rig, stmapSetup in core/stmap.js.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StmapSetup {
    pub stop: usize,
    pub efl: f64,
    pub sensor_z: f64,
    pub sensor_width: f64,
    pub sensor_height: f64,
    pub exit_pupil_z: f64,
    pub entrance_pupil_z: f64,
    // The plane rays from the scene start on, in front of every surface.
    pub start_z: f64,
}

pub fn stmap_setup(rig: &Rig) -> Result<StmapSetup, Error> {
    let lens = &rig.lens;
    let surfaces = &lens.surfaces;
    let stop = lens.stop_index().ok_or_else(|| Error::new("stmap: lens has no stop"))?;
    let para = paraxial_trace(lens, STMAP_EFL_LAMBDA_NM)?;
    if !(para.efl > 0.0) || !para.efl.is_finite() {
        return Err(Error::new("stmap: the lens needs a positive finite paraxial efl"));
    }
    let sd0 = surfaces[0].semi_diameter;
    Ok(StmapSetup {
        stop,
        efl: para.efl,
        sensor_z: rig.sensor.z.mm(),
        sensor_width: rig.sensor.width,
        sensor_height: rig.sensor.height,
        exit_pupil_z: para.exit_pupil_z,
        entrance_pupil_z: para.entrance_pupil_z,
        start_z: surfaces[0].vz().min(para.entrance_pupil_z) - 2.0 * sd0 - 1.0,
    })
}

// A ray at a surface: its hit point and unit direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub p: Vec3,
    pub d: Vec3,
}

// Crosses surface `s` from medium n_before into medium n_after: intersection, then refraction, cross in core/stmap.js.
// A stop between equal media passes the ray unchanged, as traceRay in core/trace.js does.
// Returns None when the ray misses the surface or is totally internally reflected.
fn cross(s: &Surface, n_before: f64, n_after: f64, p: &Vec3, d: &Vec3) -> Option<Ray> {
    // The fourth argument of intersectSurface in core/trace.js (forward) is unused there, so the Rust intersect_surface omits it.
    let t = intersect_surface(s, p, d);
    if t < 0.0 {
        return None;
    }
    let hit = [p[0] + t * d[0], p[1] + t * d[1], p[2] + t * d[2]];
    if s.kind == SurfaceType::Stop && n_before == n_after {
        return Some(Ray { p: hit, d: *d });
    }
    let out = refract(d, &surface_normal(s, &hit), n_before, n_after)?;
    Some(Ray { p: hit, d: normalize(&out) })
}

// Traces from the sensor side toward the scene through surfaces hi down to lo (both inclusive), traceBackward in core/stmap.js.
pub fn trace_backward(lens: &Lens, n: &[f64], p: Vec3, d: Vec3, hi: usize, lo: usize) -> Option<Ray> {
    let mut ray = Ray { p, d };
    let mut k = hi as isize;
    while k >= lo as isize {
        let u = k as usize;
        ray = cross(&lens.surfaces[u], n[u + 1], n[u], &ray.p, &ray.d)?;
        k -= 1;
    }
    Some(ray)
}

// Traces from the scene side toward the sensor through surfaces from..to-1 in order, traceForward in core/stmap.js.
// Semi diameters do not clip the ray.
// Returns the ray at the last surface crossed, or None when the ray misses a surface or is totally internally reflected.
pub fn trace_forward(lens: &Lens, n: &[f64], p: Vec3, d: Vec3, from: usize, to: usize) -> Option<Ray> {
    let mut ray = Ray { p, d };
    for k in from..to {
        ray = cross(&lens.surfaces[k], n[k], n[k + 1], &ray.p, &ray.d)?;
    }
    Some(ray)
}

// Hit of a ray on the stop plane, stopHit in core/stmap.js.
fn stop_hit(lens: &Lens, ray: &Ray, stop: usize) -> Option<[f64; 2]> {
    let t = intersect_surface(&lens.surfaces[stop], &ray.p, &ray.d);
    if t < 0.0 {
        return None;
    }
    Some([ray.p[0] + t * ray.d[0], ray.p[1] + t * ray.d[1]])
}

// Newton's method on a two parameter aim q so that residual(q), the stop hit, is (0, 0), solveAim in core/stmap.js.
// Returns (q, r) with the last residual, or None when a trace fails or the Jacobian is singular.
fn solve_aim(residual: impl Fn([f64; 2]) -> Option<[f64; 2]>, q0: [f64; 2], step: f64) -> Option<([f64; 2], [f64; 2])> {
    let mut q = q0;
    let mut r = residual(q)?;
    for _ in 0..SOLVER.iterations {
        if hypot2(r[0], r[1]) < SOLVER.converged_mm {
            break;
        }
        let rx = residual([q[0] + step, q[1]])?;
        let ry = residual([q[0], q[1] + step])?;
        let a = (rx[0] - r[0]) / step;
        let b = (ry[0] - r[0]) / step;
        let c = (rx[1] - r[1]) / step;
        let e = (ry[1] - r[1]) / step;
        let det = a * e - b * c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        q = [q[0] - (e * r[0] - b * r[1]) / det, q[1] - (a * r[1] - c * r[0]) / det];
        r = residual(q)?;
    }
    Some((q, r))
}

// Traces the chief ray that lands on sensor point (x, y) backward into the scene at the wavelength of the media `n`, chiefRayFromSensor in core/stmap.js.
// The aim is the ray slope (dx / -dz, dy / -dz) leaving the sensor, started toward the paraxial exit pupil center.
// Returns the ray's hit on the first surface and its unit direction toward the scene, or None.
pub fn chief_ray_from_sensor(lens: &Lens, setup: &StmapSetup, x: f64, y: f64, n: &[f64]) -> Option<Ray> {
    let origin = [x, y, setup.sensor_z];
    let to_pupil = setup.sensor_z - setup.exit_pupil_z;
    let q0 = if to_pupil > 1e-6 { [-x / to_pupil, -y / to_pupil] } else { [0.0, 0.0] };
    let last = lens.surfaces.len() - 1;
    let launch = |q: [f64; 2]| trace_backward(lens, n, origin, normalize(&[q[0], q[1], -1.0]), last, setup.stop + 1);
    let (q, r) = solve_aim(|q| launch(q).and_then(|ray| stop_hit(lens, &ray, setup.stop)), q0, SOLVER.slope_step)?;
    if hypot2(r[0], r[1]) > SOLVER.accept_mm {
        return None;
    }
    let ray = launch(q)?;
    let out = trace_backward(lens, n, ray.p, ray.d, setup.stop, 0)?;
    if !(out.d[2] < 0.0) {
        return None;
    }
    Some(out)
}
