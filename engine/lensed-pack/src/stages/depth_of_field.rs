// Depth of field stage tables: the plate camera of a shot, and per frame the lens tables at every wavelength, the channel weights, and the values kernels/dof.wgsl reads (docs/schema/depthoffield.md).
// The plate is a pinhole image of the scene: its camera center and focal length belong to the shot, so they stay fixed while the frame's focus and iris change the prescription.

use lensed_core::color::{spectral_rgb_weights, wavelength_samples};
use lensed_core::iris::lens_iris_scale;
use lensed_core::{encounter_sequence, paraxial_trace, Rig};

use crate::lens::{encode_encounters, pack_lens_info, pack_media, pack_surfaces};
use crate::scene::{self, Blob, DepthPlate, SharedBlob};
use crate::input::DepthPlateImage;
use crate::Error;

// The wavelength of the chief map, the band estimate, and the draft gather.
pub const DOF_CENTER_LAMBDA_NM: f64 = 550.0;

// The half width, in entrance pupil radii, of the axis centered square a pupil window's seed lattice starts on and of the window without a seed (dof_reference::pupil_window).
pub const DOF_PUPIL_REACH: f64 = 1.6;

// Points of the iris circle whose rays bound the pupil window (dof_reference::pupil_window, pupilWindow in kernels/dof.wgsl).
pub const DOF_WINDOW_POINTS: usize = 16;

// Newton steps of each step of a pupil window march, and the distance from its target on the stop, in stop units, that counts as solved.
pub const DOF_WINDOW_STEPS: usize = 12;
pub const DOF_WINDOW_TOL: f64 = 1e-4;

// The smallest step of a pupil window march, as a share of the way, and the points per axis of the lattice its seed is chosen from.
pub const DOF_WINDOW_MIN_STEP: f64 = 1.0 / 64.0;
pub const DOF_WINDOW_SEED: usize = 8;

// Kernel extent table nodes across the plate in full mode; the rows follow the plate's aspect ratio, at least 2.
pub const DOF_EXTENT_NODES_X: u32 = 17;

// Rays per axis of the pupil grid each kernel extent traces at every wavelength (EXT_PUPIL in kernels/dof.wgsl).
pub const DOF_EXTENT_PUPIL: usize = 16;

// The z of the frontmost point of a lens's first surface out to DOF_FRONT_REACH times its semi diameter, sampled along the x and y axes; the GPU starts its rays 1 mm in front of it (landAt in kernels/dof.wgsl), so a ray traced without clipping meets that surface as the CPU's ray from its source does, inside and outside the semi diameter.
pub fn dof_front_z(first: &lensed_core::lens::Surface) -> f64 {
    let n = 256;
    let mut z = first.vz();
    for k in 1..=n {
        let h = DOF_FRONT_REACH * first.semi_diameter * k as f64 / n as f64;
        for (x, y) in [(h, 0.0), (0.0, h)] {
            let sz = lensed_core::trace::surface_sag_z(first, x, y);
            if sz.is_finite() {
                z = z.min(sz);
            }
        }
    }
    z
}

// Semi diameters of the first surface over which dof_front_z finds its frontmost point.
pub const DOF_FRONT_REACH: f64 = 4.0;

// The kernel extent table's nodes across and down a plate of `w` by `h` pixels.
pub fn dof_extent_nodes(w: u32, h: u32) -> [u32; 2] {
    let ny = (DOF_EXTENT_NODES_X as f64 * h as f64 / w.max(1) as f64).round().max(2.0) as u32;
    [DOF_EXTENT_NODES_X, ny]
}

// The kernel radius in output pixels of a full mode frame over depth bands and plate nodes (kernels/dof.wgsl exactExtent): band b at inverse depth q0 + b dq (1 / m), node (i, j) at plate point (i / (nx - 1), j / (ny - 1)) of the plate's width and height.
#[derive(Clone, Debug, PartialEq)]
pub struct DofExtents {
    pub q0: f64,
    pub dq: f64,
    pub bands: usize,
    pub nodes: [u32; 2],
    // Band major, then row major over the nodes.
    pub radius: Vec<f32>,
}

impl DofExtents {
    // The kernel radius of the plate pixel at fractions (fu, fv) of the plate's width and height and inverse depth q: bilinear across the nodes and linear across the bands, as kernelRadius in kernels/dof.wgsl.
    pub fn radius_at(&self, fu: f64, fv: f64, q: f64) -> f64 {
        let [nx, ny] = [self.nodes[0] as usize, self.nodes[1] as usize];
        let gx = (fu * (nx - 1) as f64).clamp(0.0, (nx - 1) as f64 - 1e-4);
        let gy = (fv * (ny - 1) as f64).clamp(0.0, (ny - 1) as f64 - 1e-4);
        let (ix, iy) = (gx as usize, gy as usize);
        let (fx, fy) = (gx - ix as f64, gy - iy as f64);
        let t = ((q - self.q0) / self.dq).clamp(0.0, self.bands as f64 - 1.0 - 1e-4);
        let b = t as usize;
        let fb = t - b as f64;
        let at = |o: usize| self.radius[o] as f64;
        let band = |k: usize| {
            let o = (b + k) * nx * ny + iy * nx + ix;
            (at(o) * (1.0 - fx) + at(o + 1) * fx) * (1.0 - fy) + (at(o + nx) * (1.0 - fx) + at(o + nx + 1) * fx) * fy
        };
        band(0) * (1.0 - fb) + band(1) * fb
    }
}

// Flat field nodes across the output (depthOfField.compensateVignetting), and with depthOfField.quality preview (the viewport's draft); the rows follow the output's aspect ratio, at least 2.
pub const DOF_FLAT_NODES_X: u32 = 33;
pub const DOF_FLAT_NODES_PREVIEW: u32 = 17;

// Rays per axis of the pupil grid the CPU reference traces at every wavelength for each flat field node (dof_reference::flat_light).
pub const DOF_FLAT_PUPIL: usize = 128;

// The flat field nodes across and down an output of `w` by `h` pixels.
// `across` is the section's flat_nodes, DOF_FLAT_NODES_X when it is 0.
pub fn dof_flat_nodes(w: u32, h: u32, across: u32) -> [u32; 2] {
    let nx = if across >= 2 { across } else { DOF_FLAT_NODES_X };
    let ny = (nx as f64 * h as f64 / w.max(1) as f64).round().max(2.0) as u32;
    [nx, ny]
}

// The plate point whose light at the focus distance lands on a flat field node, and the output area of one plate pixel's in focus image there over that at the frame center.
// area is 0 where the chief ray map gives no point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DofFlatPoint {
    pub u: f64,
    pub v: f64,
    pub area: f64,
}

