// Defocused disks of water drops and dust on the front element, and the cones of drops and the diffuse veil of dust on the rear element (core/contamination.js, dropCone, diskTable, diskParticles, diskValueAt).
// A particle on the front element sends the light it takes from a source on into many directions; as an object at the lens it is out of focus, and the light of the directions whose rays from it pass the iris and every rim lands on the sensor as a disk of the iris shape.
// The pixel at sensor point x takes the direction of field tangent x / efl; a particle at front element point P lights it when the ray from P in that direction passes the iris and every rim (diskTable, traced through the lens).
// The light a particle sends in a direction is the source irradiance on it times its area times its angular function, so the layer is the sum over particles of their area times their pass, times the sum over sources of their irradiance times the angular function.
// A water drop is a spherical cap of the contact angle and water index WATER_INDEX that refracts the light it takes into a cone about the incident direction (dropCone); dust sends the share `diffuse` of the light it blocks into a Lambertian lobe (Lambert 1760).

use std::f64::consts::PI;

use lensed_core::color::{spectral_rgb_weights, wavelength_samples, WorkingSpace};
use lensed_core::lens::{Lens, SurfaceType};
use lensed_core::rig::{Iris, AUTO_FOCUS_LAMBDA_NM};
use lensed_core::trace::{intersect_surface, medium_indices, normalize, refract, surface_normal, surface_sag_z};
use lensed_core::util::hypot2;
use lensed_core::Rig;

use crate::Error;

// Refractive index of water at 20 degrees Celsius in the visible (Hale and Querry 1973, Applied Optics 12, 555), WATER_INDEX in core/contamination.js.
pub const WATER_INDEX: f64 = 1.333;

// Uniform bins over the deviation angle of a drop's cone, DROP_CONE_TEXELS in core/contamination.js.
pub const DROP_CONE_TEXELS: usize = 256;

// Samples over the cap's normal tilt from which the cone is gathered, DROP_CONE_SAMPLES in core/contamination.js.
pub const DROP_CONE_SAMPLES: usize = 65536;

// Field tangent nodes of the disk table, from the axis to the sensor corner, DISK_FIELD_NODES in core/contamination.js.
pub const DISK_FIELD_NODES: usize = 64;

// Samples per side of the disk table's grid over the front element's clear aperture, DISK_PUPIL_NODES in core/contamination.js.
pub const DISK_PUPIL_NODES: usize = 64;

// Particles of the front element drawn one by one, the largest first, DISK_KEPT in core/contamination.js.
pub const DISK_KEPT: usize = 256;

// Cells per side of the grid over the front element into which the other particles are gathered, DISK_CELLS in core/contamination.js.
pub const DISK_CELLS: usize = 24;

// Columns of the grid of plate cells that light the drops while the plate is the primary image, PLATE_LIGHT_COLS in core/contamination.js.
pub const PLATE_LIGHT_COLS: usize = 32;

// Byte sizes of the uniform and the table entries of the disk passes of kernels/contamination.wgsl.
pub const DISK_PARAMS_BYTES: usize = 96;
pub const DISK_SOURCE_BYTES: usize = 32;

// Unpolarized Fresnel transmission from index n1 into n2 at the cosine of incidence cos_i, 0 past the critical angle (Born and Wolf, section 1.5.3).
pub fn fresnel_transmission(n1: f64, n2: f64, cos_i: f64) -> f64 {
    let si = (n1 / n2) * (1.0 - cos_i * cos_i).max(0.0).sqrt();
    if si >= 1.0 {
        return 0.0;
    }
    let ct = (1.0 - si * si).sqrt();
    let rs = ((n1 * cos_i - n2 * ct) / (n1 * cos_i + n2 * ct)).powi(2);
    let rp = ((n1 * ct - n2 * cos_i) / (n1 * ct + n2 * cos_i)).powi(2);
    1.0 - 0.5 * (rs + rp)
}

// The angular function of the light a water drop sends on: per steradian of deviation from the incident direction, per unit of the light on its contact circle, in DROP_CONE_TEXELS uniform bins out to `max` radians; `share` is its integral.
#[derive(Clone, Debug, PartialEq)]
pub struct Cone {
    pub max: f64,
    pub share: f64,
    pub bins: Vec<f64>,
}

// The cone of a spherical cap drop of contact angle `contact_deg` on glass of index n_glass at normal incidence, dropCone in core/contamination.js.
// On the front element (exit false) the light enters the cap from air and leaves through the flat contact face into the glass, and the direction it takes there is given as the air direction that refracts into it, sin(delta) = n sin(beta - beta').
// On the rear element (exit true) the light leaves the glass through the flat contact face and the cap into air, sin(beta + delta) = n sin(beta); past the critical angle it stays in the drop.
// beta is the tilt of the cap's normal where a ray crosses it, so a ray at radius R sin(beta) carries 2 sin(beta) cos(beta) d(beta) / sin^2(contact) of the light on the contact circle, times the Fresnel transmissions of both faces.
pub fn drop_cone(contact_deg: f64, n_glass: f64, exit: bool) -> Cone {
    let c = contact_deg.to_radians();
    let nw = WATER_INDEX;
    let n = DROP_CONE_SAMPLES;
    let db = c / n as f64;
    let mut rays: Vec<(f64, f64)> = Vec::with_capacity(n);
    for i in 0..n {
        let b = (i as f64 + 0.5) * db;
        let weight = (2.0 * b.sin() * b.cos() * db) / (c.sin() * c.sin());
        let ray = if !exit {
            let bp = (b.sin() / nw).asin();
            let psi = b - bp;
            let s = nw * psi.sin();
            if s >= 1.0 {
                None
            } else {
                Some((s.asin(), fresnel_transmission(1.0, nw, b.cos()) * fresnel_transmission(nw, n_glass, psi.cos())))
            }
        } else {
            let s = nw * b.sin();
            if s >= 1.0 {
                None
            } else {
                Some((s.asin() - b, fresnel_transmission(n_glass, nw, 1.0) * fresnel_transmission(nw, 1.0, b.cos())))
            }
        };
        if let Some((d, t)) = ray {
            rays.push((d, weight * t));
        }
    }
    let max = rays.iter().fold(0.0f64, |m, r| m.max(r.0));
    let k = DROP_CONE_TEXELS;
    let mut bins = vec![0.0; k];
    let mut share = 0.0;
    if max > 0.0 {
        for &(d, e) in &rays {
            bins[((d / max * k as f64) as usize).min(k - 1)] += e;
            share += e;
        }
        for (j, b) in bins.iter_mut().enumerate() {
            let lo = (j as f64 / k as f64) * max;
            let hi = ((j + 1) as f64 / k as f64) * max;
            *b /= 2.0 * PI * (lo.cos() - hi.cos());
        }
    }
    Cone { max, share, bins }
}

