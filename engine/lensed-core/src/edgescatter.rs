//! Diffuse edge and wall scatter (core/edgescatter.js): the light that dies at a rim or meets a wall of lens.walls, redistributed by the finish there and traced on to the sensor.
//! Peterson 1999 ("Stray light calculation methods with optical ray trace software", Proc. SPIE 3780): find the surfaces the source lights, then scatter from them with importance sampling toward the detector.
//! Every scattering point sends its samples toward the clear aperture of the next surface the scattered light meets (the sensor itself behind the last surface).

use serde_json::Value;

use crate::color::{spectral_rgb_weights, wavelength_samples};
use crate::iris::{iris_area, iris_edge_radius};
use crate::lens::{Lens, Wall};
use crate::rig::{wall_gap, Iris, Rig, AUTO_FOCUS_LAMBDA_NM};
use crate::sensor::paraxial_trace;
use crate::sources::Emitter;
use crate::spectra::emitter_spectrum_weights;
use crate::trace::{
    encounter_sequence, intersect_wall, medium_indices, propagate_to_z, trace_sequence, wall_leg_ratio, wall_reflectance_sp, Encounter, TraceError, Vec3,
};

/// Finishes of an element rim or a wall, EDGE_FINISHES in core/rig.js.
pub use crate::rig::EDGE_FINISHES;

/// Fraction of a wall's radius the scattered samples of a wall point start inside it, WALL_INSET in core/edgescatter.js.
pub const WALL_INSET: f64 = 1e-9;

/// Polar steps of the hemispherical Fresnel average of ground_reflectance.
const GROUND_STEPS: usize = 2000;

/// Hemispherical reflectance of the inked finish, US 4,989,960 (EDGE_FINISH_PRESETS in core/edgescatter.js).
pub const INKED_REFLECTANCE: f64 = 0.1;

/// Hemispherical reflectance of the anodized finish, one less the solar absorptance 0.95 of a black anodic film (SAE 932123).
pub const ANODIZED_REFLECTANCE: f64 = 0.05;

/// Standard deviations a splat is cut at, SPLAT_CUT_SIGMA in core/edgescatter.js.
pub const SPLAT_CUT_SIGMA: f64 = 3.0;

/// The diffuse internal reflectance of a smooth interface between a medium of index n and air, groundReflectance in core/edgescatter.js: 1 - (1 - re) / n^2.
pub fn ground_reflectance(n: f64) -> f64 {
    if !(n > 1.0) {
        return 0.0;
    }
    let mut re = 0.0;
    for i in 0..GROUND_STEPS {
        let t = ((i as f64 + 0.5) / GROUND_STEPS as f64) * (std::f64::consts::PI / 2.0);
        let ci = t.cos();
        let st = t.sin() / n;
        let ct = (1.0 - st * st).sqrt();
        let rs = (ci - n * ct) / (ci + n * ct);
        let rp = (n * ci - ct) / (n * ci + ct);
        re += 0.5 * (rs * rs + rp * rp) * 2.0 * ci * t.sin() * (std::f64::consts::PI / 2.0 / GROUND_STEPS as f64);
    }
    1.0 - (1.0 - re) / (n * n)
}

/// Hemispherical reflectance of a finish for light traveling in a medium of index n, finishReflectance in core/edgescatter.js.
pub fn finish_reflectance(finish: &str, n: f64) -> f64 {
    match finish {
        "ground" => ground_reflectance(n),
        "inked" => INKED_REFLECTANCE,
        "anodized" => ANODIZED_REFLECTANCE,
        _ => 0.0,
    }
}

fn str_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(|v| v.as_str())
}

/// The finish of the rim of surface k: its own edgeFinish, else lens.edgeFinish, rimFinish in core/edgescatter.js.
pub fn rim_finish(lens: &Lens, k: usize) -> &str {
    str_of(lens.surfaces.get(k).and_then(|s| s.extra.get("edgeFinish"))).or_else(|| str_of(lens.extra.get("edgeFinish"))).unwrap_or("none")
}

