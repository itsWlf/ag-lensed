// CPU reference of the depth of field stage (docs/schema/depthoffield.md): every plate pixel with light traced through its own pupil grid at every wavelength, with a visibility walk through the plate per ray, deposited bilinearly where it lands.
// It is the exact splat of full mode for every pixel, the model the GPU's interpolated kernels and gather approximate (engine/lensed-gpu/tests/dof_parity.rs compares them).
// Each ray carries its pupil cell's area times cos(theta_c) cos^3(theta_r) and the channel weights of its wavelength; the frame is normalized by an on axis point traced the same way at the focus distance, times the output area of one plate pixel's in focus image at the frame center.
// kernel_extent and extent_table are the CPU form of full mode's kernel extent table (exactExtent in kernels/dof.wgsl), from which the stage decides which bright pixels it traces one by one.
// flat_field is the CPU form of the flat field of depthOfField.compensateVignetting (DofFlatField), which reference_frame applies when the section sets it, and flat_illumination traces the illumination it interpolates at any point.

use lensed_core::iris::polygon_edge_radius;
use lensed_core::trace::{encounter_sequence, medium_indices, trace_apertures, trace_sequence, Encounter};
use lensed_core::Rig;

use crate::scene::DepthOfField;
use crate::stages::depth_of_field::{dof_extent_nodes, dof_flat_points, dof_flat_points_at, DofExtents, DofFlatField, DOF_EXTENT_PUPIL, DOF_FLAT_PUPIL, DOF_WINDOW_MIN_STEP, DOF_WINDOW_POINTS, DOF_WINDOW_SEED, DOF_WINDOW_STEPS, DOF_WINDOW_TOL};
use crate::Error;

// A layered plate as the reference reads it: premultiplied RGBA and inverse depth (1 / m, 0 at infinity, -1 empty) per layer, nearest first.
pub struct RefPlate<'a> {
    pub width: usize,
    pub height: usize,
    pub layers: usize,
    pub rgba: &'a [f32],
    pub inv_z: &'a [f32],
}

struct Ctx<'a> {
    rig: &'a Rig,
    s: &'a DepthOfField,
    p: &'a RefPlate<'a>,
    seq: Vec<Encounter>,
    media: Vec<Vec<f64>>,
    q_max: f64,
}