// The cone's value per steradian at deviation `delta` radians, linear between bin centers and 0 past `max`, coneAt in core/contamination.js.
pub fn cone_at(cone: &Cone, delta: f64) -> f64 {
    if !(cone.max > 0.0) || delta >= cone.max || delta < 0.0 {
        return 0.0;
    }
    let k = cone.bins.len();
    let t = (delta / cone.max) * k as f64 - 0.5;
    if t <= 0.0 {
        return cone.bins[0];
    }
    let i = (t.floor() as usize).min(k - 1);
    let j = (i + 1).min(k - 1);
    let f = t - i as f64;
    cone.bins[i] * (1.0 - f) + cone.bins[j] * f
}

// A pass table: per color channel, per field tangent node t_i = tauMax i / (nodes - 1) along +x, and per point of a nodes by nodes grid over [-sd, sd]^2 of a plane in air at z from the vertex of lens surface `surface`, the stop UV of the ray from that point in that direction, traced through the surfaces from `start` on, and its margin, the least of 1 - r / semiDiameter over those surfaces but the stop, at the channel's wavelength (disk_wavelengths).
// A particle at height h in front of the plane (behind it when h is negative) sends the ray of field tangent (t, 0) through the plane at its own point plus h (t, 0), so the front element's table also serves a pane in front of the lens.
// A ray from plane point P with direction tangent tau lands on the sensor at about a P + b tau (the paraxial ray matrix of the surfaces from `start`); for the front table a is 0 and b the focal length, as for a lens focused at infinity.
#[derive(Clone, Debug, PartialEq)]
pub struct DiskTable {
    pub tau_max: f64,
    // Half width of the grid in mm.
    pub sd: f64,
    // The plane's z relative to the vertex of surface `surface` in mm, the least sag of that surface over its clear aperture or 0.
    pub z: f64,
    pub surface: usize,
    pub start: usize,
    pub a: f64,
    pub b: f64,
    pub nodes: usize,
    // Channels: 3 (red, green, blue).
    pub channels: usize,
    // (u, v, margin, 0) per node, channel by channel, layer by layer (field node), row (y) by column (x).
    pub data: Vec<f32>,
}

// The color channels of the disk table.
pub const DISK_CHANNELS: usize = 3;

// The wavelength of each color channel, at which the disk table is traced, diskWavelengths in core/contamination.js: the mean of the rig's wavelength samples (render.wavelengths) weighted by the positive part of each channel's Rec. 709 weight (color::spectral_rgb_weights).
pub fn disk_wavelengths(rig: &Rig) -> [f64; 3] {
    let lambdas = wavelength_samples(rig.render.wavelengths.max(1) as usize);
    let w = spectral_rgb_weights(&lambdas, WorkingSpace::Rec709);
    let mut out = [AUTO_FOCUS_LAMBDA_NM; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let (mut num, mut den) = (0.0, 0.0);
        for (l, wl) in lambdas.iter().zip(&w) {
            let k = wl[c].max(0.0);
            num += l * k;
            den += k;
        }
        if den > 0.0 {
            *o = num / den;
        }
    }
    out
}

// Stop UV and margin of a ray that misses a surface or is totally reflected.
const DISK_MISS: [f64; 3] = [4.0, 4.0, -1.0];

// Traces the ray from point (px, py) of the plane at z relative to the vertex of surface `surface` in the direction of field tangent (t, 0) through the surfaces from `start` on without clipping, diskRay in core/contamination.js.
// Returns its stop UV and its margin (at least -1), or DISK_MISS.
#[allow(clippy::too_many_arguments)]
pub fn disk_ray(lens: &Lens, n: &[f64], px: f64, py: f64, t: f64, z: f64, surface: usize, start: usize) -> [f64; 3] {
    let m = hypot2(t, 1.0);
    let mut d = [t / m, 0.0, 1.0 / m];
    let z = lens.surfaces[surface].vz() + z;
    let mut pos = [px - d[0], py - d[1], z - d[2]];
    let mut stop: Option<[f64; 2]> = None;
    let mut margin = 1.0f64;
    for (k, s) in lens.surfaces.iter().enumerate().skip(start) {
        let tt = intersect_surface(s, &pos, &d);
        if !(tt >= 0.0) {
            return DISK_MISS;
        }
        pos = [pos[0] + tt * d[0], pos[1] + tt * d[1], pos[2] + tt * d[2]];
        if s.kind == SurfaceType::Stop {
            if stop.is_none() {
                stop = Some([pos[0] / s.semi_diameter, pos[1] / s.semi_diameter]);
            }
            if n[k] == n[k + 1] {
                continue;
            }
        } else {
            margin = margin.min(1.0 - hypot2(pos[0], pos[1]) / s.semi_diameter);
        }
        let normal = surface_normal(s, &pos);
        match refract(&d, &normal, n[k], n[k + 1]) {
            Some(o) => d = normalize(&o),
            None => return DISK_MISS,
        }
    }
    match stop {
        Some([u, v]) => [u, v, margin.max(-1.0)],
        None => DISK_MISS,
    }
}

// The sag of lens surface `surface` relative to its vertex at (x, y), sagAt in core/contamination.js.
pub fn surface_sag(rig: &Rig, surface: usize, x: f64, y: f64) -> f64 {
    let s = &rig.lens.surfaces[surface];
    let z = surface_sag_z(s, x, y) - s.vz();
    if z.is_finite() {
        z
    } else {
        0.0
    }
}

// The sag of the first surface relative to its vertex at (x, y).
pub fn front_sag(rig: &Rig, x: f64, y: f64) -> f64 {
    surface_sag(rig, 0, x, y)
}

// Points per side of the grid over a surface's clear aperture on which disk_plane takes the least and the largest sag, DISK_SAG_NODES in core/contamination.js.
pub const DISK_SAG_NODES: usize = 33;

// The plane of the pass table of lens surface `surface` and the half width of its grid, diskPlane in core/contamination.js: z, the least sag of the surface over its clear aperture or 0, and sd + (largest sag - z) tauMax, which every ray of a particle on the surface crosses within.
pub fn disk_plane_of(rig: &Rig, surface: usize, tau_max: f64) -> (f64, f64) {
    let sd = rig.lens.surfaces[surface].semi_diameter;
    let k = DISK_SAG_NODES;
    let (mut lo, mut hi) = (0.0f64, 0.0f64);
    for j in 0..k {
        for i in 0..k {
            let (x, y) = (sd * (2.0 * i as f64 / (k - 1) as f64 - 1.0), sd * (2.0 * j as f64 / (k - 1) as f64 - 1.0));
            if hypot2(x, y) <= sd {
                let z = surface_sag(rig, surface, x, y);
                lo = lo.min(z);
                hi = hi.max(z);
            }
        }
    }
    (lo, sd + (hi - lo) * tau_max)
}

// The plane of the front element's pass table and the half width of its grid (disk_plane_of the first surface).
pub fn disk_plane(rig: &Rig, tau_max: f64) -> (f64, f64) {
    disk_plane_of(rig, 0, tau_max)
}