/// The finish of a wall, "none" when it names none.
pub fn wall_finish(w: &Wall) -> &str {
    str_of(w.extra.get("finish")).unwrap_or("none")
}

/// True when a normalized rig scatters at any rim or wall, edgeScatterActive in core/edgescatter.js.
/// edgeScatter.enabled false switches it off whatever the finishes say, edgeScatterActive in core/edgescatter.js.
pub fn edge_scatter_active(rig: &Rig) -> bool {
    if rig.extra.get("edgeScatter").and_then(|s| s.get("enabled")).and_then(|v| v.as_bool()) == Some(false) {
        return false;
    }
    let lens = &rig.lens;
    if lens.surfaces.iter().enumerate().any(|(k, s)| s.kind != crate::lens::SurfaceType::Stop && rim_finish(lens, k) != "none") {
        return true;
    }
    lens.wall_list().iter().any(|w| wall_finish(w) != "none")
}

/// The edgeScatter section of a rig: {gain, pupilSamples, maxSamples, splatPixels, neighbors}.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeScatterSettings {
    /// The gain of the edgeScatter layer, which the splats are drawn at.
    pub gain: f64,
    pub pupil_samples: usize,
    pub max_samples: usize,
    pub splat_pixels: f64,
    pub neighbors: usize,
}

/// The rig's edgeScatter section, which a normalized rig carries.
pub fn edge_scatter_settings(rig: &Rig) -> EdgeScatterSettings {
    let s = rig.extra.get("edgeScatter");
    let f = |k: &str| s.and_then(|s| s.get(k)).and_then(|v| v.as_f64()).unwrap_or(0.0);
    EdgeScatterSettings {
        gain: f("gain"),
        pupil_samples: f("pupilSamples") as usize,
        max_samples: f("maxSamples") as usize,
        splat_pixels: f("splatPixels"),
        neighbors: f("neighbors") as usize,
    }
}

/// One splat: the landing point on the sensor in mm, the standard deviation of its footprint in mm (sample_sigmas), and its rgb flux in the units of the ghost meshes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Splat {
    pub x: f64,
    pub y: f64,
    pub sigma: f64,
    pub rgb: [f64; 3],
}

/// The energy accounting of edgeScatterSplats in core/edgescatter.js.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Accounting {
    pub ledger: [f64; 3],
    pub redistributed: [f64; 3],
    pub sampled: [f64; 3],
    pub landed: [f64; 3],
    pub in_frame: [f64; 3],
    pub points: usize,
    pub samples: usize,
}

/// The k-th of m points of a Vogel spiral over the unit disk, rotated by `turn` radians.
fn vogel(k: usize, m: usize, turn: f64) -> [f64; 2] {
    let r = ((k as f64 + 0.5) / m as f64).sqrt();
    let a = k as f64 * 2.399963229728653 + turn;
    [r * a.cos(), r * a.sin()]
}

/// The k-th of m cosine weighted directions about the unit normal, rotated by `turn` radians, lambertDirection in core/edgescatter.js (Malley's method).
pub fn lambert_direction(normal: &Vec3, k: usize, m: usize, turn: f64) -> Vec3 {
    let [u, v] = vogel(k, m, turn);
    lambert_from_disk(normal, u, v)
}