// The plate points of the flat field nodes of an output of `out` pixels, row major, then that of the frame center (area 1).
// `chief` gives where the 550 nm ray from a plate point at infinity through the entrance pupil center lands, in output pixels; node (i, j) lies at output point (i / (nx - 1) of the width, j / (ny - 1) of the height).
// The plate point at infinity is found by Newton steps on `chief` and moved to the focus distance about the plate center by 1 + dz q (chiefAtQ in kernels/dof.wgsl).
// The area is the Jacobian determinant of `chief` by central differences of 1/128 of the plate width, the spacing of the GPU's chief map, over that at the plate center; the scale to the focus distance is the same for both and cancels.
pub fn dof_flat_points(s: &scene::DepthOfField, out: [u32; 2], chief: impl Fn(f64, f64) -> Option<[f64; 2]>) -> Vec<DofFlatPoint> {
    let nodes = dof_flat_nodes(out[0], out[1], s.flat_nodes);
    let targets: Vec<[f64; 2]> = (0..(nodes[0] * nodes[1]) as usize)
        .map(|k| {
            let (i, j) = (k % nodes[0] as usize, k / nodes[0] as usize);
            [i as f64 / (nodes[0] - 1) as f64 * out[0] as f64, j as f64 / (nodes[1] - 1) as f64 * out[1] as f64]
        })
        .collect();
    dof_flat_points_at(s, &targets, chief)
}

// The plate points of dof_flat_points for any output points `targets` in pixels, then that of the frame center (area 1).
pub fn dof_flat_points_at(s: &scene::DepthOfField, targets: &[[f64; 2]], chief: impl Fn(f64, f64) -> Option<[f64; 2]>) -> Vec<DofFlatPoint> {
    let (cx, cy) = (s.cx, s.cy);
    let e = 2.0 * cx / 128.0;
    let jac = |u: f64, v: f64| -> Option<[f64; 4]> {
        let (a, b, c, d) = (chief(u + e, v)?, chief(u - e, v)?, chief(u, v + e)?, chief(u, v - e)?);
        Some([(a[0] - b[0]) / (2.0 * e), (c[0] - d[0]) / (2.0 * e), (a[1] - b[1]) / (2.0 * e), (c[1] - d[1]) / (2.0 * e)])
    };
    let det = |j: [f64; 4]| (j[0] * j[3] - j[1] * j[2]).abs();
    let scale = 1.0 + s.anchor_dz / 1000.0 * s.focus_q.max(0.0);
    let center = DofFlatPoint { u: cx, v: cy, area: 1.0 };
    let n = targets.len();
    let (Some(c0), Some(jc)) = (chief(cx, cy), jac(cx, cy)) else {
        return (0..n).map(|_| DofFlatPoint { u: cx, v: cy, area: 0.0 }).chain([center]).collect();
    };
    let area_c = det(jc);
    let mut pts = Vec::with_capacity(n + 1);
    for &target in targets {
        // The first step uses the Jacobian at the center, the rest the Jacobian at the point.
        let (mut p, mut at, mut jp) = ([cx, cy], c0, jc);
        let mut found = None;
        for _ in 0..24 {
            let r = [target[0] - at[0], target[1] - at[1]];
            if r[0].hypot(r[1]) < 1e-3 {
                found = Some(p);
                break;
            }
            let d = jp[0] * jp[3] - jp[1] * jp[2];
            if !d.is_finite() || d.abs() < 1e-12 {
                break;
            }
            p = [p[0] + (jp[3] * r[0] - jp[1] * r[1]) / d, p[1] + (-jp[2] * r[0] + jp[0] * r[1]) / d];
            let (Some(a), Some(jn)) = (chief(p[0], p[1]), jac(p[0], p[1])) else { break };
            at = a;
            jp = jn;
        }
        pts.push(match found {
            Some(p) if area_c > 0.0 => DofFlatPoint { u: cx + (p[0] - cx) * scale, v: cy + (p[1] - cy) * scale, area: det(jp) / area_c },
            _ => DofFlatPoint { u: cx, v: cy, area: 0.0 },
        });
    }
    pts.push(center);
    pts
}

// The flat field of depthOfField.compensateVignetting: per node and channel the relative illumination, the image of a uniform plate at the focus distance over its value at the frame center.
// A node's illumination is its light over the center's, over its in focus area ratio (DofFlatPoint); a node without a plate point has none.
// The gain at a point is 1 over the illumination interpolated there, and 0 where that is not above 0.
#[derive(Clone, Debug, PartialEq)]
pub struct DofFlatField {
    pub nodes: [u32; 2],
    pub out: [u32; 2],
    // Row major over the nodes.
    pub illumination: Vec<[f32; 3]>,
}

impl DofFlatField {
    // The flat field of `across` nodes across (dof_flat_nodes) from the light per channel at each plate point of dof_flat_points, the frame center's last.
    // A channel without light at the frame center takes illumination 1 at every node.
    pub fn new(out: [u32; 2], across: u32, points: &[DofFlatPoint], light: &[[f64; 3]]) -> DofFlatField {
        let nodes = dof_flat_nodes(out[0], out[1], across);
        let n = points.len() - 1;
        let center = light[n];
        let illumination = (0..n)
            .map(|k| {
                let a = points[k].area;
                std::array::from_fn(|c| {
                    if center[c] <= 0.0 {
                        1.0
                    } else if a > 0.0 && a.is_finite() {
                        (light[k][c].max(0.0) / center[c] / a) as f32
                    } else {
                        0.0
                    }
                })
            })
            .collect();
        DofFlatField { nodes, out, illumination }
    }

    // The relative illumination at output point (x, y) in pixels: Catmull-Rom across the nodes, extended past the edge nodes along the line through the two nodes at each edge.
    pub fn illumination_at(&self, x: f64, y: f64) -> [f64; 3] {
        let (wx, ix) = catmull_rom(x / self.out[0] as f64, self.nodes[0]);
        let (wy, iy) = catmull_rom(y / self.out[1] as f64, self.nodes[1]);
        let mut v = [0.0f64; 3];
        for (a, &j) in iy.iter().enumerate() {
            for (b, &i) in ix.iter().enumerate() {
                let n = self.illumination[j * self.nodes[0] as usize + i];
                for c in 0..3 {
                    v[c] += wy[a] * wx[b] * n[c] as f64;
                }
            }
        }
        v
    }

    // The gain at output point (x, y) in pixels: 1 over the illumination there, 0 where it is not above 0.
    pub fn gain_at(&self, x: f64, y: f64) -> [f64; 3] {
        self.illumination_at(x, y).map(flat_gain)
    }

    // Multiplies an RGB frame of the output size, rows top first, by the gain at each pixel center.
    pub fn apply(&self, frame: &mut [f32]) {
        let (ow, oh) = (self.out[0] as usize, self.out[1] as usize);
        let nx = self.nodes[0] as usize;
        let cols: Vec<([f64; 4], [usize; 4])> = (0..ow).map(|x| catmull_rom((x as f64 + 0.5) / ow as f64, self.nodes[0])).collect();
        let rows = |y0: usize, part: &mut [f32]| {
            let mut line = vec![[0.0f64; 3]; nx];
            for (r, row) in part.chunks_mut(3 * ow).enumerate() {
                let (wy, iy) = catmull_rom(((y0 + r) as f64 + 0.5) / oh as f64, self.nodes[1]);
                for (i, l) in line.iter_mut().enumerate() {
                    *l = [0.0; 3];
                    for a in 0..4 {
                        let n = self.illumination[iy[a] * nx + i];
                        for c in 0..3 {
                            l[c] += wy[a] * n[c] as f64;
                        }
                    }
                }
                for (x, px) in row.chunks_mut(3).enumerate() {
                    let (wx, ix) = &cols[x];
                    for c in 0..3 {
                        let v = wx[0] * line[ix[0]][c] + wx[1] * line[ix[1]][c] + wx[2] * line[ix[2]][c] + wx[3] * line[ix[3]][c];
                        px[c] = (px[c] as f64 * flat_gain(v)) as f32;
                    }
                }
            }
        };
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(oh.max(1));
        if threads <= 1 {
            rows(0, frame);
            return;
        }
        let per = oh.div_ceil(threads);
        std::thread::scope(|sc| {
            for (t, part) in frame.chunks_mut(3 * ow * per).enumerate() {
                let rows = &rows;
                sc.spawn(move || rows(t * per, part));
            }
        });
    }
}