// Fills the nodes of a pass table whose ray was not traced (DISK_MISS), layer by layer, fillDiskTable in core/contamination.js.
// A missed node next to traced ones takes the stop UV its neighbors continue to, the mean over the four grid directions of 2 a - b for the two traced nodes a and b in a row (of a alone when no direction has two), and the margin -1; the nodes filled in one pass count as traced in the next, until none is left.
// The table is read between its nodes, so a missed node's value reaches the particles beside it: with the stop UV continued, the change of stop UV over the element stays that of the traced rays up to the last of them.
pub fn fill_disk_table(data: &mut [f32], nodes: usize) {
    let n = nodes;
    let miss = DISK_MISS.map(|v| v as f32);
    let steps: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
    for layer in data.chunks_mut(n * n * 4) {
        let mut traced: Vec<bool> = layer.chunks(4).map(|p| !(p[0] == miss[0] && p[1] == miss[1] && p[2] == miss[2])).collect();
        let mut left = traced.iter().filter(|&&t| !t).count();
        if left == n * n {
            continue;
        }
        while left > 0 {
            let mut add: Vec<(usize, f64, f64)> = vec![];
            for y in 0..n {
                for x in 0..n {
                    if traced[y * n + x] {
                        continue;
                    }
                    let (mut lu, mut lv, mut nl) = (0.0f64, 0.0f64, 0usize);
                    let (mut cu, mut cv, mut nc) = (0.0f64, 0.0f64, 0usize);
                    for (dx, dy) in steps {
                        let (x1, y1) = (x as isize + dx, y as isize + dy);
                        if x1 < 0 || x1 >= n as isize || y1 < 0 || y1 >= n as isize || !traced[y1 as usize * n + x1 as usize] {
                            continue;
                        }
                        let a = (y1 as usize * n + x1 as usize) * 4;
                        let (x2, y2) = (x as isize + 2 * dx, y as isize + 2 * dy);
                        if x2 >= 0 && x2 < n as isize && y2 >= 0 && y2 < n as isize && traced[y2 as usize * n + x2 as usize] {
                            let b = (y2 as usize * n + x2 as usize) * 4;
                            lu += 2.0 * layer[a] as f64 - layer[b] as f64;
                            lv += 2.0 * layer[a + 1] as f64 - layer[b + 1] as f64;
                            nl += 1;
                        } else {
                            cu += layer[a] as f64;
                            cv += layer[a + 1] as f64;
                            nc += 1;
                        }
                    }
                    if nl > 0 {
                        add.push((y * n + x, lu / nl as f64, lv / nl as f64));
                    } else if nc > 0 {
                        add.push((y * n + x, cu / nc as f64, cv / nc as f64));
                    }
                }
            }
            if add.is_empty() {
                break;
            }
            for (i, u, v) in add {
                layer[i * 4] = u as f32;
                layer[i * 4 + 1] = v as f32;
                layer[i * 4 + 2] = -1.0;
                traced[i] = true;
                left -= 1;
            }
        }
    }
}

// The table of `start`, `surface`, plane z, mapping a and b, grid half width sd, and largest field tangent tau_max, traced per channel, its missed nodes filled (fill_disk_table).
#[allow(clippy::too_many_arguments)]
fn trace_table(rig: &Rig, surface: usize, start: usize, z: f64, sd: f64, tau_max: f64, a: f64, b: f64) -> Result<DiskTable, Error> {
    let lens = &rig.lens;
    let k = DISK_PUPIL_NODES;
    let nf = DISK_FIELD_NODES;
    let mut data = vec![0f32; DISK_CHANNELS * nf * k * k * 4];
    for (c, &lambda) in disk_wavelengths(rig).iter().enumerate() {
        let n = medium_indices(lens, lambda)?;
        for i in 0..nf {
            let t = (tau_max * i as f64) / (nf - 1) as f64;
            for y in 0..k {
                let py = sd * (((y as f64 + 0.5) / k as f64) * 2.0 - 1.0);
                for x in 0..k {
                    let px = sd * (((x as f64 + 0.5) / k as f64) * 2.0 - 1.0);
                    let r = disk_ray(lens, &n, px, py, t, z, surface, start);
                    let o = (((c * nf + i) * k + y) * k + x) * 4;
                    data[o] = r[0] as f32;
                    data[o + 1] = r[1] as f32;
                    data[o + 2] = r[2] as f32;
                }
            }
        }
    }
    fill_disk_table(&mut data, k);
    Ok(DiskTable { tau_max, sd, z, surface, start, a, b, nodes: k, channels: DISK_CHANNELS, data })
}

// The pass table of a normalized rig's front element out to the sensor corner, diskTable in core/contamination.js.
pub fn disk_table(rig: &Rig, efl: f64) -> Result<DiskTable, Error> {
    let tau_max = hypot2(rig.sensor.width, rig.sensor.height) / 2.0 / efl;
    let (z, sd) = disk_plane(rig, tau_max);
    trace_table(rig, 0, 0, z, sd, tau_max, 0.0, efl)
}

// The first surface the light of dust on lens surface j crosses, innerStart in core/contamination.js: the dust lies on the surface's air side, so j + 1 when air follows it and j when air comes before it.
// None for a surface at or after the stop, the first surface, or one with glass on both sides.
pub fn inner_start(rig: &Rig, j: usize) -> Option<usize> {
    let lens = &rig.lens;
    let stop = lens.surfaces.iter().position(|s| s.kind == SurfaceType::Stop)?;
    if j == 0 || j >= stop {
        return None;
    }
    let n = medium_indices(lens, AUTO_FOCUS_LAMBDA_NM).ok()?;
    let air = |k: usize| (n[k] - 1.0).abs() < 1e-9;
    if air(j + 1) {
        Some(j + 1)
    } else if air(j) {
        Some(j)
    } else {
        None
    }
}

// The paraxial mapping of the surfaces from `start` on, from the plane at z of surface `surface` to the sensor, rayMatrix in core/contamination.js: [a, b] with landing height a y + b tau, from two rays near the axis, one parallel at height DISK_MAP_HEIGHT times the surface's semi diameter and one from the axis at tangent DISK_STOP_ANGLE.
pub fn ray_matrix(rig: &Rig, surface: usize, start: usize, z: f64) -> Option<[f64; 2]> {
    let lens = &rig.lens;
    let n = medium_indices(lens, AUTO_FOCUS_LAMBDA_NM).ok()?;
    let z0 = lens.surfaces[surface].vz() + z;
    let land = |y: f64, t: f64| -> Option<f64> {
        let mut pos = [y, 0.0, z0];
        let mut d = normalize(&[t, 0.0, 1.0]);
        for (k, s) in lens.surfaces.iter().enumerate().skip(start) {
            let tt = intersect_surface(s, &pos, &d);
            if !(tt >= 0.0) {
                return None;
            }
            pos = [pos[0] + tt * d[0], pos[1] + tt * d[1], pos[2] + tt * d[2]];
            if s.kind == SurfaceType::Stop && n[k] == n[k + 1] {
                continue;
            }
            d = normalize(&refract(&d, &surface_normal(s, &pos), n[k], n[k + 1])?);
        }
        if !(d[2] > 0.0) {
            return None;
        }
        Some(pos[0] + (rig.sensor.z.mm() - pos[2]) / d[2] * d[0])
    };
    let y = DISK_MAP_HEIGHT * lens.surfaces[surface].semi_diameter;
    Some([land(y, 0.0)? / y, land(0.0, DISK_STOP_ANGLE)? / DISK_STOP_ANGLE])
}