/// The cosine weighted direction about the unit normal of the unit disk point (u, v), lambertFromDisk in core/edgescatter.js.
fn lambert_from_disk(normal: &Vec3, u: f64, v: f64) -> Vec3 {
    let r: Vec3 = if normal[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let dn = r[0] * normal[0] + r[1] * normal[1] + r[2] * normal[2];
    let t = [r[0] - dn * normal[0], r[1] - dn * normal[1], r[2] - dn * normal[2]];
    let tl = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
    let t1 = [t[0] / tl, t[1] / tl, t[2] / tl];
    let t2 = [normal[1] * t1[2] - normal[2] * t1[1], normal[2] * t1[0] - normal[0] * t1[2], normal[0] * t1[1] - normal[1] * t1[0]];
    let w = (1.0 - u * u - v * v).max(0.0).sqrt();
    [u * t1[0] + v * t2[0] + w * normal[0], u * t1[1] + v * t2[1] + w * normal[1], u * t1[2] + v * t2[2] + w * normal[2]]
}

/// The step on the unit disk of the sample directions for the derivative of a sample's landing point, DIFFERENTIAL_STEP in core/edgescatter.js.
pub const DIFFERENTIAL_STEP: f64 = 1e-4;

/// Primes that order the shared direction set, SAMPLE_STRIDE and SAMPLE_STRIDE_ALT in core/edgescatter.js.
pub const SAMPLE_STRIDE: usize = 7919;
pub const SAMPLE_STRIDE_ALT: usize = 7907;

/// The rim crossing of a ray dying at a surface: where its leg from `from` to `to` leaves the cylinder of the rim's radius, or None when the leg starts outside it.
fn rim_point(from: &Vec3, to: &Vec3, radius: f64) -> Option<Vec3> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    if from[0] * from[0] + from[1] * from[1] > radius * radius {
        return None;
    }
    let t = intersect_wall(radius, from, &d);
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    Some([from[0] + t * d[0], from[1] + t * d[1], from[2] + t * d[2]])
}

enum Death {
    Rim { surface: usize, from: Vec3, hit: Vec3, throughput: f64 },
    Wall { wall: usize, hit: Vec3, dir: Vec3, throughput: f64 },
    Other,
}

fn iris_out(iris: &Iris, scale: f64, uv: [f64; 2]) -> bool {
    uv[0].hypot(uv[1]) > iris_edge_radius(iris, scale, uv[1].atan2(uv[0]))
}

/// Where the direct path of one ray dies, traceToDeath in core/edgescatter.js.
/// The death and the throughput arriving there are the rim loss ledger's record of trace_sequence (`rim`, `rim_throughput`), which the field probes' ledger (cutoff.rs) counts too.
#[allow(clippy::too_many_arguments)]
fn trace_to_death(lens: &Lens, bare: &Lens, seq: &[Encounter], origin: &Vec3, dir: &Vec3, lambda_nm: f64, media: &[f64], iris: &Iris, scale: f64) -> Death {
    let r = trace_sequence(bare, origin, dir, lambda_nm, media, seq, true);
    if let Some(uv) = r.stop_uv {
        if iris_out(iris, scale, uv) {
            return Death::Other;
        }
    }
    if !r.alive {
        if r.rim < 1 {
            return Death::Other;
        }
        let k = r.rim as usize;
        // The leg on which the ray died starts where it left the encounter before.
        let from = trace_sequence(bare, origin, dir, lambda_nm, media, &seq[..k], false).pos;
        return death_at(lens, k, from, r.dir, r.rim_throughput);
    }
    let (p, d) = (r.pos, r.dir);
    let Some(plane) = lens.sensor_plane.as_ref() else { return Death::Other };
    let end = propagate_to_z(&p, &d, plane.z);
    let vz: Vec<f64> = lens.surfaces.iter().map(|s| s.vz()).collect();
    for (w, wall) in lens.wall_list().iter().enumerate() {
        let Some(end) = end else { continue };
        if wall_gap(&vz, wall.z_start_mm) != Some(lens.surfaces.len() - 1) || !(wall_leg_ratio(wall, &p, &end, false, false) > 1.0) {
            continue;
        }
        let t = intersect_wall(wall.radius_mm, &p, &d);
        let hit = [p[0] + t * d[0], p[1] + t * d[1], p[2] + t * d[2]];
        if !(t >= 0.0) || hit[2] < wall.z_start_mm || hit[2] > wall.z_end_mm {
            continue;
        }
        return Death::Wall { wall: w, hit, dir: d, throughput: r.throughput };
    }
    Death::Other
}

