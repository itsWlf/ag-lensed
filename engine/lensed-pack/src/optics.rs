// Optics the stage tables share: the iris radius, the direct path chief ray image of an emitter (core/starburst.js), and the energy an emitter brings into the lens (core/glare.js).

use lensed_core::rig::AUTO_FOCUS_LAMBDA_NM;
use lensed_core::lens::Lens;
use lensed_core::trace::{encounter_sequence, medium_indices, propagate_to_z, trace_sequence, Encounter};
use lensed_core::util::{hypot2, hypot3};
use lensed_core::{paraxial_trace, Emitter, Rig};

use crate::Error;

// Starburst texture size in texels per side, STARBURST_SIZE in core/starburst.js.
pub const STARBURST_SIZE: usize = 512;

// Ratio of the starburst raster width to the iris diameter, STARBURST_PADDING in core/starburst.js.
pub const STARBURST_PADDING: f64 = 2.0;

// Largest emitter distance in millimeters passed to the GPU, MAX_DISTANCE_MM in core/starburst.js.
pub const MAX_DISTANCE_MM: f64 = 1e30;

// Start grid chiefRayImage tries when the ray through the paraxial entrance pupil center is vignetted, CHIEF_START_RADII and CHIEF_START_ANGLES in core/starburst.js.
pub const CHIEF_START_RADII: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
pub const CHIEF_START_ANGLES: usize = 8;

// Number of times chief_ray_image halves a Newton step that loses the ray, CHIEF_STEP_HALVINGS in core/starburst.js.
pub const CHIEF_STEP_HALVINGS: usize = 6;

// Samples per side of the grid over the first surface's clear aperture whose traced image centroid chief_ray_image returns when no chief ray reaches the sensor, CHIEF_GRID_SAMPLES in core/starburst.js.
pub const CHIEF_GRID_SAMPLES: usize = 32;

// Unit vector, or [0, 0, -1] for a zero vector, as normalize3 in the JavaScript stage modules.
pub fn normalize3(v: [f64; 3]) -> [f64; 3] {
    let l = hypot3(v[0], v[1], v[2]);
    if l > 0.0 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 0.0, -1.0]
    }
}

// The emitter distance passed to the GPU: finite positive distances up to MAX_DISTANCE_MM, else MAX_DISTANCE_MM.
pub fn emitter_distance(e: &Emitter) -> f64 {
    match e.distance_mm {
        Some(d) if d.is_finite() && d > 0.0 => d.min(MAX_DISTANCE_MM),
        _ => MAX_DISTANCE_MM,
    }
}

// The iris radius in stop UV units at the auto focus wavelength, irisScaleOf in core/starburst.js.
pub fn iris_scale_of(rig: &Rig) -> Result<f64, Error> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    Ok(lensed_core::lens_iris_scale(&rig.lens, &para, rig.iris.f_number))
}

// Sensor distance in mm between neighboring starburst texels before starburst.size is applied, starburstTexelMm in core/starburst.js.
pub fn starburst_texel_mm(rig: &Rig, lambda_ref_nm: f64) -> Result<f64, Error> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let iris_radius_mm = iris_scale_of(rig)? * para.entrance_pupil_radius;
    let span = STARBURST_PADDING * 2.0 * iris_radius_mm;
    Ok((lambda_ref_nm * 1e-6 * para.efl.abs()) / span)
}