impl Ctx<'_> {
    // The ray from lens space point `src` (z in the lens frame) through entrance pupil plane point e, traced at traced wavelength w: where it lands in output pixels, or None where it fails, misses an aperture, or leaves the iris.
    fn land(&self, src: [f64; 3], e: [f64; 2], w: usize) -> Option<[f64; 2]> {
        land_px(self.rig, self.s, &self.media[w], &self.seq, src, e, w, [self.rig.sensor.cols, self.rig.sensor.rows])
    }

    // The transmission of the nearer plate content along the ray from the source at inverse depth q0 on layer li toward pupil point em (m) with slope tt, the walk of visibility in kernels/dof.wgsl.
    fn visibility(&self, em: [f64; 2], tt: [f64; 2], q0: f64, li: usize) -> f64 {
        let (s, p) = (self.s, self.p);
        let plane = p.width * p.height;
        let dz = s.anchor_dz / 1000.0;
        let ec = [em[0] - tt[0] * dz, em[1] - tt[1] * dz];
        let qs = q0 * 1.0001;
        let span = (s.fx * ec[0] * self.q_max).abs().max((s.fy * ec[1] * self.q_max).abs());
        let steps = (2.0 * span).ceil().max(1.0) as usize;
        let mut q_prev = qs;
        let mut transmit = 1.0;
        for k in 1..=steps {
            let q = qs + (self.q_max - qs) * k as f64 / steps as f64;
            if q <= q_prev {
                continue;
            }
            let u = s.cx + s.fx * (ec[0] * q - tt[0]);
            let v = s.cy - s.fy * (ec[1] * q - tt[1]);
            if u >= 0.0 && v >= 0.0 && u < p.width as f64 && v < p.height as f64 {
                let pp = v as usize * p.width + u as usize;
                for lo in 0..p.layers {
                    let sdep = p.inv_z[lo * plane + pp] as f64;
                    let own = lo == li && sdep < q0 * 1.05;
                    if !own && sdep >= 0.0 && q_prev < sdep && sdep <= q {
                        transmit *= 1.0 - (p.rgba[4 * (lo * plane + pp) + 3] as f64).clamp(0.0, 1.0);
                    }
                }
            }
            q_prev = q;
            if transmit < 1e-4 {
                return 0.0;
            }
        }
        transmit
    }

    // The light of the plate point (u, v) at inverse depth q on layer li (color rgb, or with walk false a unit color seen unblocked) through a `grid` by `grid` pupil grid at every wavelength, deposited into `out` (RGB at the output size); returns the deposited light per channel.
    #[allow(clippy::too_many_arguments)]
    fn splat(&self, u: f64, v: f64, q: f64, li: usize, rgb: [f64; 3], walk: bool, grid: usize, out: &mut [f64]) -> [f64; 3] {
        let s = self.s;
        let z = 1000.0 / q.max(1e-4);
        let src_xy = [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z];
        let dist = z + s.anchor_dz;
        let src = [src_xy[0], src_xy[1], s.entrance_pupil_z - dist];
        let cos_c = {
            let (a, b) = ((u - s.cx) / s.fx, (v - s.cy) / s.fy);
            1.0 / (1.0 + a * a + b * b).sqrt()
        };
        let dzm = s.anchor_dz / 1000.0;
        let flux = ((1.0 + dzm * s.focus_q) / (1.0 + dzm * q.max(0.0))).powi(2);
        let (ow, oh) = (self.rig.sensor.cols as usize, self.rig.sensor.rows as usize);
        let mut total = [0.0f64; 3];
        let traced = s.lambdas.len() - 1;
        for w in 0..traced {
            let win = pupil_window(self.rig, s, &self.media[w], src);
            let cell = (2.0 * win[2] / grid as f64) * (2.0 * win[3] / grid as f64) * flux;
            let wt = s.weights[w];
            for j in 0..grid {
                for i in 0..grid {
                    let e = grid_point(win, i, j, grid);
                    let tt = [(e[0] - src_xy[0]) / dist, (e[1] - src_xy[1]) / dist];
                    let Some(x) = self.land(src, e, w) else { continue };
                    let tr = if walk { self.visibility([e[0] / 1000.0, e[1] / 1000.0], tt, q, li) } else { 1.0 };
                    if tr <= 0.0 {
                        continue;
                    }
                    let base = cell * cos_c * (1.0 + tt[0] * tt[0] + tt[1] * tt[1]).powf(-1.5) * tr;
                    let l = [base * wt[0] * rgb[0], base * wt[1] * rgb[1], base * wt[2] * rgb[2]];
                    for c in 0..3 {
                        total[c] += l[c];
                    }
                    let (fx, fy) = (x[0] - 0.5, x[1] - 0.5);
                    let (x0, y0) = (fx.floor(), fy.floor());
                    let (ax, ay) = (fx - x0, fy - y0);
                    for (dx, dy, wgt) in [(0, 0, (1.0 - ax) * (1.0 - ay)), (1, 0, ax * (1.0 - ay)), (0, 1, (1.0 - ax) * ay), (1, 1, ax * ay)] {
                        let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
                        if px < 0 || py < 0 || px >= ow as i64 || py >= oh as i64 || out.is_empty() {
                            continue;
                        }
                        let o = (py as usize * ow + px as usize) * 3;
                        for c in 0..3 {
                            out[o + c] += wgt * l[c];
                        }
                    }
                }
            }
        }
        total
    }

    // Where the 550 nm chief ray from plate point (u, v) at infinity lands, in output pixels: the ray that crosses x = 0 at the x z section's entrance pupil and y = 0 at the y z section's.
    fn chief(&self, u: f64, v: f64) -> Option<[f64; 2]> {
        let s = self.s;
        let tt = [-(u - s.cx) / s.fx, (v - s.cy) / s.fy];
        let far = 1e7;
        let src = [-tt[0] * (far + (s.entrance_pupil_z_x - s.entrance_pupil_z)), -tt[1] * far, s.entrance_pupil_z - far];
        let w = s.wave_center as usize;
        let d = [tt[0] * far, tt[1] * far, far];
        let media = medium_indices(&self.rig.lens, s.lambdas[w]).ok()?;
        // Near the frame center the chief ray passes every aperture, so the clipping trace serves.
        let r = trace_sequence(&self.rig.lens, &src, &d, s.lambdas[w], &media, &self.seq, false);
        if !r.alive || r.dir[2] <= 0.0 {
            return None;
        }
        let t = (s.sensor_z - r.pos[2]) / r.dir[2];
        let (x, y) = (r.pos[0] + t * r.dir[0], r.pos[1] + t * r.dir[1]);
        let (ow, oh) = (self.rig.sensor.cols as f64, self.rig.sensor.rows as f64);
        Some([(0.5 - x / s.sensor_width_mm) * ow, (0.5 + y / s.sensor_height_mm) * oh])
    }
}