/// The death of a ray at the rim of encounter k, which left surface k - 1 at `from` along `d` with throughput `tp` arriving at surface k, deathAt in core/edgescatter.js.
fn death_at(lens: &Lens, k: usize, from: Vec3, d: Vec3, tp: f64) -> Death {
    let s = &lens.surfaces[k];
    let vz: Vec<f64> = lens.surfaces.iter().map(|s| s.vz()).collect();
    for (w, wall) in lens.wall_list().iter().enumerate() {
        if wall_gap(&vz, wall.z_start_mm) != Some(k - 1) {
            continue;
        }
        let t = intersect_wall(wall.radius_mm, &from, &d);
        if !(t >= 0.0) {
            continue;
        }
        let hit = [from[0] + t * d[0], from[1] + t * d[1], from[2] + t * d[2]];
        if hit[2] >= wall.z_start_mm && hit[2] <= wall.z_end_mm {
            return Death::Wall { wall: w, hit, dir: d, throughput: tp };
        }
    }
    // The edge scatters the light whose leg leaves the rim's cylinder before the surface's vertex plane.
    if !(d[2] > 0.0) {
        return Death::Other;
    }
    let t = (s.vz() - from[2]) / d[2];
    if !(t > 0.0) {
        return Death::Other;
    }
    let to = [from[0] + t * d[0], from[1] + t * d[1], s.vz()];
    if to[0] * to[0] + to[1] * to[1] <= s.semi_diameter * s.semi_diameter {
        return Death::Other;
    }
    Death::Rim { surface: k, from, hit: to, throughput: tp }
}

struct Point {
    at: Vec3,
    normal: Vec3,
    flux: f64,
    next: usize,
    // Target plane z and radius, or the sensor rectangle.
    z: f64,
    radius: f64,
    sensor: bool,
}

fn add(acc: &mut [f64; 3], w: f64, rgb: &[f64; 3]) {
    for c in 0..3 {
        acc[c] += w * rgb[c];
    }
}