// Height of the parallel ray of ray_matrix as a share of the surface's semi diameter, DISK_MAP_HEIGHT in core/contamination.js.
pub const DISK_MAP_HEIGHT: f64 = 1e-3;

// The pass table of dust on inner lens surface j, innerTable in core/contamination.js, or None when the surface carries none (inner_start) or its rays do not reach the sensor.
// Its largest field tangent is that of the sensor corner from the surface's rim: (half diagonal + |a| sd) / b.
pub fn inner_table(rig: &Rig, j: usize) -> Result<Option<DiskTable>, Error> {
    let Some(start) = inner_start(rig, j) else { return Ok(None) };
    let (z, _) = disk_plane_of(rig, j, 0.0);
    let Some([a, b]) = ray_matrix(rig, j, start, z) else { return Ok(None) };
    if !(b.abs() > 0.0) {
        return Ok(None);
    }
    let sd_j = rig.lens.surfaces[j].semi_diameter;
    let tau_max = (hypot2(rig.sensor.width, rig.sensor.height) / 2.0 + a.abs() * sd_j) / b.abs();
    let (z, sd) = disk_plane_of(rig, j, tau_max);
    Ok(Some(trace_table(rig, j, start, z, sd, tau_max, a, b)?))
}

// The field nodes of a table per channel.
pub fn field_nodes(table: &DiskTable) -> usize {
    table.data.len() / (table.nodes * table.nodes * 4 * table.channels.max(1))
}

// The table's (u, v, margin) at front element point (px, py) in the frame where the field points along +x, at layer `layer` (channel times the field nodes plus the field node), bilinear in the point as the sampler of fsDisks reads it, diskTablePoint in core/contamination.js.
pub fn disk_table_point(table: &DiskTable, px: f64, py: f64, layer: usize) -> [f64; 3] {
    let k = table.nodes;
    let fx = ((px / table.sd + 1.0) * 0.5 * k as f64 - 0.5).clamp(0.0, (k - 1) as f64);
    let fy = ((py / table.sd + 1.0) * 0.5 * k as f64 - 0.5).clamp(0.0, (k - 1) as f64);
    let (x0, y0) = ((fx.floor() as usize).min(k - 2), (fy.floor() as usize).min(k - 2));
    let (ax, ay) = (fx - x0 as f64, fy - y0 as f64);
    let at = |x: usize, y: usize, c: usize| table.data[((layer * k + y) * k + x) * 4 + c] as f64;
    let mut out = [0.0; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let a = at(x0, y0, c) * (1.0 - ax) + at(x0 + 1, y0, c) * ax;
        let b = at(x0, y0 + 1, c) * (1.0 - ax) + at(x0 + 1, y0 + 1, c) * ax;
        *o = a * (1.0 - ay) + b * ay;
    }
    out
}

// The table's (u, v, margin) of channel c at front element point (px, py) in the frame where the field points along +x, at the two field nodes about field tangent t, bilinear in the point, as the sampler of fsDisks reads it, diskTableAt in core/contamination.js.
pub fn disk_table_at(table: &DiskTable, px: f64, py: f64, t: f64, c: usize) -> [[f64; 3]; 2] {
    let i0 = c * field_nodes(table) + field_node(table, t).0;
    [disk_table_point(table, px, py, i0), disk_table_point(table, px, py, i0 + 1)]
}

// The lower field node about field tangent t and the weight of the upper one.
fn field_node(table: &DiskTable, t: f64) -> (usize, f64) {
    let nf = field_nodes(table);
    let ft = ((t / table.tau_max) * (nf - 1) as f64).clamp(0.0, (nf - 1) as f64);
    let i0 = (ft.floor() as usize).min(nf - 2);
    (i0, ft - i0 as f64)
}

// A particle as the disk pass draws it: its point in mm, its weights (its area in mm^2 for a drop and its area times dust.diffuse for a speck), its radius in mm, its height h in mm in front of its table's plane (DiskTable), the cone class of its drop weight (0 for the front element, 1 for the pane), and its table (0 for the front element and the pane, 1 for the inner surface).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiskParticle {
    pub x: f64,
    pub y: f64,
    pub drop: f64,
    pub dust: f64,
    pub radius: f64,
    pub h: f64,
    pub class: usize,
    pub table: usize,
    // The number of particles gathered in this one, 1 for a particle drawn by itself.
    pub count: f64,
}

// Floats per pass table in the table list of the disk pass: a, b, sd, tau_max, first layer, and three zeros.
pub const DISK_TABLE_FLOATS: usize = 8;

// Cone classes of the disk pass: the front element's drops and the pane's.
pub const DISK_CONE_CLASSES: usize = 2;

// Floats per particle in the particle table of the disk pass: x, y, drop weight, dust weight, radius, h, cone class, table, the number of particles gathered, and three zeros.
pub const DISK_PARTICLE_FLOATS: usize = 12;

// The particles of one surface for the disk pass, diskParticles in core/contamination.js: the `kept` of largest weight one by one, and the others gathered per cell of a DISK_CELLS grid over [-extent, extent]^2 at their weighted centroid, with the weighted mean of h, the weighted root mean square of their radii, and the number gathered; every particle of `all` carries the same cone class and table.
// Particles without weight are left out.
pub fn disk_particles(all: &[DiskParticle], extent: f64, kept: usize) -> Vec<DiskParticle> {
    let mut list: Vec<DiskParticle> = all.iter().copied().filter(|p| p.drop + p.dust > 0.0).collect();
    list.sort_by(|a, b| (b.drop + b.dust).total_cmp(&(a.drop + a.dust)));
    if list.len() <= kept {
        return list;
    }
    let (class, table) = (list[0].class, list[0].table);
    let rest = list.split_off(kept);
    let g = DISK_CELLS;
    let mut cells = vec![[0.0f64; 8]; g * g];
    for p in rest {
        let cx = (((p.x / extent + 1.0) * 0.5 * g as f64).floor().max(0.0) as usize).min(g - 1);
        let cy = (((p.y / extent + 1.0) * 0.5 * g as f64).floor().max(0.0) as usize).min(g - 1);
        let c = &mut cells[cy * g + cx];
        let w = p.drop + p.dust;
        c[0] += w * p.x;
        c[1] += w * p.y;
        c[2] += w;
        c[3] += p.drop;
        c[4] += p.dust;
        c[5] += w * p.radius * p.radius;
        c[6] += w * p.h;
        c[7] += p.count;
    }
    for c in cells {
        if c[2] > 0.0 {
            list.push(DiskParticle { x: c[0] / c[2], y: c[1] / c[2], drop: c[3], dust: c[4], radius: (c[5] / c[2]).sqrt(), h: c[6] / c[2], class, table, count: c[7] });
        }
    }
    list
}