// The direction toward a source at sources.assumedDistanceMm whose direct path image (chief_ray_image at AUTO_FOCUS_LAMBDA_NM) lands at sensor point (x, y), imageDirection in core/starburst.js.
// Newton iteration on the slopes s of the direction (s, -1) from the pinhole guess (-x / eflX, -y / efl), with forward differences of step 1e-5, until the image lies within 1e-4 sensor pixel widths of the point, at most 12 steps, a step that loses the ray halved up to 6 times.
// Returns the unit direction, or the pinhole direction when the iteration cannot start.
pub fn image_direction(rig: &Rig, x: f64, y: f64) -> Result<[f64; 3], Error> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let (efl, efl_x) = (para.efl.abs(), para.efl_x.abs());
    let to_dir = |s: [f64; 2]| normalize3([s[0], s[1], -1.0]);
    let image_of = |s: [f64; 2]| -> Result<Option<[f64; 2]>, Error> {
        let e = Emitter { dir: to_dir(s), distance_mm: Some(rig.sources.assumed_distance_mm), ..Default::default() };
        Ok(chief_ray_image(rig, &e, AUTO_FOCUS_LAMBDA_NM)?.map(|h| [h.x, h.y]))
    };
    let mut s = [-x / efl_x, -y / efl];
    let Some(mut p) = image_of(s)? else { return Ok(to_dir(s)) };
    let tol = 1e-4 * (rig.sensor.width / rig.sensor.cols as f64);
    let h = 1e-5;
    for _ in 0..12 {
        let (rx, ry) = (p[0] - x, p[1] - y);
        if hypot2(rx, ry) < tol {
            break;
        }
        let (Some(px), Some(py)) = (image_of([s[0] + h, s[1]])?, image_of([s[0], s[1] + h])?) else { break };
        let a = (px[0] - p[0]) / h;
        let b = (py[0] - p[0]) / h;
        let c = (px[1] - p[1]) / h;
        let d = (py[1] - p[1]) / h;
        let det = a * d - b * c;
        if !(det.abs() > 0.0) {
            break;
        }
        let mut step = [(d * rx - b * ry) / det, (-c * rx + a * ry) / det];
        let mut next = [s[0] - step[0], s[1] - step[1]];
        let mut pn = image_of(next)?;
        let mut k = 0;
        while k < 6 && pn.is_none() {
            step = [step[0] / 2.0, step[1] / 2.0];
            next = [s[0] - step[0], s[1] - step[1]];
            pn = image_of(next)?;
            k += 1;
        }
        let Some(q) = pn else { break };
        s = next;
        p = q;
    }
    Ok(to_dir(s))
}

// |efl_x / efl| at the auto focus wavelength, the starburst's sensor pitch across over its pitch down, starburstAnamorphicRatio in core/starburst.js.
pub fn starburst_anamorphic_ratio(rig: &Rig) -> Result<f64, Error> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let m = (para.efl_x / para.efl).abs();
    Ok(if m.is_finite() && m > 0.0 { m } else { 1.0 })
}

// Sensor hit of an emitter's direct path chief ray.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChiefHit {
    pub x: f64,
    pub y: f64,
    pub throughput: f64,
}