/// The edge scatter splats of a normalized rig for a list of emitters, edgeScatterSplats in core/edgescatter.js.
/// `pixel_area` is the sensor pixel area in mm^2, None for the rig's own.
/// `layer` is [cols, rows] of the layer the splats are drawn into, which sets the smallest footprint, None for the rig's pattern layer.
pub fn edge_scatter_splats(rig: &Rig, emitters: &[Emitter], pixel_area: Option<f64>, layer: Option<[u32; 2]>) -> Result<(Vec<Splat>, Accounting), TraceError> {
    let lens = &rig.lens;
    let es = edge_scatter_settings(rig);
    let mut acc = Accounting::default();
    let mut splats = vec![];
    if !edge_scatter_active(rig) || emitters.is_empty() {
        return Ok((splats, acc));
    }
    let para = paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM).map_err(|e| TraceError::Path(e.to_string()))?;
    let efl = para.efl.abs();
    let scale = crate::iris::lens_iris_scale(lens, &para, rig.iris.f_number);
    let iris = rig.iris.clone();
    let pupil_area = para.entrance_pupil_radius * para.entrance_pupil_radius * iris_area(&rig.iris, scale);
    let px_area = pixel_area.unwrap_or((rig.sensor.width / rig.sensor.cols as f64) * (rig.sensor.height / rig.sensor.rows as f64));
    let lambdas = wavelength_samples(rig.render.wavelengths as usize);
    let space = rig.working_space();
    let rgb_w = spectral_rgb_weights(&lambdas, space);
    let sd0 = lens.surfaces[0].semi_diameter;
    let start_z = -2.0 * sd0;
    let z_entrance = para.entrance_pupil_z;
    let g = es.pupil_samples;
    let mut bare = lens.clone();
    bare.walls = None;
    bare.sensor_plane = None;
    bare.iris_face = None;
    let direct = encounter_sequence(lens, None)?;
    let hw = 0.5 * rig.sensor.width;
    let hh = 0.5 * rig.sensor.height;
    let zs = rig.sensor.z.mm();
    let budget = (es.max_samples / lambdas.len()).max(1);
    let [layer_cols, layer_rows] = layer.unwrap_or_else(|| pattern_layer_size(rig));
    let floor = splat_sigma_mm(rig, layer_cols, layer_rows).powi(2);
    let vz: Vec<f64> = lens.surfaces.iter().map(|s| s.vz()).collect();
    for (ei, e) in emitters.iter().enumerate() {
        let l = (e.dir[0] * e.dir[0] + e.dir[1] * e.dir[1] + e.dir[2] * e.dir[2]).sqrt();
        let dir = [e.dir[0] / l, e.dir[1] / l, e.dir[2] / l];
        let radiance = e.radiance;
        if !(dir[2] < 0.0) || (radiance[0] == 0.0 && radiance[1] == 0.0 && radiance[2] == 0.0) {
            continue;
        }
        let a = if e.angular_radius > 0.0 { e.angular_radius } else { 0.0 };
        let omega = if a > 0.0 { 4.0 * std::f64::consts::PI * (a / 2.0).sin().powi(2) } else { px_area / (efl * efl) };
        let flux_scale = (omega * efl * efl * -dir[2]) / pupil_area;
        let Some(spectrum) = emitter_spectrum_weights(radiance, e.spectrum.as_deref(), &lambdas, space) else { continue };
        let w = [-dir[0], -dir[1], -dir[2]];
        let tan = w[0].hypot(w[1]) / w[2];
        let cx = (w[0] / w[2]) * z_entrance;
        let cy = (w[1] / w[2]) * z_entrance;
        let half = sd0 * (1.0 + tan);
        let cell = (2.0 * half / g as f64).powi(2);
        // The samples of this emitter that land on the sensor plane, every wavelength.
        let mut landed: Vec<Landed> = vec![];
        for (wi, &lambda_nm) in lambdas.iter().enumerate() {
            if !(spectrum[wi] > 0.0) {
                continue;
            }
            let media = medium_indices(lens, lambda_nm)?;
            let color = rgb_w[wi].map(|x| x * spectrum[wi] * flux_scale);
            let mut points: Vec<Point> = vec![];
            for j in 0..g {
                for i in 0..g {
                    let q = [cx - half + (i as f64 + 0.5) * (2.0 * half / g as f64), cy - half + (j as f64 + 0.5) * (2.0 * half / g as f64), z_entrance];
                    let back = (start_z - z_entrance) / w[2];
                    let origin = [q[0] + back * w[0], q[1] + back * w[1], start_z];
                    match trace_to_death(lens, &bare, &direct, &origin, &w, lambda_nm, &media, &iris, scale) {
                        Death::Other => {}
                        Death::Rim { surface, from, hit, throughput } => {
                            if !(throughput > 0.0) {
                                continue;
                            }
                            let finish = rim_finish(lens, surface);
                            if finish == "none" {
                                continue;
                            }
                            let rho = finish_reflectance(finish, media[surface]);
                            let flux = throughput * cell;
                            add(&mut acc.ledger, flux, &color);
                            add(&mut acc.redistributed, flux * rho, &color);
                            let s = &lens.surfaces[surface];
                            let Some(at) = rim_point(&from, &hit, s.semi_diameter) else { continue };
                            if !(rho > 0.0) {
                                continue;
                            }
                            points.push(Point {
                                at,
                                normal: [-at[0] / s.semi_diameter, -at[1] / s.semi_diameter, 0.0],
                                flux: flux * rho,
                                next: surface,
                                z: s.vz(),
                                radius: s.semi_diameter,
                                sensor: false,
                            });
                        }
                        Death::Wall { wall, hit, dir: d, throughput } => {
                            if !(throughput > 0.0) {
                                continue;
                            }
                            let wl = &lens.wall_list()[wall];
                            let finish = wall_finish(wl);
                            if finish == "none" {
                                continue;
                            }
                            let gap = wall_gap(&vz, wl.z_start_mm).map_or(0, |k| k + 1);
                            let rho = finish_reflectance(finish, media[gap]);
                            let normal = [-hit[0] / wl.radius_mm, -hit[1] / wl.radius_mm, 0.0];
                            let ci = (d[0] * normal[0] + d[1] * normal[1]).abs();
                            let (rs, rp) = wall_reflectance_sp(wl, ci, lambda_nm);
                            let flux = throughput * cell * (1.0 - 0.5 * (rs + rp));
                            add(&mut acc.ledger, flux, &color);
                            add(&mut acc.redistributed, flux * rho, &color);
                            if !(rho > 0.0) {
                                continue;
                            }
                            let (z, radius, sensor) =
                                if gap < lens.surfaces.len() { (lens.surfaces[gap].vz(), lens.surfaces[gap].semi_diameter, false) } else { (zs, 0.0, true) };
                            // The samples start WALL_INSET of the radius inside the wall, as in core/edgescatter.js.
                            let at = [hit[0] * (1.0 - WALL_INSET), hit[1] * (1.0 - WALL_INSET), hit[2]];
                            points.push(Point { at, normal, flux: flux * rho, next: gap, z, radius, sensor });
                        }
                    }
                }
            }
            acc.points += points.len();
            if points.is_empty() {
                continue;
            }
            let stride = points.len().div_ceil(budget).max(1);
            let per = (budget / points.len().div_ceil(stride)).max(1);
            // One Vogel set of `total` directions, visited in the order g * step mod total, as in core/edgescatter.js.
            let total = points.len().div_ceil(stride) * per;
            let step = if total.is_multiple_of(SAMPLE_STRIDE) { SAMPLE_STRIDE_ALT } else { SAMPLE_STRIDE };
            let turn = ((ei as f64 * 0.414214 + wi as f64 * 0.732051) % 1.0) * 2.0 * std::f64::consts::PI;
            let mut g: usize = 0;
            let mut pi = 0;
            while pi < points.len() {
                let pt = &points[pi];
                let weight_all = pt.flux * stride.min(points.len() - pi) as f64;
                let seq = &direct[pt.next.min(direct.len())..];
                for _ in 0..per {
                    let [du, dv] = vogel(((g as u64 * step as u64) % total as u64) as usize, total, turn);
                    let om = lambert_from_disk(&pt.normal, du, dv);
                    g += 1;
                    if !(om[2] > 0.0) {
                        continue;
                    }
                    let tq = (pt.z - pt.at[2]) / om[2];
                    let qx = pt.at[0] + tq * om[0];
                    let qy = pt.at[1] + tq * om[1];
                    let miss = if pt.sensor { qx.abs() > hw || qy.abs() > hh } else { qx * qx + qy * qy > pt.radius * pt.radius };
                    if miss {
                        continue;
                    }
                    let weight = weight_all / per as f64;
                    add(&mut acc.sampled, weight, &color);
                    acc.samples += 1;
                    // The landing point and throughput of a direction from the point, landOf in core/edgescatter.js.
                    let land_of = |o: &Vec3| -> Option<([f64; 2], f64)> {
                        if !(o[2] > 0.0) {
                            return None;
                        }
                        if seq.is_empty() {
                            let t = (pt.z - pt.at[2]) / o[2];
                            return Some(([pt.at[0] + t * o[0], pt.at[1] + t * o[1]], 1.0));
                        }
                        let r = trace_sequence(lens, &pt.at, o, lambda_nm, &media, seq, true);
                        if !r.alive {
                            return None;
                        }
                        if let Some(uv) = r.stop_uv {
                            if iris_out(&iris, scale, uv) {
                                return None;
                            }
                        }
                        let end = propagate_to_z(&r.pos, &r.dir, zs)?;
                        Some(([end[0], end[1]], r.throughput))
                    };
                    let Some((land, tp)) = land_of(&om) else { continue };
                    // The ray differential footprint, as core/edgescatter.js: the landing point's derivatives over the disk point map the sample's share of the disk onto the sensor.
                    let deriv = |eu: f64, ev: f64| -> Option<[f64; 2]> {
                        let (o, _) = land_of(&lambert_from_disk(&pt.normal, du + eu, dv + ev))?;
                        let e = (eu * eu + ev * ev).sqrt();
                        Some([(o[0] - land[0]) / e, (o[1] - land[1]) / e])
                    };
                    let h = DIFFERENTIAL_STEP;
                    let da = deriv(if du > 0.0 { -h } else { h }, 0.0);
                    let db = deriv(0.0, if dv > 0.0 { -h } else { h });
                    let cross = match (da, db) {
                        (Some(a), Some(b)) => (a[0] * b[1] - a[1] * b[0]).abs(),
                        (Some(a), None) | (None, Some(a)) => a[0] * a[0] + a[1] * a[1],
                        (None, None) => 0.0,
                    };
                    let flux = weight * tp;
                    add(&mut acc.landed, flux, &color);
                    landed.push(Landed { x: land[0], y: land[1], rgb: color.map(|c| c * flux), wi, variance: cross / (2.0 * total as f64) });
                }
                pi += stride;
            }
        }
        // Each landed sample is drawn over its footprint, and the part of it inside the frame is the in frame flux.
        let sigmas = sample_sigmas(&landed, es.neighbors, floor);
        for (p, &sigma) in landed.iter().zip(&sigmas) {
            let inside = frame_fraction(p.x, p.y, sigma, hw, hh);
            if !(inside > 0.0) {
                continue;
            }
            add(&mut acc.in_frame, inside, &p.rgb);
            splats.push(Splat { x: p.x, y: p.y, sigma, rgb: p.rgb });
        }
    }
    Ok((splats, acc))
}