// The iris edge radius at polar angle phi of stop UV, at most the stop rim 1.
pub fn iris_rim(iris: &Iris, scale: f64, phi: f64) -> f64 {
    lensed_core::iris_edge_radius(iris, scale, phi).min(1.0)
}

// The gradient over stop UV of the iris pass value edge - rho at stop point (u, v) and the curvature taken for the edge, irisEdgeNormal in core/contamination.js: [du, dv, curvature].
// On a blade of the polygon edge the gradient of p - rho is minus the blade's normal over cos(rel), with p = scale cos(pi / blades) / cos(rel) and rel the angle from the blade's middle; the edge with roundness k, r = (1 - k) p + k scale, mixes it with minus the radial direction, the gradient of the round part.
// Taken at every point from the blade the point's angle falls on, it equals the gradient on the edge and stays bounded inside, where the gradient of the polar form grows without limit toward the center.
// For a round iris and where the stop rim bounds the edge it is minus the radial direction.
// The edge is taken as the arc about the stop center through it, of curvature 1 / r: exact for a round iris, and for a polygon it keeps the area a particle as large as the opening sees, where the nearest blade alone would not.
pub fn iris_edge_normal(iris: &Iris, scale: f64, u: f64, v: f64) -> [f64; 3] {
    let rho = hypot2(u, v);
    let phi = v.atan2(u);
    let kappa = 1.0 / iris_rim(iris, scale, phi);
    if rho <= 1e-9 {
        return [0.0, 0.0, kappa];
    }
    let radial = [-u / rho, -v / rho];
    if iris.blades < 3 || lensed_core::iris_edge_radius(iris, scale, phi) >= 1.0 {
        return [radial[0], radial[1], kappa];
    }
    let n = iris.blades as f64;
    let sector = 2.0 * PI / n;
    let a = phi - iris.rotation;
    let rel = a - sector * (a / sector).floor() - 0.5 * sector;
    let mid = phi - rel;
    let round = iris.roundness.clamp(0.0, 1.0);
    let blade = [-mid.cos() / rel.cos(), -mid.sin() / rel.cos()];
    [(1.0 - round) * blade[0] + round * radial[0], (1.0 - round) * blade[1] + round * radial[1], kappa]
}

// The share of a uniform disc of radius 1 on the inside of a line at signed distance x from its center, discShare in core/contamination.js.
pub fn disc_share(x: f64) -> f64 {
    if x >= 1.0 {
        return 1.0;
    }
    if x <= -1.0 {
        return 0.0;
    }
    0.5 + (x.asin() + x * (1.0 - x * x).sqrt()) / PI
}

// Edges whose radius of curvature exceeds the particle's radius by this factor are taken as straight across it, STRAIGHT_EDGE in core/contamination.js.
pub const STRAIGHT_EDGE: f64 = 50.0;

// The share of a disc of radius b inside a circle of radius big_r whose center lies at distance d from the disc's center, circleShare in core/contamination.js: the area of the two circles' lens over the disc's area.
pub fn circle_share(big_r: f64, b: f64, d: f64) -> f64 {
    if d >= big_r + b {
        return 0.0;
    }
    if d <= (big_r - b).abs() {
        return if big_r >= b { 1.0 } else { (big_r * big_r) / (b * b) };
    }
    let ca = ((d * d + big_r * big_r - b * b) / (2.0 * d * big_r)).clamp(-1.0, 1.0);
    let cb = ((d * d + b * b - big_r * big_r) / (2.0 * d * b)).clamp(-1.0, 1.0);
    let k = ((-d + big_r + b) * (d + big_r - b) * (d - big_r + b) * (d + big_r + b)).max(0.0);
    ((big_r * big_r * ca.acos() + b * b * cb.acos() - 0.5 * k.sqrt()) / (PI * b * b)).clamp(0.0, 1.0)
}

// The pass of an edge for a particle disc of radius `radius` mm, edgePass in core/contamination.js.
// `value` is the signed distance to the edge (inside when positive) in the edge's own units, `grad` its change per mm over the element, `kappa` the edge's curvature in those units, and `w` the change of the value across one pixel.
// The pixel's box is folded into the disc as one disc of the same second moment; the edge is a circle of radius 1 / (kappa grad) mm about the particle, so the pass is the share of the disc inside it.
pub fn edge_pass(value: f64, grad: f64, kappa: f64, radius: f64, w: f64) -> f64 {
    if !(grad > 0.0) {
        let r = w / 3f64.sqrt();
        return if r > 0.0 {
            disc_share(value / r)
        } else if value >= 0.0 {
            1.0
        } else {
            0.0
        };
    }
    let d = value / grad;
    let wp = w / grad;
    let b = (radius * radius + wp * wp / 3.0).sqrt();
    if !(b > 0.0) {
        return if d >= 0.0 { 1.0 } else { 0.0 };
    }
    let big_r = if kappa > 0.0 { 1.0 / (kappa * grad) } else { f64::INFINITY };
    if b * STRAIGHT_EDGE < big_r {
        return disc_share(d / b);
    }
    circle_share(big_r, b, big_r - d)
}

// What a source contributes to the disks: its center on the sensor in mm, the width in mm of the blur of its cone's edge, and its irradiance on the front element per channel times the weights of the layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiskSource {
    pub x: f64,
    pub y: f64,
    pub edge: f64,
    pub color: [f64; 3],
}

// The sum over a source list of their cones at sensor point (x, y), dropsLightAt in core/contamination.js: each source's cone at the deviation atan(|x - center| / efl), its edge blurred over its edge width.
pub fn drops_light_at(cone: &Cone, sources: &[DiskSource], efl: f64, x: f64, y: f64) -> [f64; 3] {
    let mut out = [0.0; 3];
    for s in sources {
        let r = hypot2(x - s.x, y - s.y);
        let a = cone_edge_at(cone, (r / efl).atan(), s.edge / efl);
        for c in 0..3 {
            out[c] += s.color[c] * a;
        }
    }
    out
}