// Traces the direct path chief ray of an emitter and returns its sensor hit, or None when it does not reach the sensor, chiefRayImage in core/starburst.js.
// The chief ray is found by Newton iteration on its crossing of the entrance pupil plane until its stop UV is below 1e-6.
pub fn chief_ray_image(rig: &Rig, emitter: &Emitter, lambda_nm: f64) -> Result<Option<ChiefHit>, Error> {
    let lens = &rig.lens;
    let para = paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM)?;
    let dir = normalize3(emitter.dir);
    if !(dir[2] < 0.0) {
        return Ok(None);
    }
    let dist = emitter_distance(emitter);
    let toward = [-dir[0], -dir[1], -dir[2]];
    let ez = para.entrance_pupil_z;
    let start_z = -2.0 * lens.surfaces[0].semi_diameter;
    let media = medium_indices(lens, lambda_nm)?;
    let seq = encounter_sequence(lens, None)?;
    let shoot = |qx: f64, qy: f64| {
        let d = normalize3([toward[0] + qx / dist, toward[1] + qy / dist, toward[2] + ez / dist]);
        let back = (start_z - ez) / d[2];
        let origin = [qx + d[0] * back, qy + d[1] * back, start_z];
        trace_sequence(lens, &origin, &d, lambda_nm, &media, &seq, true)
    };
    let mut q = [0.0, 0.0];
    let eps = 1e-4 * lens.surfaces[0].semi_diameter;
    let mut r = shoot(q[0], q[1]);
    if !(r.alive && r.stop_uv.is_some()) {
        let mut best = f64::INFINITY;
        for k in CHIEF_START_RADII {
            for a in 0..CHIEF_START_ANGLES {
                let phi = (2.0 * std::f64::consts::PI * a as f64) / CHIEF_START_ANGLES as f64;
                let qk = [k * para.entrance_pupil_radius * phi.cos(), k * para.entrance_pupil_radius * phi.sin()];
                let rk = shoot(qk[0], qk[1]);
                let Some(uv) = rk.stop_uv.filter(|_| rk.alive) else { continue };
                let m = hypot2(uv[0], uv[1]);
                if m < best {
                    best = m;
                    q = qk;
                    r = rk;
                }
            }
        }
    }
    let mut it = 0;
    while it < 8 && r.alive && r.stop_uv.is_some() {
        it += 1;
        let [u, v] = r.stop_uv.unwrap();
        if hypot2(u, v) < 1e-6 {
            break;
        }
        let ru = shoot(q[0] + eps, q[1]);
        let rv = shoot(q[0], q[1] + eps);
        let (Some(uu), Some(vv)) = (ru.stop_uv, rv.stop_uv) else { break };
        let a = (uu[0] - u) / eps;
        let b = (vv[0] - u) / eps;
        let c = (uu[1] - v) / eps;
        let d = (vv[1] - v) / eps;
        let det = a * d - b * c;
        if !(det.abs() > 0.0) {
            break;
        }
        let mut step = [(d * u - b * v) / det, (-c * u + a * v) / det];
        let mut next = [q[0] - step[0], q[1] - step[1]];
        let mut rn = shoot(next[0], next[1]);
        let mut h = 0;
        while h < CHIEF_STEP_HALVINGS && !(rn.alive && rn.stop_uv.is_some()) {
            step[0] /= 2.0;
            step[1] /= 2.0;
            next = [q[0] - step[0], q[1] - step[1]];
            rn = shoot(next[0], next[1]);
            h += 1;
        }
        if !rn.alive || rn.stop_uv.is_none() {
            break;
        }
        q = next;
        r = rn;
    }
    let z = rig.sensor.z.mm();
    if r.alive {
        if let Some(hit) = propagate_to_z(&r.pos, &r.dir, z) {
            return Ok(Some(ChiefHit { x: hit[0], y: hit[1], throughput: r.throughput }));
        }
    }
    // No chief ray reaches the sensor: the throughput weighted centroid of the rays that reach it, with their mean throughput, the rays crossing a CHIEF_GRID_SAMPLES square grid over the first surface's clear aperture at its vertex plane, as chiefRayImage in core/starburst.js.
    let n = CHIEF_GRID_SAMPLES;
    let front = &lens.surfaces[0];
    let span = front.semi_diameter;
    let back = (ez - front.vz()) / toward[2];
    let (mut sx, mut sy, mut st, mut count) = (0.0, 0.0, 0.0, 0usize);
    for i in 0..n {
        for j in 0..n {
            let fx = -span + ((i as f64 + 0.5) * 2.0 * span) / n as f64;
            let fy = -span + ((j as f64 + 0.5) * 2.0 * span) / n as f64;
            if fx * fx + fy * fy > span * span {
                continue;
            }
            let rk = shoot(fx + toward[0] * back, fy + toward[1] * back);
            if !rk.alive || !(rk.throughput > 0.0) {
                continue;
            }
            let Some(hk) = propagate_to_z(&rk.pos, &rk.dir, z) else { continue };
            sx += hk[0] * rk.throughput;
            sy += hk[1] * rk.throughput;
            st += rk.throughput;
            count += 1;
        }
    }
    if !(st > 0.0) {
        return Ok(None);
    }
    Ok(Some(ChiefHit { x: sx / st, y: sy / st, throughput: st / count as f64 }))
}

// Samples per side of the square grid over the entrance pupil plane on which direct_share counts the light the direct path delivers, DIRECT_SHARE_GRID in core/starburst.js.
pub const DIRECT_SHARE_GRID: usize = 48;