// The gain of a relative illumination v: 1 / v, and 0 where v is not above 0.
fn flat_gain(v: f64) -> f64 {
    if v > 0.0 {
        1.0 / v
    } else {
        0.0
    }
}

// Catmull-Rom weights and node indices at fraction f of the span of `n` nodes.
// Past each edge the curve takes a node on the line through the two nodes at that edge (2 v0 - v1), whose weight goes to those two nodes.
pub fn catmull_rom(f: f64, n: u32) -> ([f64; 4], [usize; 4]) {
    let last = n.max(2) as usize - 1;
    let g = (f * last as f64).clamp(0.0, last as f64);
    let i = (g.floor() as usize).min(last - 1);
    let t = g - i as f64;
    let (t2, t3) = (t * t, t * t * t);
    let mut w = [0.5 * (-t3 + 2.0 * t2 - t), 0.5 * (3.0 * t3 - 5.0 * t2 + 2.0), 0.5 * (-3.0 * t3 + 4.0 * t2 + t), 0.5 * (t3 - t2)];
    if i == 0 {
        w[1] += 2.0 * w[0];
        w[2] -= w[0];
        w[0] = 0.0;
    }
    if i + 1 == last {
        w[2] += 2.0 * w[3];
        w[1] -= w[3];
        w[3] = 0.0;
    }
    let at = |k: i64| k.clamp(0, last as i64) as usize;
    (w, [at(i as i64 - 1), i, at(i as i64 + 1), at(i as i64 + 2)])
}

// The share of a plate pixel's light the exact splat takes in full mode (exactShare in kernels/dof.wgsl): linear in its luminance y from exact_threshold to twice it, times linear in its kernel radius from exact_blur_px to twice it; exact_blur_px 0 leaves the luminance share alone.
pub fn dof_exact_share(y: f64, exact_threshold: f64, exact_blur_px: f64, radius: impl FnOnce() -> f64) -> f64 {
    let lum = ((y - exact_threshold) / exact_threshold.max(1e-9)).clamp(0.0, 1.0);
    if lum <= 0.0 || exact_blur_px <= 0.0 {
        return lum;
    }
    lum * ((radius() - exact_blur_px) / exact_blur_px).clamp(0.0, 1.0)
}

// The plate camera of a shot: its horizontal focal length in mm, the lens squeeze that gives its vertical focal length, and the distance of its center in front of the sensor plane in mm.
// band_slope is the thin lens blur radius in mm across the sensor per unit of inverse depth (1 / m) of the lens wide open and focused at infinity, the larger of its two sections, which spaces the depth bands for the whole shot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DofShot {
    pub plate_focal_mm: f64,
    pub plate_squeeze: f64,
    pub anchor_mm: f64,
    pub band_slope_per_mm: f64,
}

// The plate camera of the shot a rig belongs to: the rig focused at infinity with its iris wide open; its 550 nm paraxial entrance pupil is the camera center, and its x z section efl the horizontal focal length unless depthOfField.plateFocalMm sets one.
// The vertical focal length is the horizontal one times the lens squeeze (lensed_core::sensor::lens_squeeze), 1 for a lens whose sections agree.
pub fn dof_shot(rig: &Rig) -> Result<DofShot, Error> {
    let rest = rest_rig(rig)?;
    let para = paraxial_trace(&rest.lens, DOF_CENTER_LAMBDA_NM)?;
    let efl = para.efl.abs();
    let efl_x = para.efl_x.abs();
    let focal = if rig.depth_of_field.plate_focal_mm > 0.0 { rig.depth_of_field.plate_focal_mm } else { efl_x };
    // The y z section's blur is taken across the sensor by the ratio of the sections' efls, the same angle on the x z section's scale.
    let across = para.entrance_pupil_radius_x * efl_x / 1000.0;
    let down = para.entrance_pupil_radius * efl / 1000.0 * (efl_x / efl);
    Ok(DofShot {
        plate_focal_mm: focal,
        plate_squeeze: lensed_core::sensor::lens_squeeze(&rest.lens),
        anchor_mm: rest.sensor.z.mm() - para.entrance_pupil_z,
        band_slope_per_mm: across.max(down),
    })
}

// The thin lens blur radius in plate pixels per unit of inverse depth (1 / m) that depthOfField.fill reads (crate::stages::depth_fill): the 550 nm paraxial entrance pupil radius at the rig's iris times the efl, of the shot's lens state focused at infinity, in output pixels of `g` across scaled to plate pixels, the larger of the two sections (dof_frame).
// It is the blur_slope of dof_frame without the focus's magnification term, so a focus rack leaves the fill as it is.
pub fn dof_fill_slope(rig: &Rig, g: &DofGeometry) -> Result<f64, Error> {
    let rest = rest_rig(rig)?;
    let para = paraxial_trace(&rest.lens, DOF_CENTER_LAMBDA_NM)?;
    let iris_scale = lens_iris_scale(&rest.lens, &para, rig.iris.f_number);
    let px_per_mm = g.out[0] as f64 / rig.sensor.width;
    let plate_per_out = g.plate[0] as f64 / (g.out[0].max(1) as f64 * (1.0 + 2.0 * g.overscan));
    let (efl, efl_x) = (para.efl.abs(), para.efl_x.abs());
    let across = para.entrance_pupil_radius_x * iris_scale * efl_x / 1000.0 * px_per_mm * plate_per_out;
    let down = para.entrance_pupil_radius * iris_scale * efl / 1000.0 * px_per_mm * plate_per_out * (efl_x / efl);
    Ok(across.max(down))
}

// The pixels a plate of `plate` pixels extends past each edge with depthOfField.extendEdges, for a frame's section of a normalized rig, an output of `out` pixels, and the plate's range of inverse depths `range` (1 / m).
// It is the reach of the frame's edge past the plate (dof_edge_reach) plus 1.25 times the largest thin lens blur radius of the plate's depths at the frame's focus, in plate pixels of the axis whose pixels are narrower in angle, plus 6 (the kernel margin of maxConvRadiusPx), rounded up to a power of two, at most the plate's larger side.
pub fn dof_edge_extension(rig: &Rig, s: &scene::DepthOfField, out: [u32; 2], range: [f64; 2], plate: [u32; 2]) -> u32 {
    let dq = (s.focus_q - range[0]).max(range[1] - s.focus_q).max(0.0);
    // blur_slope is in output pixels across; the same angle spans fy / fx times as many plate pixels down as across.
    let r = s.blur_slope * dq * s.plate_per_out * (s.fy / s.fx).max(1.0);
    let e = (dof_edge_reach(rig, s, out, range, plate) + 1.25 * r + 6.0).ceil().max(1.0) as u32;
    e.next_power_of_two().min(plate[0].max(plate[1]))
}