// The cone at deviation `delta` with its edge at `max` blurred by a box of angular width `w`, coneEdgeAt in core/contamination.js: the cone's value, held at its last bin past the edge, times clamp((max - delta) / w + 0.5, 0, 1).
pub fn cone_edge_at(cone: &Cone, delta: f64, w: f64) -> f64 {
    if !(cone.max > 0.0) {
        return 0.0;
    }
    let k = if w > 0.0 {
        ((cone.max - delta) / w + 0.5).clamp(0.0, 1.0)
    } else if delta < cone.max {
        1.0
    } else {
        0.0
    };
    if k <= 0.0 {
        return 0.0;
    }
    let last = cone.max * (1.0 - 0.5 / cone.bins.len() as f64);
    cone_at(cone, delta.min(last)) * k
}

// What the disk pass of one pixel reads besides the sources: the pass tables (the front element's, then the inner surface's when it has dust), the particles, the iris, the focal length, and the pattern pixel size in mm.
pub struct DiskFrame<'a> {
    pub tables: &'a [DiskTable],
    pub particles: &'a [DiskParticle],
    pub iris: &'a Iris,
    pub scale: f64,
    pub efl: f64,
    pub pixel_mm: f64,
    // The stop's semi diameter and the B element of the ray matrix from the stop to the sensor in mm (disk_stop), and the channels' wavelengths in nm (disk_wavelengths), for the diffraction at the iris edge.
    pub stop: [f64; 2],
    pub lambdas: [f64; 3],
    // The sources, and how many of them, first in the list, are point sources whose light carries speckle.
    pub sources: &'a [DiskSource],
    pub points: usize,
}

// Wavelengths taken across a channel's band for the speckle of a speck's diffuse light, SPECKLE_BAND_SAMPLES in core/contamination.js.
pub const SPECKLE_BAND_SAMPLES: usize = 4;

// A 32 bit hash of a 32 bit integer, pcgHash in core/contamination.js (the PCG output function of O'Neill 2014 as a hash).
pub fn pcg_hash(v: u32) -> u32 {
    let s = v.wrapping_mul(747796405).wrapping_add(2891336453);
    let w = ((s >> ((s >> 28) + 4)) ^ s).wrapping_mul(277803737);
    (w >> 22) ^ w
}

// The complex amplitude of lattice node (ix, iy) of the speckle field of seed `seed`, speckleNode in core/contamination.js: circular Gaussian with mean square 1, from two hashes of the node.
pub fn speckle_node(ix: i32, iy: i32, seed: u32) -> [f64; 2] {
    let h1 = pcg_hash((ix as u32).wrapping_add(pcg_hash((iy as u32).wrapping_add(pcg_hash(seed)))));
    let h2 = pcg_hash(h1);
    let mag = (-(((h1 >> 8) as f64 + 0.5) / 16777216.0).ln()).sqrt();
    let phase = 2.0 * PI * (h2 >> 8) as f64 / 16777216.0;
    [mag * phase.cos(), mag * phase.sin()]
}

// The intensity at (kx, ky), in grains, of the speckle field of seed `seed`, speckleAt in core/contamination.js: mean 1 with the negative exponential statistics of fully developed speckle (Goodman 1976, J. Opt. Soc. Am. 66, 1145).
// The amplitude is linear between the four lattice nodes about the point, and the intensity is its square over the sum of the squared weights.
pub fn speckle_at(kx: f64, ky: f64, seed: u32) -> f64 {
    let (ix, iy) = (kx.floor(), ky.floor());
    let (fx, fy) = (kx - ix, ky - iy);
    let ws = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
    let (mut re, mut im, mut norm) = (0.0, 0.0, 0.0);
    for (k, w) in ws.iter().enumerate() {
        let a = speckle_node(ix as i32 + (k & 1) as i32, iy as i32 + (k >> 1) as i32, seed);
        re += w * a[0];
        im += w * a[1];
        norm += w * w;
    }
    (re * re + im * im) / norm
}

// The speckle of a speck's diffuse light in channel ch, less its mean, speckleTerm in core/contamination.js.
// A speck of radius `radius` mm lit by a point source sends on a speckle field whose grain is lambda / (2 radius) radians, taken to scale with the wavelength about the source's direction; (qx, qy) is the direction tangent from the source's image to the pixel and w the angular width of the box the source and the pixel blur the field over.
// The lattice cell is sqrt(grain^2 + w^2), the contrast grain over cell at the channel's wavelength, and the channel's band, the spacing of the channels' wavelengths, is sampled at SPECKLE_BAND_SAMPLES wavelengths.
#[allow(clippy::too_many_arguments)]
pub fn speckle_term(radius: f64, seed: u32, qx: f64, qy: f64, w: f64, lambdas: &[f64; 3], ch: usize) -> f64 {
    if !(radius > 0.0) {
        return 0.0;
    }
    let band = (lambdas[0] - lambdas[2]).abs() / 2.0;
    let n = SPECKLE_BAND_SAMPLES;
    let mut sum = 0.0;
    for j in 0..n {
        let lambda = lambdas[ch] + band * ((j as f64 + 0.5) / n as f64 - 0.5);
        let cell = hypot2(lambda * 1e-6 / (2.0 * radius), w);
        sum += speckle_at(qx / cell, qy / cell, seed);
    }
    let grain = lambdas[ch] * 1e-6 / (2.0 * radius);
    grain / hypot2(grain, w) * (sum / n as f64 - 1.0)
}

// Angle in radians of the ray from the stop's center with which disk_stop measures the B element, DISK_STOP_ANGLE in core/contamination.js.
pub const DISK_STOP_ANGLE: f64 = 1e-4;

// The semi diameter of a normalized rig's stop and the B element of the paraxial ray matrix from the stop to the sensor, in mm, diskStop in core/contamination.js: the height on the sensor per radian of a ray leaving the stop's center, traced at a small angle through the surfaces after the stop at the auto focus wavelength.
// [0, 0] without a stop or when the ray does not reach the sensor.
pub fn disk_stop(rig: &Rig) -> [f64; 2] {
    let lens = &rig.lens;
    let Some(k0) = lens.surfaces.iter().position(|s| s.kind == SurfaceType::Stop) else { return [0.0, 0.0] };
    let Ok(n) = medium_indices(lens, AUTO_FOCUS_LAMBDA_NM) else { return [0.0, 0.0] };
    let mut pos = [0.0, 0.0, lens.surfaces[k0].vz()];
    let mut d = normalize(&[DISK_STOP_ANGLE, 0.0, 1.0]);
    for (k, s) in lens.surfaces.iter().enumerate().skip(k0 + 1) {
        let t = intersect_surface(s, &pos, &d);
        if !(t >= 0.0) {
            return [0.0, 0.0];
        }
        pos = [pos[0] + t * d[0], pos[1] + t * d[1], pos[2] + t * d[2]];
        match refract(&d, &surface_normal(s, &pos), n[k], n[k + 1]) {
            Some(o) => d = normalize(&o),
            None => return [0.0, 0.0],
        }
    }
    if !(d[2] > 0.0) {
        return [0.0, 0.0];
    }
    let x = pos[0] + (rig.sensor.z.mm() - pos[2]) / d[2] * d[0];
    [lens.surfaces[k0].semi_diameter, (x / DISK_STOP_ANGLE).abs()]
}