// The ray from lens space point `src` through entrance pupil plane point e, traced at traced wavelength w with its media: where it lands in pixels of an output of `out` pixels, or None where it fails, misses an aperture, or leaves the iris.
#[allow(clippy::too_many_arguments)]
fn land_px(rig: &Rig, s: &DepthOfField, media: &[f64], seq: &[Encounter], src: [f64; 3], e: [f64; 2], w: usize, out: [u32; 2]) -> Option<[f64; 2]> {
    let d = [e[0] - src[0], e[1] - src[1], s.entrance_pupil_z - src[2]];
    let r = trace_sequence(&rig.lens, &src, &d, s.lambdas[w], media, seq, false);
    if !r.alive {
        return None;
    }
    let st = r.stop_uv?;
    if st[0].hypot(st[1]) > polygon_edge_radius(s.iris_blades, s.iris_rotation, s.iris_roundness, s.iris_scale, st[1].atan2(st[0])) {
        return None;
    }
    if r.dir[2] <= 0.0 {
        return None;
    }
    let t = (s.sensor_z - r.pos[2]) / r.dir[2];
    let (x, y) = (r.pos[0] + t * r.dir[0], r.pos[1] + t * r.dir[1]);
    Some([(0.5 - x / s.sensor_width_mm) * out[0] as f64, (0.5 + y / s.sensor_height_mm) * out[1] as f64])
}

// The kernel radius in output pixels of the plate point (u, v) of a plate `plate` pixels wide and high at inverse depth q (1 / m; 10 km for 0), for an output of `out` pixels (exactExtent in kernels/dof.wgsl).
// A DOF_EXTENT_PUPIL by DOF_EXTENT_PUPIL grid over its pupil window at each traced wavelength (pupil_window), each ray that lands weighted by cos^3 of its slope and its wavelength's luminance.
// The radius is sqrt(2) times the weighted rms distance of the landings from the centroid of their own wavelength, so lateral color, which the kernels carry as an offset per wavelength, does not count.
pub fn kernel_extent(rig: &Rig, s: &DepthOfField, out: [u32; 2], u: f64, v: f64, q: f64) -> Result<f64, Error> {
    let lens = &rig.lens;
    let seq = encounter_sequence(lens, None)?;
    let traced = s.lambdas.len() - 1;
    let z = 1000.0 / q.max(1e-4);
    let sp = [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z, z + s.anchor_dz];
    let src = [sp[0], sp[1], s.entrance_pupil_z - sp[2]];
    let n = DOF_EXTENT_PUPIL;
    let all: Vec<Vec<f64>> = s.lambdas[..traced].iter().map(|&l| medium_indices(lens, l)).collect::<Result<_, _>>()?;
    // The weight and the weighted variance about each wavelength's own centroid, summed over the wavelengths.
    let (mut total, mut spread) = (0.0f64, 0.0f64);
    for w in 0..traced {
        let media = &all[w];
        let win = pupil_window(rig, s, media, src);
        let lum = (s.weights[w][0] * s.luma[0] + s.weights[w][1] * s.luma[1] + s.weights[w][2] * s.luma[2]).max(0.0);
        let mut m = [0.0f64; 4];
        for j in 0..n {
            for i in 0..n {
                let e = grid_point(win, i, j, n);
                let tt = [(e[0] - sp[0]) / sp[2], (e[1] - sp[1]) / sp[2]];
                let Some(p) = land_px(rig, s, media, &seq, src, e, w, out) else { continue };
                let wt = (1.0 + tt[0] * tt[0] + tt[1] * tt[1]).powf(-1.5) * lum;
                m = [m[0] + wt, m[1] + wt * p[0], m[2] + wt * p[1], m[3] + wt * (p[0] * p[0] + p[1] * p[1])];
            }
        }
        if m[0] > 0.0 {
            let c = [m[1] / m[0], m[2] / m[0]];
            total += m[0];
            spread += (m[3] - m[0] * (c[0] * c[0] + c[1] * c[1])).max(0.0);
        }
    }
    if total <= 0.0 {
        return Ok(0.0);
    }
    Ok((2.0 * spread / total).sqrt())
}