/// A sample that lands on the sensor plane: its point in mm, its rgb flux, and its wavelength index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landed {
    pub x: f64,
    pub y: f64,
    pub rgb: [f64; 3],
    pub wi: usize,
    /// The variance in mm^2 of the sample's ray differential footprint, 0 when unknown.
    pub variance: f64,
}

/// Size [cols, rows] the rig's pattern layer is drawn at, render.patternScale of the sensor resolution at render.flareOutput (crate::resample::pattern_drawn_size), patternLayerSize in core/edgescatter.js.
pub fn pattern_layer_size(rig: &Rig) -> [u32; 2] {
    crate::resample::pattern_drawn_size(rig)
}

/// The standard deviation in mm of the footprint of every landed sample of one emitter, sampleSigmas in core/edgescatter.js.
/// A variable kernel estimate (Breiman, Meisel, Purcell 1977; Silverman 1986, section 5.3) with the variance d^2 W / 2 + floor, d the distance to the k-th nearest other sample and W the number of wavelengths that land a sample.
/// No footprint is narrower than the sample's ray differential footprint (Landed::variance).
pub fn sample_sigmas(samples: &[Landed], neighbors: usize, floor: f64) -> Vec<f64> {
    let n = samples.len();
    let own = |i: usize| if samples[i].variance > 0.0 { samples[i].variance } else { 0.0 };
    let mut out: Vec<f64> = (0..n).map(|i| (own(i) + floor).sqrt()).collect();
    if n < 2 || neighbors < 1 {
        return out;
    }
    let k = neighbors.min(n - 1);
    let mut seen: Vec<usize> = samples.iter().map(|p| p.wi).collect();
    seen.sort_unstable();
    seen.dedup();
    let w = seen.len() as f64;
    let points: Vec<[f64; 2]> = samples.iter().map(|p| [p.x, p.y]).collect();
    let d = kth_neighbor_distances(&points, k);
    for i in 0..n {
        out[i] = (((d[i] * d[i] * w) / 2.0).max(own(i)) + floor).sqrt();
    }
    out
}