// The width across the iris edge, in stop UV, of the diffraction at the edge, irisDiffraction in core/contamination.js.
// The light of a particle leaves the lens nearly parallel, so the iris casts its shadow on the sensor in the near field: a knife edge lit by a wave that the optics after the stop carry to the sensor with magnification M rises over about sqrt(M lambda B) mm there, B the element of the ray matrix from the stop to the sensor (Born and Wolf, section 8.7, for free space B is the distance; Collins 1970, J. Opt. Soc. Am. 60, 1168, through a paraxial system).
// M is the change of sensor position per mm over the stop, pixel / (ws stop), with ws the change of stop UV across one pixel, so the width in stop UV is sqrt(lambda B ws / (pixel stop)).
pub fn iris_diffraction(stop: [f64; 2], lambda_nm: f64, ws: f64, pixel_mm: f64) -> f64 {
    if !(stop[0] > 0.0 && stop[1] > 0.0 && ws > 0.0 && pixel_mm > 0.0) {
        return 0.0;
    }
    (lambda_nm * 1e-6 * stop[1] * ws / (pixel_mm * stop[0])).sqrt()
}

// The summed weights per color channel of the particles whose rays toward sensor point (x, y) pass the iris and every rim, diskGlowAt in core/contamination.js: the drop weights per cone class and the dust weights.
// The inner surface's dust weights carry their own angular factor (1 + tau^2)^-2 / (pi b^2): the Lambertian lobe cos / pi and the solid angle per mm^2 of sensor of their direction, which differ per particle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiskGlow {
    pub drops: [[f64; 3]; DISK_CONE_CLASSES],
    pub dust: [f64; 3],
    pub inner: [f64; 3],
    // The dust and inner weights times the speckle of every point source's light: speckle_term times the source's color, summed over the point sources.
    pub dust_speckle: [f64; 3],
    pub inner_speckle: [f64; 3],
}

// The summed weights of the particles whose rays toward sensor point (x, y) pass the iris and every rim (DiskGlow), as fsDisks computes them.
// Each particle takes the direction tangent tau = (x - a P) / b of its table toward the pixel (x / efl on the front table) and is turned into the frame where tau points along +x and moved by h (|tau|, 0) to where its ray crosses the table's plane, its stop UV read from each channel's table and turned back.
// A particle is a disc of its radius on the element, and its pass is the share of the disc whose rays pass: the iris edge and the rim margin, each taken as a circle of its curvature across the disc, cut the disc (edge_pass).
// The disc's extent across an edge comes from the change of stop UV and margin over the element (one table cell toward the center, on the green channel, linear between the two field nodes about the pixel), and the pixel's own extent from their change across one pixel along the field (the two field nodes about the pixel); the iris edge adds its diffraction (iris_diffraction).
pub fn disk_glow_at(f: &DiskFrame, x: f64, y: f64) -> DiskGlow {
    let mut out = DiskGlow { drops: [[0.0; 3]; DISK_CONE_CLASSES], dust: [0.0; 3], inner: [0.0; 3], dust_speckle: [0.0; 3], inner_speckle: [0.0; 3] };
    let points = f.points.min(f.sources.len());
    for (index, p) in f.particles.iter().enumerate() {
        let tb = &f.tables[p.table.min(f.tables.len() - 1)];
        // The direction tangent from the particle toward the pixel, (x - a P) / b, and the frame where it points along +x.
        let (tx, ty) = ((x - tb.a * p.x) / tb.b, (y - tb.a * p.y) / tb.b);
        let t = hypot2(tx, ty);
        let (c, s) = if t > 0.0 { (tx / t, ty / t) } else { (1.0, 0.0) };
        let nf = field_nodes(tb);
        let channels = tb.channels.max(1);
        let (i0, w) = field_node(tb, t);
        let per_pixel = f.pixel_mm / (tb.b.abs() * (tb.tau_max / (nf - 1) as f64));
        let h = 2.0 * tb.sd / tb.nodes as f64;
        let green = (channels / 2) * nf + i0;
        // The particle's point turned into that frame, moved to where its ray crosses the table's plane.
        let px = c * p.x + s * p.y + p.h * t;
        let py = -s * p.x + c * p.y;
        // The change of (u, v, margin) per mm over the element, in the turned frame.
        let hx = if px > 0.0 { -h } else { h };
        let hy = if py > 0.0 { -h } else { h };
        // The green channel's table, linear between the two field nodes about the pixel, so the change is continuous across the field.
        let green_at = |x: f64, y: f64| {
            let (a, b) = (disk_table_point(tb, x, y, green), disk_table_point(tb, x, y, green + 1));
            [0, 1, 2].map(|k| a[k] * (1.0 - w) + b[k] * w)
        };
        let g0 = green_at(px, py);
        let gx = green_at(px + hx, py);
        let gy = green_at(px, py + hy);
        let d = |g: &[f64; 3], k: usize, step: f64| (g[k] - g0[k]) / step;
        let gm = hypot2(d(&gx, 2, hx), d(&gy, 2, hy));
        let lobe = if p.table > 0 { 1.0 / (PI * tb.b * tb.b * (1.0 + t * t).powi(2)) } else { 1.0 };
        for ch in 0..3 {
            let layer = ch.min(channels - 1) * nf + i0;
            let a = disk_table_point(tb, px, py, layer);
            let b = disk_table_point(tb, px, py, layer + 1);
            let m = a[2] * (1.0 - w) + b[2] * w;
            let wm = (b[2] - a[2]).abs() * per_pixel;
            // The rim is the circle of margin 0 about margin 1, of radius 1 in margin units.
            let pm = edge_pass(m, gm, 1.0, p.radius, wm);
            if pm <= 0.0 {
                continue;
            }
            let ur = a[0] * (1.0 - w) + b[0] * w;
            let vr = a[1] * (1.0 - w) + b[1] * w;
            let u = c * ur - s * vr;
            let v = s * ur + c * vr;
            let rho = hypot2(u, v);
            let edge = iris_rim(f.iris, f.scale, v.atan2(u));
            // The gradient of edge - rho over stop UV, and its change over the element.
            let [su, sv, kappa] = iris_edge_normal(f.iris, f.scale, u, v);
            let ds = |g: &[f64; 3], step: f64| {
                let (dur, dvr) = (d(g, 0, step), d(g, 1, step));
                su * (c * dur - s * dvr) + sv * (s * dur + c * dvr)
            };
            // The pixel's extent across the iris edge and the edge's diffraction, joined as independent widths.
            let ws = hypot2(b[0] - a[0], b[1] - a[1]) * per_pixel;
            let wd = iris_diffraction(f.stop, f.lambdas[ch], ws, f.pixel_mm);
            let pi = edge_pass(edge - rho, hypot2(ds(&gx, hx), ds(&gy, hy)), kappa, p.radius, hypot2(ws, wd));
            // The speckle of the dust's light: every point source's color times its speckle at the direction tangent from its image to the pixel, (x - center) / b; a cell of gathered specks, whose speckle averages out, carries none.
            let mut speckle = 0.0;
            if p.dust > 0.0 && pm * pi > 0.0 && !(p.count > 1.0) {
                for s in &f.sources[..points] {
                    speckle += s.color[ch] * speckle_term(p.radius, index as u32, (x - s.x) / tb.b, (y - s.y) / tb.b, s.edge / tb.b.abs(), &f.lambdas, ch);
                }
            }
            if p.table > 0 {
                out.inner[ch] += pm * pi * p.dust * lobe;
                out.inner_speckle[ch] += pm * pi * p.dust * lobe * speckle;
            } else {
                out.drops[p.class.min(DISK_CONE_CLASSES - 1)][ch] += pm * pi * p.drop;
                out.dust[ch] += pm * pi * p.dust;
                out.dust_speckle[ch] += pm * pi * p.dust * speckle;
            }
        }
    }
    out
}