// Half width of that grid in iris radii on the entrance pupil plane.
pub const DIRECT_SHARE_REACH: f64 = 2.0;

// Points of the line across the entrance pupil plane on which direct_center looks for the chief ray, and its regula falsi steps, DIRECT_CENTER_SCAN and DIRECT_CENTER_STEPS in core/starburst.js.
pub const DIRECT_CENTER_SCAN: usize = 129;
pub const DIRECT_CENTER_STEPS: usize = 8;

// The x on the entrance pupil plane at which the chief ray of a parallel beam along `toward` (tilted along +x) crosses it, the ray through the stop's center, 0 on the axis; directCenter in core/starburst.js.
// Rays are traced at DIRECT_CENTER_SCAN points across twice the largest semi diameter on each side; the stop crossing's u changes sign across the chief ray, and of the pairs of neighbors that bracket it the one nearest the paraxial center is refined by DIRECT_CENTER_STEPS regula falsi steps.
// Without a bracket it is the point of the smallest |u|, and 0 when no ray reaches the stop.
fn direct_center(lens: &Lens, toward: &[f64; 3], ez: f64, start_z: f64, media: &[f64], seq: &[Encounter]) -> f64 {
    if toward[0] == 0.0 {
        return 0.0;
    }
    let reach = 2.0 * lens.surfaces.iter().fold(0.0f64, |m, s| m.max(s.semi_diameter));
    let back = (start_z - ez) / toward[2];
    let stop_u = |q: f64| -> f64 {
        let r = trace_sequence(lens, &[q + toward[0] * back, 0.0, start_z], toward, AUTO_FOCUS_LAMBDA_NM, media, seq, false);
        r.stop_uv.map_or(f64::NAN, |uv| uv[0])
    };
    let n = DIRECT_CENTER_SCAN;
    let qs: Vec<f64> = (0..n).map(|k| -reach + (2.0 * reach * k as f64) / (n - 1) as f64).collect();
    let us: Vec<f64> = qs.iter().map(|&q| stop_u(q)).collect();
    let mut pick: Option<usize> = None;
    for k in 0..n - 1 {
        if !(us[k].is_finite() && us[k + 1].is_finite()) || (us[k] > 0.0) == (us[k + 1] > 0.0) {
            continue;
        }
        if pick.is_none_or(|p| (qs[k] + qs[k + 1]).abs() < (qs[p] + qs[p + 1]).abs()) {
            pick = Some(k);
        }
    }
    let Some(p) = pick else {
        let mut best: Option<usize> = None;
        for k in 0..n {
            if us[k].is_finite() && best.is_none_or(|b| us[k].abs() < us[b].abs()) {
                best = Some(k);
            }
        }
        return best.map_or(0.0, |b| qs[b]);
    };
    let (mut a, mut fa, mut b, mut fb) = (qs[p], us[p], qs[p + 1], us[p + 1]);
    for _ in 0..DIRECT_CENTER_STEPS {
        if fb == fa {
            break;
        }
        let c = a - (fa * (b - a)) / (fb - fa);
        let fc = stop_u(c);
        if !fc.is_finite() {
            break;
        }
        if fc == 0.0 {
            return c;
        }
        if (fc > 0.0) == (fa > 0.0) {
            (a, fa) = (c, fc);
        } else {
            (b, fb) = (c, fc);
        }
    }
    if fb != fa {
        a - (fa * (b - a)) / (fb - fa)
    } else {
        a
    }
}