/// For every point, the distance to its k-th nearest other point (1 <= k < n), kthNeighborDistances in core/edgescatter.js: a uniform grid of about one point per cell, searched in square rings.
pub fn kth_neighbor_distances(points: &[[f64; 2]], k: usize) -> Vec<f64> {
    let n = points.len();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in points {
        x0 = x0.min(p[0]);
        x1 = x1.max(p[0]);
        y0 = y0.min(p[1]);
        y1 = y1.max(p[1]);
    }
    let side = ((n as f64).sqrt().ceil() as usize).clamp(1, 1024);
    let cell = (x1 - x0).max(y1 - y0).max(1e-9) / side as f64;
    let cols = side.min(((x1 - x0) / cell).floor() as usize + 1);
    let rows = side.min(((y1 - y0) / cell).floor() as usize + 1);
    let at = |v: f64, v0: f64, m: usize| -> usize { (((v - v0) / cell).floor().max(0.0) as usize).min(m - 1) };
    let mut buckets: Vec<Vec<usize>> = vec![vec![]; cols * rows];
    for (i, p) in points.iter().enumerate() {
        buckets[at(p[1], y0, rows) * cols + at(p[0], x0, cols)].push(i);
    }
    let mut out = vec![0.0; n];
    let mut best: Vec<f64> = Vec::with_capacity(k);
    for i in 0..n {
        let p = points[i];
        let ci = at(p[0], x0, cols) as i64;
        let cj = at(p[1], y0, rows) as i64;
        best.clear();
        for ring in 0..=(cols + rows) as i64 {
            for j in (cj - ring)..=(cj + ring) {
                if j < 0 || j >= rows as i64 {
                    continue;
                }
                for c in (ci - ring)..=(ci + ring) {
                    if c < 0 || c >= cols as i64 || (j - cj).abs().max((c - ci).abs()) != ring {
                        continue;
                    }
                    for &q in &buckets[j as usize * cols + c as usize] {
                        if q == i {
                            continue;
                        }
                        let dx = points[q][0] - p[0];
                        let dy = points[q][1] - p[1];
                        let d2 = dx * dx + dy * dy;
                        if best.len() == k && d2 >= best[k - 1] {
                            continue;
                        }
                        if best.len() < k {
                            best.push(d2);
                        }
                        let mut t = best.len() - 1;
                        while t > 0 && best[t - 1] > d2 {
                            best[t] = best[t - 1];
                            t -= 1;
                        }
                        best[t] = d2;
                    }
                }
            }
            // Every point outside the searched rings lies at least ring cells from p.
            if best.len() == k && best[k - 1] <= (ring as f64 * cell).powi(2) {
                break;
            }
        }
        out[i] = best[k - 1].sqrt();
    }
    out
}