// How far in plate pixels the plate points imaged on the frame's edge lie past the plate's edges, 0 where every one lies on the plate.
// The points are those whose 550 nm chief rays land on the edge nodes of the flat field (dof_flat_nodes, dof_flat_points_at), traced without clipping, at both ends of the plate's range of inverse depths `range`.
// A barrel distorting lens images a wider field than its plate pinhole camera, so the frame's edge sees past the plate.
pub fn dof_edge_reach(rig: &Rig, s: &scene::DepthOfField, out: [u32; 2], range: [f64; 2], plate: [u32; 2]) -> f64 {
    let Ok(media) = lensed_core::trace::medium_indices(&rig.lens, s.lambdas[s.wave_center as usize]) else { return 0.0 };
    let nodes = dof_flat_nodes(out[0], out[1], DOF_FLAT_NODES_X);
    let (nx, ny) = (nodes[0] as usize, nodes[1] as usize);
    let (ow, oh) = (out[0] as f64, out[1] as f64);
    let mut targets = Vec::with_capacity(2 * (nx + ny));
    for i in 0..nx {
        let x = i as f64 / (nx - 1) as f64 * ow;
        targets.extend([[x, 0.0], [x, oh]]);
    }
    for j in 1..ny - 1 {
        let y = j as f64 / (ny - 1) as f64 * oh;
        targets.extend([[0.0, y], [ow, y]]);
    }
    let points = dof_flat_points_at(s, &targets, |u, v| crate::stages::dof_reference::chief_open(rig, s, &media, out, u, v));
    let dz = s.anchor_dz / 1000.0;
    let at_focus = 1.0 + dz * s.focus_q.max(0.0);
    let (pw, ph) = (plate[0] as f64, plate[1] as f64);
    let mut reach = 0.0f64;
    for p in &points[..targets.len()] {
        if p.area <= 0.0 {
            continue;
        }
        // The point at the focus distance moved to each end of the range about the plate center by (1 + dz q) / (1 + dz q_focus).
        for q in range {
            let k = (1.0 + dz * q.max(0.0)) / at_focus;
            let (u, v) = (s.cx + (p.u - s.cx) * k, s.cy + (p.v - s.cy) * k);
            reach = reach.max(-u).max(u - pw).max(-v).max(v - ph);
        }
    }
    reach
}

// The smallest and the largest inverse depth (1 / m) of a plate's pixels that hold light or coverage, 0 at infinity; [0, 0] for an empty plate.
pub fn plate_depth_range(p: &DepthPlateImage) -> [f64; 2] {
    let n = (p.width * p.height * p.layers) as usize;
    let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
    for i in 0..n {
        if !p.rgba[4 * i..4 * i + 4].iter().any(|&c| c > 0.0) {
            continue;
        }
        let d = p.depth_mm[i];
        let q = if d.is_finite() && d > 0.0 { 1000.0 / d as f64 } else { 0.0 };
        lo = lo.min(q);
        hi = hi.max(q);
    }
    if lo > hi {
        [0.0, 0.0]
    } else {
        [lo, hi]
    }
}

// A plate extended by e pixels past each edge, each new pixel taking the color, coverage, and depth of the nearest edge pixel of its layer.
pub fn extend_plate(p: &DepthPlateImage, e: u32) -> DepthPlateImage {
    let (w, h, l, e) = (p.width as usize, p.height as usize, p.layers as usize, e as usize);
    let (nw, nh) = (w + 2 * e, h + 2 * e);
    let mut rgba = vec![0.0f32; 4 * nw * nh * l];
    let mut depth_mm = vec![0.0f32; nw * nh * l];
    for k in 0..l {
        for y in 0..nh {
            let sy = y.saturating_sub(e).min(h - 1);
            for x in 0..nw {
                let sx = x.saturating_sub(e).min(w - 1);
                let (i, o) = (k * w * h + sy * w + sx, k * nw * nh + y * nw + x);
                rgba[4 * o..4 * o + 4].copy_from_slice(&p.rgba[4 * i..4 * i + 4]);
                depth_mm[o] = p.depth_mm[i];
            }
        }
    }
    DepthPlateImage { width: nw as u32, height: nh as u32, layers: p.layers, rgba, depth_mm }
}

// Direction map nodes across the packed plate (depthOfField.compensateDistortion); the rows follow the packed plate's aspect ratio, at least 2.
pub const DOF_DISTORTION_NODES_X: u32 = 33;

// Newton steps of a direction map node, the distance in plate pixels from its target that counts as solved, and the difference step of the Jacobian in plate pixels.
pub const DOF_DISTORTION_STEPS: usize = 16;
pub const DOF_DISTORTION_TOL: f64 = 1e-4;
pub const DOF_DISTORTION_STEP_PX: f64 = 0.25;

// The direction map of depthOfField.compensateDistortion: per node of the packed plate, the point of the source plate whose 550 nm chief ray at the focus distance comes from the node's pinhole direction.
// Node (i, j) lies at the packed plate point (i / (nx - 1) of its width, j / (ny - 1) of its height); its source point is in pixels of the source plate, which covers the frame plus the overscan, the frame's top left at (0, 0).
#[derive(Clone, Debug, PartialEq)]
pub struct DofDistortion {
    pub nodes: [u32; 2],
    // The packed plate's size: the source plate's plus `extend` pixels on each side.
    pub size: [u32; 2],
    pub extend: u32,
    // Row major over the nodes.
    pub source: Vec<[f64; 2]>,
}

impl DofDistortion {
    // The source plate point of the packed plate point (x, y) in pixels: Catmull-Rom across the nodes, extended past the edge nodes along the line through the two nodes at each edge.
    pub fn source_at(&self, x: f64, y: f64) -> [f64; 2] {
        let (wx, ix) = catmull_rom(x / self.size[0] as f64, self.nodes[0]);
        let (wy, iy) = catmull_rom(y / self.size[1] as f64, self.nodes[1]);
        let mut p = [0.0f64; 2];
        for (a, &j) in iy.iter().enumerate() {
            for (b, &i) in ix.iter().enumerate() {
                let n = self.source[j * self.nodes[0] as usize + i];
                p[0] += wy[a] * wx[b] * n[0];
                p[1] += wy[a] * wx[b] * n[1];
            }
        }
        p
    }

    // A key of the map's values.
    pub fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.nodes, self.size, self.extend).hash(&mut h);
        for p in &self.source {
            (p[0].to_bits(), p[1].to_bits()).hash(&mut h);
        }
        h.finish()
    }
}