// The sum over a square grid of entrance pupil plane points about the chief ray's crossing (direct_center) of the throughput of the direct path rays from field angle theta (tilted along +x) that pass the iris opening and every rim, with throughput 1 when `fresnel` is false; directFlux in core/starburst.js.
fn direct_flux(rig: &Rig, theta: f64, fresnel: bool) -> Result<f64, Error> {
    let lens = &rig.lens;
    let para = paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM)?;
    let scale = iris_scale_of(rig)?;
    let toward = [theta.sin(), 0.0, theta.cos()];
    let ez = para.entrance_pupil_z;
    let start_z = -2.0 * lens.surfaces[0].semi_diameter;
    let media = medium_indices(lens, AUTO_FOCUS_LAMBDA_NM)?;
    let seq = encounter_sequence(lens, None)?;
    let n = DIRECT_SHARE_GRID;
    let half = DIRECT_SHARE_REACH * scale * para.entrance_pupil_radius;
    let center = direct_center(lens, &toward, ez, start_z, &media, &seq);
    let mut sum = 0.0;
    for i in 0..n {
        for j in 0..n {
            let qx = center - half + ((i as f64 + 0.5) * 2.0 * half) / n as f64;
            let qy = -half + ((j as f64 + 0.5) * 2.0 * half) / n as f64;
            let back = (start_z - ez) / toward[2];
            let origin = [qx + toward[0] * back, qy, start_z];
            let r = trace_sequence(lens, &origin, &toward, AUTO_FOCUS_LAMBDA_NM, &media, &seq, fresnel);
            let Some([u, v]) = r.stop_uv.filter(|_| r.alive && r.throughput > 0.0) else { continue };
            let rho = hypot2(u, v);
            if rho <= 1.0 && rho <= lensed_core::iris_edge_radius(&rig.iris, scale, v.atan2(u)) {
                sum += if fresnel { r.throughput } else { 1.0 };
            }
        }
    }
    Ok(sum)
}

// The share of an emitter's energy (emitter_energy) its direct path delivers at field angle theta: the throughput weighted rays of a parallel beam that pass the iris and every rim, over the rays an axial beam passes without losses; directShare in core/starburst.js.
// Rays are counted on a fixed grid over the entrance pupil plane, so the share holds the obliquity of the pupil, vignetting, and the Fresnel and absorption losses, as the traced disk does.
// The lens is taken as rotationally symmetric, as the field table takes it.
pub fn direct_share_at(rig: &Rig, theta: f64, axis_flux: f64) -> Result<f64, Error> {
    if !(axis_flux > 0.0) {
        return Ok(0.0);
    }
    Ok(direct_flux(rig, theta, true)? / axis_flux)
}

// The coating and absorption transmission of the direct path at field angle theta: the throughput weighted count of direct_flux over the plain count.
pub(crate) fn direct_transmission(rig: &Rig, theta: f64) -> Result<f64, Error> {
    let passed = direct_flux(rig, theta, false)?;
    if !(passed > 0.0) {
        return Ok(0.0);
    }
    Ok(direct_flux(rig, theta, true)? / passed)
}

// The axial count of direct_share_at: the rays an axial beam passes, each with throughput 1.
pub fn direct_axis_flux(rig: &Rig) -> Result<f64, Error> {
    direct_flux(rig, 0.0, false)
}

// The share of an emitter's energy its direct path delivers (direct_share_at), linearly interpolated between the whole degree field angles around its own, with the shares kept in `delivered` by field bucket and the axial count at -1; deliveredShare in core/contamination.js.
pub fn delivered_share(rig: &Rig, dir: &[f64; 3], delivered: &mut std::collections::HashMap<i64, f64>) -> Result<f64, Error> {
    let Some(f) = lensed_core::cutoff::field_of_direction(&normalize3(*dir)) else { return Ok(0.0) };
    let axis = match delivered.get(&-1) {
        Some(&a) => a,
        None => {
            let a = direct_axis_flux(rig)?;
            delivered.insert(-1, a);
            a
        }
    };
    let mut share = 0.0;
    for (k, w) in [(f.k, 1.0 - f.w), (f.k + 1, f.w)] {
        if !(w > 0.0) {
            continue;
        }
        let v = match delivered.get(&k) {
            Some(&v) => v,
            None => {
                let theta = (k as f64 * lensed_core::cutoff::FIELD_STEP_DEG).to_radians().min(0.5 * std::f64::consts::PI);
                let v = direct_share_at(rig, theta, axis)?;
                delivered.insert(k, v);
                v
            }
        };
        share += w * v;
    }
    Ok(share)
}