// The solid angle per mm^2 of sensor of the direction a pixel at distance r mm from the axis takes, cos^3(theta) / efl^2 with tan(theta) = r / efl.
pub fn pixel_solid_angle(r: f64, efl: f64) -> f64 {
    let c = (r / efl).atan().cos();
    (c * c * c) / (efl * efl)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_cone_sends_on_at_most_the_light_on_the_drop_out_to_its_geometric_edge() {
        for (c, half) in [(20.0, 6.85), (40.0, 14.97), (60.0, 26.40)] {
            let cone = drop_cone(c, 1.52, false);
            assert!((cone.max.to_degrees() - half).abs() < 0.02, "contact {c}: half angle {}", cone.max.to_degrees());
            assert!(cone.share > 0.9 && cone.share <= 1.0, "contact {c}: share {}", cone.share);
            // The bins integrate to the share.
            let k = cone.bins.len();
            let sum: f64 =
                (0..k).map(|j| cone.bins[j] * 2.0 * PI * ((j as f64 / k as f64 * cone.max).cos() - ((j + 1) as f64 / k as f64 * cone.max).cos())).sum();
            assert!((sum - cone.share).abs() < 1e-9 * cone.share.max(1.0));
            let rear = drop_cone(c, 1.52, true);
            assert!(rear.share > 0.0 && rear.share <= 1.0);
        }
    }

    #[test]
    fn the_channels_of_the_disk_table_are_traced_at_red_green_and_blue_wavelengths() {
        let rig = Rig::from_value(&lensed_core::rig::default_rig_value()).unwrap().normalize().unwrap();
        let l = disk_wavelengths(&rig);
        assert!(l[0] > l[1] && l[1] > l[2], "{l:?}");
        assert!(l[2] > 400.0 && l[0] < 700.0, "{l:?}");
    }

    #[test]
    fn the_speckle_matches_the_reference_and_keeps_the_mean() {
        // The same values are pinned in tests/contamination.test.js.
        assert_eq!(pcg_hash(1), 2831084092);
        assert_eq!(pcg_hash(0xffffffff), 3861530882);
        let node = speckle_node(-3, 5, 9);
        assert!((node[0] - 0.199652438851889).abs() < 1e-12 && (node[1] + 0.8689696229738993).abs() < 1e-12, "{node:?}");
        let n = 200000;
        let (mut sum, mut squares) = (0.0, 0.0);
        for i in 0..n {
            let v = speckle_at(i as f64 * 0.37, i as f64 * 0.11 + 3.3, 7);
            sum += v;
            squares += v * v;
        }
        let mean = sum / n as f64;
        assert!((mean - 1.0).abs() < 0.01, "mean {mean}");
        assert!((squares / n as f64 - mean * mean - 1.0).abs() < 0.03);
        // A speck without radius has no speckle.
        let lambdas = [610.0, 540.0, 465.0];
        assert!(speckle_term(0.1, 3, 0.004, 0.001, 0.0, &lambdas, 1).abs() > 0.0);
        assert_eq!(speckle_term(0.0, 3, 0.004, 0.001, 0.0, &lambdas, 1), 0.0);
    }

    #[test]
    fn missed_nodes_continue_the_stop_uv_of_the_traced_nodes_beside_them() {
        // The case of tests/contamination.test.js: layer 0 traced in the two left columns with u = x and v = 2 y, layer 1 missed everywhere.
        let n = 4;
        let mut data = vec![0f32; 2 * n * n * 4];
        for l in 0..2 {
            for y in 0..n {
                for x in 0..n {
                    let o = ((l * n + y) * n + x) * 4;
                    let p = if l == 0 && x < 2 { [x as f32, 2.0 * y as f32, 0.5] } else { [4.0, 4.0, -1.0] };
                    data[o..o + 3].copy_from_slice(&p);
                }
            }
        }
        fill_disk_table(&mut data, n);
        for y in 0..n {
            for x in 0..n {
                let o = (y * n + x) * 4;
                assert!((data[o] - x as f32).abs() < 1e-6 && (data[o + 1] - 2.0 * y as f32).abs() < 1e-6, "({x}, {y}): {:?}", &data[o..o + 3]);
                assert_eq!(data[o + 2], if x < 2 { 0.5 } else { -1.0 });
                assert_eq!(data[n * n * 4 + o..n * n * 4 + o + 3], [4.0, 4.0, -1.0]);
            }
        }
    }

    #[test]
    fn gathered_particles_keep_their_weights() {
        let mut rand = crate::stages::contamination::mulberry32(7);
        let all: Vec<DiskParticle> = (0..3000)
            .map(|_| DiskParticle {
                x: 20.0 * rand.draw() - 10.0,
                y: 20.0 * rand.draw() - 10.0,
                drop: rand.draw(),
                dust: 0.5 * rand.draw(),
                radius: 0.5 * rand.draw(),
                h: rand.draw() - 0.5,
                class: 0,
                table: 0,
                count: 1.0,
            })
            .collect();
        let kept = disk_particles(&all, 12.0, DISK_KEPT);
        assert!(kept.len() <= DISK_KEPT + DISK_CELLS * DISK_CELLS);
        // Every particle is counted once.
        assert_eq!(kept.iter().map(|p| p.count).sum::<f64>(), all.len() as f64);
        let sum = |l: &[DiskParticle], f: &dyn Fn(&DiskParticle) -> f64| l.iter().map(f).sum::<f64>();
        let want = sum(&all, &|p| p.drop + p.dust);
        assert!((sum(&kept, &|p| p.drop + p.dust) / want - 1.0).abs() < 1e-9);
        // A cell sits at the weighted mean height of its particles.
        let wh = sum(&all, &|p| (p.drop + p.dust) * p.h);
        assert!((sum(&kept, &|p| (p.drop + p.dust) * p.h) - wh).abs() < 1e-9 * want);
    }
}