// The direction map nodes across and down a packed plate of `w` by `h` pixels.
pub fn dof_distortion_nodes(w: u32, h: u32) -> [u32; 2] {
    let ny = (DOF_DISTORTION_NODES_X as f64 * h as f64 / w.max(1) as f64).round().max(2.0) as u32;
    [DOF_DISTORTION_NODES_X, ny]
}

// The pinhole plate point, in pixels of the source plate, of the scene point at the focus distance whose 550 nm chief ray lands on source plate point (us, vs) of a frame's section `s` (before its plate extension) and geometry `g`.
// The chief ray is the ray through the stop center traced back from the sensor point (crate::stmap::chief_ray_from_sensor), without clipping; None where it fails.
pub fn dof_plate_direction(lens: &lensed_core::Lens, setup: &crate::stmap::StmapSetup, media: &[f64], s: &scene::DepthOfField, g: &DofGeometry, us: f64, vs: f64) -> Option<[f64; 2]> {
    let span = 1.0 + 2.0 * g.overscan;
    let (pw, ph) = (g.plate[0] as f64, g.plate[1] as f64);
    let x = (0.5 - (us / pw * span - g.overscan)) * s.sensor_width_mm;
    let y = ((vs / ph * span - g.overscan) - 0.5) * s.sensor_height_mm;
    let ray = crate::stmap::chief_ray_from_sensor(lens, setup, x, y, media)?;
    // The plate camera center lies on the axis anchor_dz in front of the entrance pupil, and the plane in focus 1 / focus_q m in front of it.
    let z_cam = s.entrance_pupil_z - s.anchor_dz;
    let depth = 1000.0 / s.focus_q.max(1e-9);
    let t = (z_cam - depth - ray.p[2]) / ray.d[2];
    if !(t > 0.0) || !t.is_finite() {
        return None;
    }
    let (sx, sy, sz) = (ray.p[0] + t * ray.d[0], ray.p[1] + t * ray.d[1], ray.p[2] + t * ray.d[2]);
    let z = z_cam - sz;
    Some([s.cx + s.fx * sx / z, s.cy - s.fy * sy / z])
}

// The direction map of depthOfField.compensateDistortion for a frame of a normalized rig, its section `s` before its plate extension, its geometry `g`, and a packed plate extended `extend` pixels past each edge.
// Each node's source point is found by Newton steps on dof_plate_direction, with forward differences of DOF_DISTORTION_STEP_PX, from the solution of the node beside it toward the middle column of its row (the middle node starts at its own point).
// A node without a solution takes the offset (source point less node point) of the nearest node that has one.
pub fn dof_distortion(rig: &Rig, s: &scene::DepthOfField, g: &DofGeometry, extend: u32) -> Result<DofDistortion, Error> {
    let lens = &rig.lens;
    let setup = crate::stmap::stmap_setup(rig)?;
    let media = lensed_core::trace::medium_indices(lens, crate::stmap::STMAP_LAMBDA_NM)?;
    let size = [g.plate[0] + 2 * extend, g.plate[1] + 2 * extend];
    let nodes = dof_distortion_nodes(size[0], size[1]);
    let (nx, ny) = (nodes[0] as usize, nodes[1] as usize);
    let e = extend as f64;
    let target = |i: usize, j: usize| [i as f64 / (nx - 1) as f64 * size[0] as f64 - e, j as f64 / (ny - 1) as f64 * size[1] as f64 - e];
    let f = |p: [f64; 2]| dof_plate_direction(lens, &setup, &media, s, g, p[0], p[1]);
    let h = DOF_DISTORTION_STEP_PX;
    let solve = |goal: [f64; 2], start: [f64; 2]| -> Option<[f64; 2]> {
        let mut p = start;
        for _ in 0..DOF_DISTORTION_STEPS {
            let f0 = f(p)?;
            let r = [goal[0] - f0[0], goal[1] - f0[1]];
            if r[0].hypot(r[1]) < DOF_DISTORTION_TOL {
                return Some(p);
            }
            let (a, b) = (f([p[0] + h, p[1]])?, f([p[0], p[1] + h])?);
            let jac = [(a[0] - f0[0]) / h, (b[0] - f0[0]) / h, (a[1] - f0[1]) / h, (b[1] - f0[1]) / h];
            let d = jac[0] * jac[3] - jac[1] * jac[2];
            if !d.is_finite() || d.abs() < 1e-12 {
                return None;
            }
            p = [p[0] + (jac[3] * r[0] - jac[1] * r[1]) / d, p[1] + (-jac[2] * r[0] + jac[0] * r[1]) / d];
        }
        let f0 = f(p)?;
        ((goal[0] - f0[0]).hypot(goal[1] - f0[1]) < DOF_DISTORTION_TOL).then_some(p)
    };
    // One row: its middle node from its own point, then outward from the node beside each.
    let row = |j: usize| -> Vec<Option<[f64; 2]>> {
        let mut out = vec![None; nx];
        let mid = nx / 2;
        out[mid] = solve(target(mid, j), target(mid, j));
        for (from, to) in (mid..nx - 1).map(|i| (i, i + 1)).chain((1..=mid).rev().map(|i| (i, i - 1))) {
            let guess = match out[from] {
                Some(q) => {
                    let (a, b) = (target(from, j), target(to, j));
                    [q[0] + b[0] - a[0], q[1] + b[1] - a[1]]
                }
                None => target(to, j),
            };
            out[to] = solve(target(to, j), guess);
        }
        out
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(ny).max(1);
    let per = ny.div_ceil(threads);
    let solved: Vec<Option<[f64; 2]>> = std::thread::scope(|sc| {
        let row = &row;
        let handles: Vec<_> = (0..threads).map(|t| sc.spawn(move || (t * per..((t + 1) * per).min(ny)).flat_map(row).collect::<Vec<_>>())).collect();
        handles.into_iter().flat_map(|h| h.join().expect("distortion thread")).collect()
    });
    let have: Vec<(usize, usize, [f64; 2])> = solved.iter().enumerate().filter_map(|(k, p)| p.map(|p| (k % nx, k / nx, p))).collect();
    if have.is_empty() {
        return Err(Error::new("depthOfField: no chief ray of the frame reaches the plane in focus"));
    }
    let source = solved
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let (i, j) = (k % nx, k / nx);
            p.unwrap_or_else(|| {
                let &(a, b, q) = have.iter().min_by_key(|&&(a, b, _)| a.abs_diff(i).pow(2) + b.abs_diff(j).pow(2)).unwrap();
                let (ta, t) = (target(a, b), target(i, j));
                [q[0] + t[0] - ta[0], q[1] + t[1] - ta[1]]
            })
        })
        .collect();
    Ok(DofDistortion { nodes, size, extend, source })
}