/// The error function, Abramowitz and Stegun 7.1.26 (absolute error below 1.5e-7), erf in core/edgescatter.js.
pub fn erf(x: f64) -> f64 {
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let y = 1.0 - ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-a * a).exp();
    if x < 0.0 {
        -y
    } else {
        y
    }
}

/// The part of a Gaussian of standard deviation sigma about c, cut at SPLAT_CUT_SIGMA standard deviations, that lies in [-h, h].
fn cut_part(c: f64, sigma: f64, h: f64) -> f64 {
    let cut = SPLAT_CUT_SIGMA * sigma;
    let lo = (-h).max(c - cut);
    let hi = h.min(c + cut);
    if !(hi > lo) {
        return 0.0;
    }
    let k = 1.0 / (std::f64::consts::SQRT_2 * sigma);
    (erf((hi - c) * k) - erf((lo - c) * k)) / (2.0 * erf(SPLAT_CUT_SIGMA / std::f64::consts::SQRT_2))
}

/// The part of a footprint inside the frame |x| <= hw, |y| <= hh, frameFraction in core/edgescatter.js.
pub fn frame_fraction(x: f64, y: f64, sigma: f64, hw: f64, hh: f64) -> f64 {
    let cut = SPLAT_CUT_SIGMA * sigma;
    if x - cut >= -hw && x + cut <= hw && y - cut >= -hh && y + cut <= hh {
        return 1.0;
    }
    cut_part(x, sigma, hw) * cut_part(y, sigma, hh)
}

/// The mass of the normalized Gaussian inside the square of SPLAT_CUT_SIGMA standard deviations, splatMass in core/edgescatter.js.
pub fn splat_mass() -> f64 {
    erf(SPLAT_CUT_SIGMA / std::f64::consts::SQRT_2).powi(2)
}

/// The standard deviation in mm of the smallest footprint on a layer of cols by rows pixels, splatSigmaMm in core/edgescatter.js.
pub fn splat_sigma_mm(rig: &Rig, cols: u32, rows: u32) -> f64 {
    edge_scatter_settings(rig).splat_pixels * ((rig.sensor.width / cols as f64) * (rig.sensor.height / rows as f64)).sqrt()
}