// The kernel extent table of `bands` depth bands from inverse depth q0 in steps of dq over the nodes of a plate of `plate` pixels, for an output of `out` pixels (the table kernels/dof.wgsl exactExtent fills).
pub fn extent_table(rig: &Rig, s: &DepthOfField, out: [u32; 2], plate: [u32; 2], q0: f64, dq: f64, bands: usize) -> Result<DofExtents, Error> {
    let nodes = dof_extent_nodes(plate[0], plate[1]);
    let [nx, ny] = [nodes[0] as usize, nodes[1] as usize];
    let mut radius = Vec::with_capacity(bands * nx * ny);
    for b in 0..bands {
        for j in 0..ny {
            for i in 0..nx {
                let (u, v) = (i as f64 / (nx - 1) as f64 * plate[0] as f64, j as f64 / (ny - 1) as f64 * plate[1] as f64);
                radius.push(kernel_extent(rig, s, out, u, v, q0 + b as f64 * dq)? as f32);
            }
        }
    }
    Ok(DofExtents { q0, dq, bands, nodes, radius })
}

// The reference frame of a packed section of a normalized rig: RGB at the sensor size, rows top first; `grid` rays per axis of each pixel's pupil grid, `threads` worker threads.
pub fn reference_frame(rig: &Rig, s: &DepthOfField, p: &RefPlate, grid: usize, threads: usize) -> Result<Vec<f32>, Error> {
    let lens = &rig.lens;
    let seq = encounter_sequence(lens, None)?;
    let traced = s.lambdas.len() - 1;
    let media: Vec<Vec<f64>> = s.lambdas[..traced].iter().map(|&l| medium_indices(lens, l)).collect::<Result<_, _>>()?;
    let q_max = p.inv_z.iter().fold(0.0f32, |m, &q| m.max(q)) as f64 * 1.001 + 1e-6;
    let ctx = Ctx { rig, s, p, seq, media, q_max };
    let (ow, oh) = (rig.sensor.cols as usize, rig.sensor.rows as usize);
    let plane = p.width * p.height;
    let sources: Vec<usize> = (0..plane * p.layers).filter(|&i| p.inv_z[i] >= 0.0 && p.rgba[4 * i..4 * i + 3].iter().any(|&c| c > 0.0)).collect();
    let chunk = sources.len().div_ceil(threads.max(1)).max(1);
    let parts: Vec<Vec<f64>> = std::thread::scope(|sc| {
        let handles: Vec<_> = sources
            .chunks(chunk)
            .map(|part| {
                let ctx = &ctx;
                sc.spawn(move || {
                    let mut out = vec![0.0f64; ow * oh * 3];
                    for &i in part {
                        let px = i % plane;
                        let (u, v) = ((px % p.width) as f64 + 0.5, (px / p.width) as f64 + 0.5);
                        let c = &p.rgba[4 * i..4 * i + 3];
                        ctx.splat(u, v, p.inv_z[i] as f64, i / plane, [c[0] as f64, c[1] as f64, c[2] as f64], true, grid, &mut out);
                    }
                    out
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("reference thread")).collect()
    });
    // The on axis point at the focus distance, unblocked, and the in focus area of one plate pixel at the frame center.
    // The chief ray of a plate point at inverse depth q has the slope of the point at infinity scaled by 1 / (1 + dz q), dz the distance from the plate camera center to the entrance pupil plane in m.
    let center = ctx.splat(s.cx, s.cy, s.focus_q, 0, [1.0; 3], false, grid, &mut []);
    let e = 8.0;
    let ef = e / (1.0 + s.anchor_dz / 1000.0 * s.focus_q).max(1e-3);
    let at = |u: f64, v: f64| ctx.chief(u, v).ok_or_else(|| Error::new("depthOfField reference: the chief ray at the frame center fails"));
    let (a, b, c, d) = (at(s.cx + ef, s.cy)?, at(s.cx - ef, s.cy)?, at(s.cx, s.cy + ef)?, at(s.cx, s.cy - ef)?);
    let jx = [(a[0] - b[0]) / (2.0 * e), (a[1] - b[1]) / (2.0 * e)];
    let jy = [(c[0] - d[0]) / (2.0 * e), (c[1] - d[1]) / (2.0 * e)];
    let area = (jx[0] * jy[1] - jx[1] * jy[0]).abs();
    let mut frame = vec![0.0f32; ow * oh * 3];
    for part in &parts {
        for (k, v) in part.iter().enumerate() {
            frame[k] += *v as f32;
        }
    }
    for (k, v) in frame.iter_mut().enumerate() {
        let kc = center[k % 3];
        *v = if kc > 0.0 { (*v as f64 * area / kc) as f32 } else { 0.0 };
    }
    if s.compensate_vignetting {
        flat_field(rig, s, [ow as u32, oh as u32], threads)?.apply(&mut frame);
    }
    Ok(frame)
}

// The light per channel of plate point (u, v) at inverse depth q, unblocked, through a DOF_FLAT_PUPIL by DOF_FLAT_PUPIL grid over its pupil window at each traced wavelength (pupil_window).
// Each ray that passes the rims and the iris carries its pupil cell's area times cos^3 of its slope and its wavelength's channel weights, and the sum is multiplied by cos(theta_c) of the point.
// The depth's flux factor, the same for every point at one depth, is left out.
pub fn flat_light(rig: &Rig, s: &DepthOfField, seq: &[Encounter], media: &[Vec<f64>], u: f64, v: f64, q: f64) -> [f64; 3] {
    flat_light_grid(rig, s, seq, media, u, v, q, DOF_FLAT_PUPIL)
}

// flat_light with an n by n pupil grid.
#[allow(clippy::too_many_arguments)]
pub fn flat_light_grid(rig: &Rig, s: &DepthOfField, seq: &[Encounter], media: &[Vec<f64>], u: f64, v: f64, q: f64, n: usize) -> [f64; 3] {
    let z = 1000.0 / q.max(1e-4);
    let sp = [(u - s.cx) / s.fx * z, -(v - s.cy) / s.fy * z, z + s.anchor_dz];
    let src = [sp[0], sp[1], s.entrance_pupil_z - sp[2]];
    let (a, b) = ((u - s.cx) / s.fx, (v - s.cy) / s.fy);
    let cos_c = 1.0 / (1.0 + a * a + b * b).sqrt();
    let out = [rig.sensor.cols, rig.sensor.rows];
    let mut light = [0.0f64; 3];
    for (w, m) in media.iter().enumerate() {
        let win = pupil_window(rig, s, m, src);
        let cell = (2.0 * win[2] / n as f64) * (2.0 * win[3] / n as f64);
        let mut sum = 0.0;
        for j in 0..n {
            for i in 0..n {
                let e = grid_point(win, i, j, n);
                if land_px(rig, s, m, seq, src, e, w, out).is_none() {
                    continue;
                }
                let tt = [(e[0] - sp[0]) / sp[2], (e[1] - sp[1]) / sp[2]];
                sum += (1.0 + tt[0] * tt[0] + tt[1] * tt[1]).powf(-1.5);
            }
        }
        for c in 0..3 {
            light[c] += sum * cell * s.weights[w][c] * cos_c;
        }
    }
    light
}

// The flat field of depthOfField.compensateVignetting for an output of `out` pixels by the CPU, on `threads` worker threads.
// The chief rays are traced at 550 nm without clipping (trace_apertures), as the GPU's chief map is.
pub fn flat_field(rig: &Rig, s: &DepthOfField, out: [u32; 2], threads: usize) -> Result<DofFlatField, Error> {
    let lens = &rig.lens;
    let seq = encounter_sequence(lens, None)?;
    let traced = s.lambdas.len() - 1;
    let media: Vec<Vec<f64>> = s.lambdas[..traced].iter().map(|&l| medium_indices(lens, l)).collect::<Result<_, _>>()?;
    let center_media = medium_indices(lens, s.lambdas[s.wave_center as usize])?;
    let points = dof_flat_points(s, out, |u, v| chief_open(rig, s, &center_media, out, u, v));
    let chunk = points.len().div_ceil(threads.max(1)).max(1);
    let light: Vec<[f64; 3]> = std::thread::scope(|sc| {
        let handles: Vec<_> = points
            .chunks(chunk)
            .map(|part| {
                let (seq, media) = (&seq, &media);
                sc.spawn(move || part.iter().map(|p| if p.area > 0.0 { flat_light(rig, s, seq, media, p.u, p.v, s.focus_q) } else { [0.0; 3] }).collect::<Vec<_>>())
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("flat field thread")).collect()
    });
    Ok(DofFlatField::new(out, s.flat_nodes, &points, &light))
}

// Where the chief ray at the 550 nm media `center_media` from plate point (u, v) at infinity lands, in pixels of an output of `out` pixels, traced without clipping (trace_apertures).
// The chief ray crosses x = 0 at the x z section's entrance pupil and y = 0 at the y z section's, which for a lens whose sections agree is the ray through the entrance pupil center.
pub fn chief_open(rig: &Rig, s: &DepthOfField, center_media: &[f64], out: [u32; 2], u: f64, v: f64) -> Option<[f64; 2]> {
    let tt = [-(u - s.cx) / s.fx, (v - s.cy) / s.fy];
    let far = 1e7;
    let src = [-tt[0] * (far + (s.entrance_pupil_z_x - s.entrance_pupil_z)), -tt[1] * far, s.entrance_pupil_z - far];
    let r = trace_apertures(&rig.lens, &src, &[tt[0] * far, tt[1] * far, far], center_media)?;
    if r.dir[2] <= 0.0 {
        return None;
    }
    let t = (s.sensor_z - r.pos[2]) / r.dir[2];
    let (x, y) = (r.pos[0] + t * r.dir[0], r.pos[1] + t * r.dir[1]);
    Some([(0.5 - x / s.sensor_width_mm) * out[0] as f64, (0.5 + y / s.sensor_height_mm) * out[1] as f64])
}

// The relative illumination of DofFlatField at any output points `targets` in pixels of an output of `out` pixels, traced at each point without interpolation: its light from an n by n pupil grid (flat_light_grid) over the center's, over its area ratio (dof_flat_points_at); 0 where the chief ray map gives no plate point.
pub fn flat_illumination(rig: &Rig, s: &DepthOfField, out: [u32; 2], targets: &[[f64; 2]], n: usize, threads: usize) -> Result<Vec<[f64; 3]>, Error> {
    let lens = &rig.lens;
    let seq = encounter_sequence(lens, None)?;
    let traced = s.lambdas.len() - 1;
    let media: Vec<Vec<f64>> = s.lambdas[..traced].iter().map(|&l| medium_indices(lens, l)).collect::<Result<_, _>>()?;
    let center_media = medium_indices(lens, s.lambdas[s.wave_center as usize])?;
    let points = dof_flat_points_at(s, targets, |u, v| chief_open(rig, s, &center_media, out, u, v));
    let chunk = points.len().div_ceil(threads.max(1)).max(1);
    let light: Vec<[f64; 3]> = std::thread::scope(|sc| {
        let handles: Vec<_> = points
            .chunks(chunk)
            .map(|part| {
                let (seq, media) = (&seq, &media);
                sc.spawn(move || part.iter().map(|p| if p.area > 0.0 { flat_light_grid(rig, s, seq, media, p.u, p.v, s.focus_q, n) } else { [0.0; 3] }).collect::<Vec<_>>())
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("illumination thread")).collect()
    });
    let center = light[targets.len()];
    Ok((0..targets.len())
        .map(|k| {
            let a = points[k].area;
            std::array::from_fn(|c| if center[c] > 0.0 && a > 0.0 && a.is_finite() { light[k][c] / center[c] / a } else { 0.0 })
        })
        .collect())
}

// The pupil window of a source at lens space point `src` at the wavelength of media `media`: the center and half widths in mm, on the entrance pupil plane, of the box the pupil grid spans (pupilWindowGroup in kernels/dof.wgsl).
// The window bounds the entrance pupil plane points whose rays, traced without clipping, reach the stop inside the iris's circumscribed circle (radius min(iris scale, 1) in stop units).
// The seed is the traceable point nearest the stop center among the axis point and a DOF_WINDOW_SEED by DOF_WINDOW_SEED lattice over the section's pupil grid, else among that lattice scaled by 2, 4, and 8.
// From the seed a march in stop coordinates goes to the stop center, then from there toward DOF_WINDOW_POINTS points of the circle.
// A march first tries the whole way, each step solved by quasi Newton steps from the Jacobian of the step's start (one sided differences of a hundredth of the entrance pupil radius, toward the traceable side) with Broyden's update; a step that fails is halved down to DOF_WINDOW_MIN_STEP of the way, and a march keeps the farthest point it reaches.
// The window is the bounding box of the points reached, its half widths divided by cos(pi / DOF_WINDOW_POINTS), which bounds a convex curve through the points.
// Without a seed the window is the section's pupil grid, centered on the axis with half width s.reach.
pub fn pupil_window(rig: &Rig, s: &DepthOfField, media: &[f64], src: [f64; 3]) -> [f64; 4] {
    let lens = &rig.lens;
    let fallback = [0.0, 0.0, s.reach, s.reach];
    let Some(sd) = lens.stop_index().map(|k| lens.surfaces[k].semi_diameter).filter(|&v| v > 0.0) else { return fallback };
    let stop = |e: [f64; 2]| -> Option<[f64; 2]> {
        let d = [e[0] - src[0], e[1] - src[1], s.entrance_pupil_z - src[2]];
        let r = trace_apertures(lens, &src, &d, media)?;
        Some([r.stop[0] / sd, r.stop[1] / sd])
    };
    let h = 1e-2 * s.entrance_pupil_radius.max(1e-3);
    // The point whose ray crosses the stop at goal, by quasi Newton steps from e0: the Jacobian of e0 by one sided differences of h, updated after each step by Broyden's rank one update (Broyden 1965).
    // Each difference steps by +h, or by -h where the ray at +h does not trace, so a start at the edge of the traceable region takes its Jacobian from inside it.
    let solve = |goal: [f64; 2], e0: [f64; 2]| -> Option<[f64; 2]> {
        let f0 = stop(e0)?;
        let side = |a: [f64; 2]| -> Option<([f64; 2], f64)> {
            stop([e0[0] + h * a[0], e0[1] + h * a[1]]).map(|f| (f, h)).or_else(|| stop([e0[0] - h * a[0], e0[1] - h * a[1]]).map(|f| (f, -h)))
        };
        let ((b, hb), (c, hc)) = (side([1.0, 0.0])?, side([0.0, 1.0])?);
        let mut j = [(b[0] - f0[0]) / hb, (c[0] - f0[0]) / hc, (b[1] - f0[1]) / hb, (c[1] - f0[1]) / hc];
        let (mut e, mut f) = (e0, f0);
        for _ in 0..DOF_WINDOW_STEPS {
            let r = [f[0] - goal[0], f[1] - goal[1]];
            if r[0].hypot(r[1]) < DOF_WINDOW_TOL {
                return Some(e);
            }
            let det = j[0] * j[3] - j[1] * j[2];
            if !det.is_finite() || det == 0.0 {
                return None;
            }
            let de = [-(j[3] * r[0] - j[1] * r[1]) / det, -(-j[2] * r[0] + j[0] * r[1]) / det];
            e = [e[0] + de[0], e[1] + de[1]];
            let f1 = stop(e)?;
            // The update makes the Jacobian map the step just taken onto the change of the stop point it gave.
            let (du, ss) = ([f1[0] - f[0] - (j[0] * de[0] + j[1] * de[1]), f1[1] - f[1] - (j[2] * de[0] + j[3] * de[1])], de[0] * de[0] + de[1] * de[1]);
            if ss > 0.0 {
                j = [j[0] + du[0] * de[0] / ss, j[1] + du[0] * de[1] / ss, j[2] + du[1] * de[0] / ss, j[3] + du[1] * de[1] / ss];
            }
            f = f1;
        }
        ((f[0] - goal[0]).hypot(f[1] - goal[1]) < DOF_WINDOW_TOL).then_some(e)
    };
    // The farthest point of the march from e0 (stop point uv0) toward stop point goal, its first step the whole way.
    let march = |e0: [f64; 2], uv0: [f64; 2], goal: [f64; 2]| -> [f64; 2] {
        let (mut e, mut t, mut dt) = (e0, 0.0f64, 1.0f64);
        while t < 1.0 && dt >= DOF_WINDOW_MIN_STEP {
            let t1 = (t + dt).min(1.0);
            match solve([uv0[0] + (goal[0] - uv0[0]) * t1, uv0[1] + (goal[1] - uv0[1]) * t1], e) {
                Some(e1) => {
                    e = e1;
                    t = t1;
                    dt = (2.0 * dt).min(1.0);
                }
                None => dt *= 0.5,
            }
        }
        e
    };
    // The seed: the traceable point nearest the stop center among the axis point and the first lattice, else among the lattices scaled by 2, 4, then 8.
    let mut seed = stop([0.0, 0.0]).map(|uv| ([0.0, 0.0], uv));
    let mut best = seed.map_or(f64::INFINITY, |(_, uv)| uv[0].hypot(uv[1]));
    let n = DOF_WINDOW_SEED;
    for span in [1.0, 2.0, 4.0, 8.0] {
        if span > 1.0 && seed.is_some() {
            break;
        }
        for j in 0..n {
            for i in 0..n {
                let e = grid_point([0.0, 0.0, span * s.reach, span * s.reach], i, j, n);
                if let Some(uv) = stop(e) {
                    let d = uv[0].hypot(uv[1]);
                    if d < best {
                        best = d;
                        seed = Some((e, uv));
                    }
                }
            }
        }
    }
    let Some((e0, uv0)) = seed else { return fallback };
    let c = march(e0, uv0, [0.0, 0.0]);
    let Some(uvc) = stop(c) else { return fallback };
    let radius = s.iris_scale.min(1.0);
    let (mut lo, mut hi) = (c, c);
    for k in 0..DOF_WINDOW_POINTS {
        let a = 2.0 * std::f64::consts::PI * k as f64 / DOF_WINDOW_POINTS as f64;
        let e = march(c, uvc, [radius * a.cos(), radius * a.sin()]);
        lo = [lo[0].min(e[0]), lo[1].min(e[1])];
        hi = [hi[0].max(e[0]), hi[1].max(e[1])];
    }
    let k = 1.0 / (std::f64::consts::PI / DOF_WINDOW_POINTS as f64).cos();
    [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (hi[0] - lo[0]) * k, 0.5 * (hi[1] - lo[1]) * k]
}

// The center of cell (i, j) of an n by n grid over pupil window `win`, in mm on the entrance pupil plane.
fn grid_point(win: [f64; 4], i: usize, j: usize, n: usize) -> [f64; 2] {
    [win[0] + ((2 * i + 1) as f64 / n as f64 - 1.0) * win[2], win[1] + ((2 * j + 1) as f64 / n as f64 - 1.0) * win[3]]
}