// The packed plate of depthOfField.compensateDistortion: each pixel of a plate extended `m.extend` pixels past each edge takes the source plate `p` at its source point (DofDistortion::source_at), per layer.
// Color and coverage are bilinear over the 2 by 2 source pixels around it, and the depth is that of the one of them with the largest weight that holds light or coverage.
// A source pixel outside the plate takes the value of the nearest edge pixel when the map extends the plate, and holds nothing otherwise.
pub fn distort_plate(p: &DepthPlateImage, m: &DofDistortion) -> DepthPlateImage {
    let (w, h, l) = (p.width as usize, p.height as usize, p.layers as usize);
    let (nw, nh) = (m.size[0] as usize, m.size[1] as usize);
    let clamp = m.extend > 0;
    let mut rgba = vec![0.0f32; 4 * nw * nh * l];
    let mut depth_mm = vec![0.0f32; nw * nh * l];
    // Rows y0.. of layer k into `crows` (RGBA) and `drows` (depth).
    let rows = |k: usize, y0: usize, crows: &mut [f32], drows: &mut [f32]| {
        for (r, (crow, drow)) in crows.chunks_mut(4 * nw).zip(drows.chunks_mut(nw)).enumerate() {
            let y = y0 + r;
            for x in 0..nw {
                let q = m.source_at(x as f64 + 0.5, y as f64 + 0.5);
                let (fx, fy) = (q[0] - 0.5, q[1] - 0.5);
                let (bx, by) = (fx.floor(), fy.floor());
                let (ax, ay) = (fx - bx, fy - by);
                let mut c = [0.0f64; 4];
                let (mut best, mut z) = (-1.0f64, 0.0f32);
                for (dx, dy, wt) in [(0i64, 0i64, (1.0 - ax) * (1.0 - ay)), (1, 0, ax * (1.0 - ay)), (0, 1, (1.0 - ax) * ay), (1, 1, ax * ay)] {
                    let (mut sx, mut sy) = (bx as i64 + dx, by as i64 + dy);
                    if clamp {
                        sx = sx.clamp(0, w as i64 - 1);
                        sy = sy.clamp(0, h as i64 - 1);
                    } else if sx < 0 || sy < 0 || sx >= w as i64 || sy >= h as i64 {
                        continue;
                    }
                    let i = k * w * h + sy as usize * w + sx as usize;
                    let s = &p.rgba[4 * i..4 * i + 4];
                    for (a, &b) in c.iter_mut().zip(s) {
                        *a += wt * b as f64;
                    }
                    if wt > best && s.iter().any(|&v| v > 0.0) {
                        best = wt;
                        z = p.depth_mm[i];
                    }
                }
                for (a, &b) in crow[4 * x..4 * x + 4].iter_mut().zip(&c) {
                    *a = b as f32;
                }
                drow[x] = z;
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(nh).max(1);
    let per = nh.div_ceil(threads);
    for (k, (cl, dl)) in rgba.chunks_mut(4 * nw * nh).zip(depth_mm.chunks_mut(nw * nh)).enumerate() {
        std::thread::scope(|sc| {
            for (t, (c, d)) in cl.chunks_mut(4 * nw * per).zip(dl.chunks_mut(nw * per)).enumerate() {
                let rows = &rows;
                sc.spawn(move || rows(k, t * per, c, d));
            }
        });
    }
    DepthPlateImage { width: nw as u32, height: nh as u32, layers: p.layers, rgba, depth_mm }
}

// The shot's lens state of a rig: focused at infinity with the sensor plane where that focus puts it, without lens.walls, lens.barrel, and lens.hood.
fn rest_rig(rig: &Rig) -> Result<Rig, Error> {
    let mut raw = serde_json::to_value(rig).map_err(|e| Error::new(format!("depthOfField: {e}")))?;
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(1e9);
    raw["sensor"]["z"] = serde_json::json!("auto");
    // The walls, the barrel, and the hood take no part in the paraxial values of the shot, and the walls the barrel derived for the rig's focus would not fit the gaps at infinity, so they are left out of this lens state.
    if let Some(lens) = raw.get_mut("lens").and_then(|l| l.as_object_mut()) {
        for k in ["walls", "barrel", "hood"] {
            lens.remove(k);
        }
    }
    Rig::from_value(&raw).map_err(|e| Error::new(format!("depthOfField: {e}")))
}

// The focus distance (sensor.focusDistanceMm, from the first surface vertex) that focuses a rig document on a plate depth (from the plate camera center, as dof_frame measures it), in mm.
// The document is taken before normalization, so a sensor.z of "auto" moves the sensor plane with the focus; the plate camera keeps its distance in front of the sensor plane, so its distance to the first vertex follows the focus, and the focus is found by fixed point iteration on that distance.
// A depth that is not finite or not positive, or that lies inside the lens, gives 1e9 (infinity).
pub fn focus_for_depth(doc: &serde_json::Value, depth_mm: f64) -> Result<f64, Error> {
    if !depth_mm.is_finite() || depth_mm <= 0.0 || depth_mm >= 1e9 {
        return Ok(1e9);
    }
    let shot = dof_shot(&Rig::from_value(doc).map_err(|e| Error::new(format!("depthOfField: {e}")))?)?;
    let mut raw = doc.clone();
    if !raw.get("sensor").is_some_and(serde_json::Value::is_object) {
        raw["sensor"] = serde_json::json!({});
    }
    let mut focus = depth_mm;
    for _ in 0..32 {
        raw["sensor"]["focusDistanceMm"] = serde_json::json!(focus);
        let at = Rig::from_value(&raw).map_err(|e| Error::new(format!("depthOfField: {e}")))?;
        // The distance from the plate camera center to the first vertex at this focus (dof_frame: focus_depth = focus + z_cam - first vertex z).
        let offset = at.sensor.z.mm() - shot.anchor_mm - at.lens.surfaces[0].vz();
        let next = depth_mm - offset;
        if next <= 0.0 {
            return Ok(1e9);
        }
        let done = (next - focus).abs() <= 1e-9 * depth_mm;
        focus = next;
        if done {
            break;
        }
    }
    Ok(focus)
}

// The focal lengths in mm that relate the frame of a rig to directions from the plate camera center, at 550 nm in the horizontal section.
// efl is the lens's x z section efl focused at infinity, focus is the lateral magnification at the focus distance times that distance from the plate camera center (efl times 1 + m for a thin lens), and plate is the plate camera's horizontal focal length (depthOfField.plateFocalMm, else efl).
// A frame point x mm from the center sees an object on the plane in focus at the direction of slope x / focus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameFocal {
    pub efl_mm: f64,
    pub focus_mm: f64,
    pub plate_mm: f64,
}

// The frame focal lengths of a rig document before normalization (a sensor.z of "auto" moves with the focus).
// A focus at or past 1e8 mm gives the lens's efl at that focus as the focus focal length.
pub fn frame_focal(doc: &serde_json::Value) -> Result<FrameFocal, Error> {
    let rig = Rig::from_value(doc).map_err(|e| Error::new(format!("depthOfField: {e}")))?;
    let shot = dof_shot(&rig)?;
    let mut bare = rig.clone();
    bare.depth_of_field.plate_focal_mm = 0.0;
    let efl = dof_shot(&bare)?.plate_focal_mm;
    let lens = &rig.lens;
    let para = paraxial_trace(lens, DOF_CENTER_LAMBDA_NM)?;
    let focus = rig.sensor.focus_distance_mm;
    let focus_mm = if !focus.is_finite() || focus >= 1e8 {
        para.efl_x.abs()
    } else {
        // A paraxial ray from the axial object point at the focus distance in front of the first vertex: the lateral magnification is its slope in object space over its slope in image space.
        let n = lensed_core::trace::medium_indices(lens, DOF_CENTER_LAMBDA_NM)?;
        let slope = 1e-3;
        let out = lensed_core::sensor::paraxial_segment(&lens.surfaces, &n, 0, lens.surfaces.len(), focus * slope, slope, lensed_core::sensor::Section::X);
        if out.nu.abs() < 1e-15 {
            return Err(Error::new("depthOfField: the plane in focus has no image".to_string()));
        }
        let m = (slope / out.nu).abs();
        // The distance from the plate camera center to the plane in focus, as dof_frame measures it.
        let z_cam = rig.sensor.z.mm() - shot.anchor_mm;
        let depth = focus + z_cam - lens.surfaces[0].vz();
        m * depth
    };
    Ok(FrameFocal { efl_mm: efl, focus_mm, plate_mm: shot.plate_focal_mm })
}

// The sizes of a render: output and plate pixels, and the share of the frame the plate extends past each edge.
// The depth of field sections of the last packs, by crate::incremental::depth_of_field_key with the texture images stamped, the frame size, the plate size, and the overscan's bits.
pub type SectionCache = crate::incremental::Recent<(Rig, [u32; 2], [u32; 2], u64), scene::DepthOfField>;

// The direction maps of depthOfField.compensateDistortion of the last packs, by crate::incremental::depth_of_field_key, the frame size, the plate size, the overscan's bits, and the plate's extension.
pub type DistortionCache = crate::incremental::Recent<(Rig, [u32; 2], [u32; 2], u64, u32), std::sync::Arc<DofDistortion>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DofGeometry {
    pub out: [u32; 2],
    pub plate: [u32; 2],
    pub overscan: f64,
}

// The depth of field section of a frame of a normalized rig in a shot.
// The plate covers the frame plus the overscan on each side: fx is the plate's pixels per unit slope across from the horizontal focal length and the sensor width, fy down from the vertical focal length and the sensor height.
// A desqueezed frame (sensor.height = width * rows / cols * squeeze, sources.plateSqueeze) gets plate pixels square in angle, a squeezed frame plate pixels squeeze times as wide as tall in angle.
// blur_slope and band_slope are the larger of the two sections' thin lens blur rates in output pixels across, each section's blur taken as an angle on the x z section's scale.
pub fn dof_frame(rig: &Rig, shot: &DofShot, g: &DofGeometry) -> Result<scene::DepthOfField, Error> {
    let lens = &rig.lens;
    let para = paraxial_trace(lens, DOF_CENTER_LAMBDA_NM)?;
    let iris_scale = lens_iris_scale(lens, &para, rig.iris.f_number);
    let sensor_z = rig.sensor.z.mm();
    let efl = para.efl.abs();
    let space = rig.working_space();
    let traced = wavelength_samples(rig.render.wavelengths as usize);
    let weights = spectral_rgb_weights(&traced, space);
    let mut lambdas = traced.clone();
    lambdas.push(DOF_CENTER_LAMBDA_NM);
    let wave_center = (lambdas.len() - 1) as u32;
    let codes = encode_encounters(&encounter_sequence(lens, None)?);
    let waves: Vec<f32> = lambdas.iter().map(|&l| l as f32).collect();
    let (sw, sh) = (rig.sensor.width, rig.sensor.height);
    let ow = g.out[0];
    let [pw, ph] = g.plate;
    let span = 1.0 + 2.0 * g.overscan;
    let fx = shot.plate_focal_mm * pw as f64 / (sw * span);
    let fy = shot.plate_focal_mm * shot.plate_squeeze * ph as f64 / (sh * span);
    let px_per_mm = ow as f64 / sw;
    let zep = para.entrance_pupil_z;
    // The plate camera center keeps its distance in front of the sensor plane.
    let z_cam = sensor_z - shot.anchor_mm;
    let focus_depth = rig.sensor.focus_distance_mm + z_cam - lens.surfaces[0].vz();
    let aperture = 2.0 * para.entrance_pupil_radius * iris_scale;
    let aperture_x = 2.0 * para.entrance_pupil_radius_x * iris_scale;
    let efl_x = para.efl_x.abs();
    // The thin lens blur rate of each section in output pixels across: the y z section's blur on the sensor is taken to its angle by its efl and back to the sensor by the x z section's.
    let blur_x = 0.5 * aperture_x * efl_x * focus_depth / ((focus_depth - efl_x).abs().max(1e-9) * 1000.0) * px_per_mm;
    let blur_y = 0.5 * aperture * efl * focus_depth / ((focus_depth - efl).abs().max(1e-9) * 1000.0) * px_per_mm * (efl_x / efl);
    let blur_slope = blur_x.max(blur_y);
    let band_slope = shot.band_slope_per_mm * px_per_mm;
    let d = &rig.depth_of_field;
    Ok(scene::DepthOfField {
        full: d.mode == "full",
        node_px: d.node_px,
        pupil_samples: d.pupil_samples,
        max_conv_radius_px: d.max_conv_radius_px,
        exact_threshold: d.exact_threshold,
        exact_blur_px: d.exact_blur_px,
        compensate_vignetting: d.compensate_vignetting,
        flat_nodes: if d.quality == "preview" { DOF_FLAT_NODES_PREVIEW } else { DOF_FLAT_NODES_X },
        sensor_width_mm: sw,
        sensor_height_mm: sh,
        weights,
        wave_center,
        surfaces: Blob(pack_surfaces(lens)),
        media: Blob(pack_media(lens, &lambdas)?),
        encounters: Blob(crate::bytes::u32_bytes(&codes)),
        waves: Blob(crate::bytes::f32_bytes(&waves)),
        lens_info: Blob(pack_lens_info(lens, lambdas.len(), sensor_z)),
        lambdas,
        efl,
        entrance_pupil_z: zep,
        entrance_pupil_z_x: para.entrance_pupil_z_x,
        entrance_pupil_radius: para.entrance_pupil_radius * iris_scale,
        reach: DOF_PUPIL_REACH * para.entrance_pupil_radius * iris_scale,
        sensor_z,
        front_z: dof_front_z(&lens.surfaces[0]),
        iris_scale,
        iris_rotation: rig.iris.rotation,
        iris_roundness: rig.iris.roundness,
        iris_blades: rig.iris.blades,
        fx,
        fy,
        cx: 0.5 * pw as f64,
        cy: 0.5 * ph as f64,
        plate_per_out: pw as f64 / (ow as f64 * span),
        focus_q: 1000.0 / focus_depth.max(1e-9),
        blur_slope,
        band_dq: d.band_px / band_slope,
        anchor_dz: zep - z_cam,
        luma: *space.luma(),
        dust: None,
    })
}

// The layered plate of a scene input as packed: inverse depth from each pixel's depth along the axis in mm (0 where the depth is not finite or not positive, which is infinity; -1 where the pixel holds neither light nor coverage).
pub fn depth_plate(p: &DepthPlateImage) -> Result<DepthPlate, Error> {
    let n = (p.width * p.height * p.layers) as usize;
    if p.layers == 0 || p.layers > 3 {
        return Err(Error::new(format!("depthOfField: the plate must have 1 to 3 layers, got {}", p.layers)));
    }
    if p.rgba.len() != 4 * n || p.depth_mm.len() != n {
        return Err(Error::new("depthOfField: the plate's RGBA and depth do not match its size and layers"));
    }
    let inv_z: Vec<f32> = (0..n)
        .map(|i| {
            let c = &p.rgba[4 * i..4 * i + 4];
            if !c.iter().any(|&v| v > 0.0) {
                -1.0
            } else if p.depth_mm[i].is_finite() && p.depth_mm[i] > 0.0 {
                1000.0 / p.depth_mm[i]
            } else {
                0.0
            }
        })
        .collect();
    Ok(DepthPlate { width: p.width, height: p.height, layers: p.layers, rgba: SharedBlob::new(crate::bytes::f32_bytes(&p.rgba)), inv_z: SharedBlob::new(crate::bytes::f32_bytes(&inv_z)) })
}

// The plate of depthOfField.useDepth off: the layers of `p` composited premultiplied front over back into one layer, every pixel at `depth_mm` from the plate camera center.
pub fn flat_plate(p: &DepthPlateImage, depth_mm: f64) -> DepthPlateImage {
    let n = (p.width * p.height) as usize;
    let mut rgba = vec![0.0f32; 4 * n];
    let layers = (p.layers as usize).min(p.rgba.len() / (4 * n.max(1)));
    for i in 0..n {
        let mut transmit = 1.0f32;
        for l in 0..layers {
            let c = &p.rgba[4 * (l * n + i)..4 * (l * n + i) + 4];
            for k in 0..4 {
                rgba[4 * i + k] += transmit * c[k];
            }
            transmit *= (1.0 - c[3]).clamp(0.0, 1.0);
        }
    }
    DepthPlateImage { width: p.width, height: p.height, layers: 1, rgba, depth_mm: vec![depth_mm as f32; n] }
}

// Texels per side of level 0 of each contamination screen.
pub const DOF_DUST_SIZE: usize = 2048;

// The rig's dust specks and scratches on the front and rear elements (crate::stages::contamination::model) as intensity transmission screens, or None when the rig has neither.
// A speck is an opaque disc and a scratch a strip of amplitude transmission 1 - strength, each with its coverage of a texel; water drops, smudges, and haze, which bend light rather than block it, are left out.
pub fn dof_dust(rig: &Rig, images: &crate::TextureImages) -> Result<Option<scene::DofDust>, Error> {
    let Some(m) = crate::stages::contamination::model(rig, images)? else { return Ok(None) };
    let n = DOF_DUST_SIZE;
    let specks = (0..m.disc_count).any(|k| m.disc_drop[k] == 0 && m.discs[4 * k + 2] > 0.0);
    let lines = m.seg_count > 0 && m.segs.iter().take(8 * m.seg_count).skip(4).step_by(8).any(|&hw| hw > 0.0);
    if !specks && !lines {
        return Ok(None);
    }
    let clamp01 = |x: f64| x.clamp(0.0, 1.0);
    let mut tex = vec![1.0f32; 2 * n * n];
    let mut half = [0.0f64; 2];
    for (e, h) in half.iter_mut().enumerate() {
        let c = m.geometry.elements[e].clear_radius_uv();
        *h = c;
        let texel = 2.0 * c / n as f64;
        let plane = &mut tex[e * n * n..(e + 1) * n * n];
        let mut stamp = |u0: f64, u1: f64, v0: f64, v1: f64, f: &dyn Fn(f64, f64) -> f64| {
            let x0 = ((u0 + c) / texel).floor().max(0.0) as usize;
            let x1 = ((u1 + c) / texel).ceil().min(n as f64) as usize;
            let y0 = ((c - v1) / texel).floor().max(0.0) as usize;
            let y1 = ((c - v0) / texel).ceil().min(n as f64) as usize;
            for y in y0..y1 {
                let v = c - (y as f64 + 0.5) * texel;
                for x in x0..x1 {
                    let u = -c + (x as f64 + 0.5) * texel;
                    plane[y * n + x] *= f(u, v) as f32;
                }
            }
        };
        for k in 0..m.disc_count {
            if m.disc_element[k] as usize != e || m.disc_drop[k] != 0 {
                continue;
            }
            let (du, dv, rr) = (m.discs[4 * k] as f64, m.discs[4 * k + 1] as f64, m.discs[4 * k + 2] as f64);
            if rr <= 0.0 {
                continue;
            }
            // A speck under half a texel is drawn as a disc of half a texel with the same blocked area.
            let re = rr.max(0.5 * texel);
            let kk = (rr / re) * (rr / re);
            stamp(du - re - texel, du + re + texel, dv - re - texel, dv + re + texel, &|u, v| 1.0 - kk * clamp01((re - (u - du).hypot(v - dv)) / texel + 0.5));
        }
        for k in 0..m.seg_count {
            let sg = &m.segs[8 * k..8 * k + 8];
            if sg[6] as usize != e || sg[4] <= 0.0 {
                continue;
            }
            let (a0, b0, a1, b1, hw, st) = (sg[0] as f64, sg[1] as f64, sg[2] as f64, sg[3] as f64, sg[4] as f64, sg[5] as f64);
            let he = hw.max(0.5 * texel);
            let pad = he + texel;
            stamp(a0.min(a1) - pad, a0.max(a1) + pad, b0.min(b1) - pad, b0.max(b1) + pad, &|u, v| {
                let (dx, dy) = (a1 - a0, b1 - b0);
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 0.0 { clamp01(((u - a0) * dx + (v - b0) * dy) / l2) } else { 0.0 };
                let d = (u - a0 - t * dx).hypot(v - b0 - t * dy);
                let cov = (hw / he) * clamp01((he - d) / texel + 0.5);
                // Amplitude transmission 1 - strength inside the scratch is intensity (1 - strength)^2.
                1.0 - cov * st * (2.0 - st)
            });
        }
    }
    // Box filtered pyramids, the front's then the rear's.
    let mut pyramid = Vec::with_capacity(2 * n * n * 4 / 3 + 8);
    for e in 0..2 {
        let mut level = tex[e * n * n..(e + 1) * n * n].to_vec();
        let mut w = n;
        loop {
            pyramid.extend_from_slice(&level);
            if w == 1 {
                break;
            }
            let h = w / 2;
            level = (0..h * h).map(|i| {
                let (x, y) = (i % h, i / h);
                0.25 * (level[2 * y * w + 2 * x] + level[2 * y * w + 2 * x + 1] + level[(2 * y + 1) * w + 2 * x] + level[(2 * y + 1) * w + 2 * x + 1])
            }).collect();
            w = h;
        }
    }
    Ok(Some(scene::DofDust {
        size: n as u32,
        front_radius_mm: m.geometry.elements[0].pupil_radius_mm,
        front_half: half[0],
        rear_radius_mm: m.geometry.elements[1].pupil_radius_mm,
        rear_half: half[1],
        screens: SharedBlob::new(crate::bytes::f32_bytes(&pyramid)),
    }))
}