// True when the plate is the primary image and holds the source's light as the sensor received it: a plate source (meshes::from_plate) while render.primarySource is not "emitters" and a plate is loaded.
pub fn plate_holds(rig: &Rig, e: &Emitter, plate_loaded: bool) -> bool {
    plate_loaded && rig.render.primary_source != "emitters" && crate::meshes::from_plate(e)
}

// The share of a source's energy its light on the sensor carries: 1 for a source the plate holds, whose energy was taken from the plate after the lens, else the share its direct path delivers (delivered_share).
pub fn source_share(rig: &Rig, e: &Emitter, plate_loaded: bool, delivered: &mut std::collections::HashMap<i64, f64>) -> Result<f64, Error> {
    if plate_holds(rig, e, plate_loaded) {
        return Ok(1.0);
    }
    delivered_share(rig, &e.dir, delivered)
}

// The per channel energy an emitter brings into the lens, L * omega * cos(theta) * efl^2, or None for an emitter behind the lens or with zero radiance, emitterEnergy in core/glare.js.
// `color` replaces the radiance per channel (emitter_layer_color or emitter_layer_scale of lensed_core::spectra for a lamp spectrum).
pub fn emitter_energy_with(rig: &Rig, emitter: &Emitter, efl: f64, color: [f64; 3]) -> Option<[f64; 3]> {
    // None for an emitter behind the lens or with zero radiance, as emitter_energy.
    emitter_energy(rig, emitter, efl)?;
    let k = emitter_energy_k(rig, emitter, efl);
    Some([k * color[0], k * color[1], k * color[2]])
}

// The factor omega cos(theta) efl^2 of emitter_energy, for an emitter that enters the lens.
fn emitter_energy_k(rig: &Rig, emitter: &Emitter, efl: f64) -> f64 {
    let dir = normalize3(emitter.dir);
    let s = &rig.sensor;
    let pixel_area = (s.width / s.cols as f64) * (s.height / s.rows as f64);
    let a = if emitter.angular_radius > 0.0 { emitter.angular_radius } else { 0.0 };
    let omega = if a > 0.0 { 2.0 * std::f64::consts::PI * (1.0 - a.cos()) } else { pixel_area / (efl * efl) };
    omega * -dir[2] * efl * efl
}

pub fn emitter_energy(rig: &Rig, emitter: &Emitter, efl: f64) -> Option<[f64; 3]> {
    let radiance = emitter.radiance;
    if radiance[0] == 0.0 && radiance[1] == 0.0 && radiance[2] == 0.0 {
        return None;
    }
    let dir = normalize3(emitter.dir);
    if !(dir[2] < 0.0) {
        return None;
    }
    let s = &rig.sensor;
    let pixel_area = (s.width / s.cols as f64) * (s.height / s.rows as f64);
    let a = if emitter.angular_radius > 0.0 { emitter.angular_radius } else { 0.0 };
    let omega = if a > 0.0 { 2.0 * std::f64::consts::PI * (1.0 - a.cos()) } else { pixel_area / (efl * efl) };
    let k = omega * -dir[2] * efl * efl;
    Some([k * radiance[0], k * radiance[1], k * radiance[2]])
}

// Sensor position in mm of an emitter's halo center: its chief ray hit, else its image through a pinhole of focal lengths efl down and efl_x across (the image scale, lensed_core::sensor::image_scale), glareCenter in core/glare.js.
pub fn glare_center(rig: &Rig, emitter: &Emitter, efl: f64, efl_x: f64) -> Result<[f64; 2], Error> {
    if let Some(hit) = chief_ray_image(rig, emitter, AUTO_FOCUS_LAMBDA_NM)? {
        if hit.x.is_finite() && hit.y.is_finite() {
            return Ok([hit.x, hit.y]);
        }
    }
    let d = normalize3(emitter.dir);
    Ok([(efl_x * d[0]) / d[2], (efl * d[1]) / d[2]])
}
