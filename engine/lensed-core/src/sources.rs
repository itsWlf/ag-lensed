//! Source extraction: reduces a plate or a world position pass to a list of emitters (core/sources.js).
//! Threshold is inclusive, components are 4 connected, the centroid is unweighted, and emitters are ranked by luminance times solid angle.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::color::{luminance, WorkingSpace};
use crate::rig::{Rig, AUTO_FOCUS_LAMBDA_NM};
use crate::sensor::{image_scale, paraxial_trace, ParaxialError};
use crate::util::{hypot2, hypot3};

/// An image with interleaved channels, three or more per pixel, row 0 at the top.
#[derive(Debug, Clone, Copy)]
pub struct ImageView<'a> {
    pub width: usize,
    pub height: usize,
    pub data: &'a [f32],
}

impl ImageView<'_> {
    fn channels(&self) -> Result<usize, SourceError> {
        let n = self.width * self.height;
        if n == 0 || !self.data.len().is_multiple_of(n) || self.data.len() / n < 3 {
            return Err(SourceError("image: data must hold at least three channels per pixel".into()));
        }
        Ok(self.data.len() / n)
    }
}

/// The value a plate's positive infinity reads as: 65504, the largest finite half float (IEEE 754 binary16), the OpenFX plugin's value (docs/INPUTS.md, Plate values).
pub const PLATE_POSITIVE_INFINITY: f32 = 65504.0;

/// A plate value as every reader takes it: NaN and negative infinity read as 0, positive infinity as PLATE_POSITIVE_INFINITY (docs/INPUTS.md, Plate values).
pub fn plate_value(v: f32) -> f64 {
    if v.is_finite() {
        v as f64
    } else if v == f32::INFINITY {
        PLATE_POSITIVE_INFINITY as f64
    } else {
        0.0
    }
}

/// A value of a depth of field layer (its color, alpha, or depth) as the readers take it: a value that is not finite reads as 0, as the OpenFX plugin reads its depth layers (docs/INPUTS.md, Plate values).
pub fn depth_layer_value(v: f32) -> f64 {
    if v.is_finite() {
        v as f64
    } else {
        0.0
    }
}

/// Errors of source extraction.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceError(pub String);

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SourceError {}

impl From<ParaxialError> for SourceError {
    fn from(e: ParaxialError) -> Self {
        SourceError(e.to_string())
    }
}

/// An emitter (docs/ENGINE.md, Scene): a direction toward the scene in the camera frame, a distance, linear radiance, and an angular radius.
/// Emitters extracted from a plate also carry the fields after `angular_radius`.
/// `track_id`, `light_path`, and `manual_index` name the source across frames for its flicker (flicker::flicker_source_key), and `flicker_gain` is the gain flicker::flicker_emitters applied to its radiance.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Emitter {
    pub dir: [f64; 3],
    /// Distance in millimeters; None is a parallel bundle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
    pub radiance: [f64; 3],
    /// Half the apparent size in radians.
    pub angular_radius: f64,
    /// Centroid [col, row] in continuous pixel coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_count: Option<usize>,
    /// Pixel bounding box [colMin, rowMin, colMax, rowMax], edges of the first and last pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[usize; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_frame: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<u64>,
    /// True for a source the tracker carries off the plate (track::TrackedEmitter, `carried` in core/track.js); its light is on the plate or off the frame, so it draws no disk of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried: bool,
    /// The USD path of the light an emitter came from (scene_lights); renderers ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flicker_gain: Option<f64>,
    /// The emitter's spectrum (spectra::SPECTRUM_PRESETS), None for the smooth fit of its RGB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spectrum: Option<String>,
}

// The 4 connected components of a mask: per component its pixel indices in visiting order, and per pixel the index of its component or -1.
struct Components {
    list: Vec<Vec<usize>>,
    label: Vec<i64>,
}

// Labels 4 connected components of a mask.
fn components(mask: &[bool], width: usize, height: usize) -> Components {
    let mut label = vec![-1i64; width * height];
    let mut queue = vec![0usize; width * height];
    let mut out: Vec<Vec<usize>> = vec![];
    for start in 0..mask.len() {
        if !mask[start] || label[start] >= 0 {
            continue;
        }
        let id = out.len() as i64;
        let mut pixels = vec![];
        let (mut head, mut tail) = (0, 0);
        queue[tail] = start;
        tail += 1;
        label[start] = id;
        while head < tail {
            let p = queue[head];
            head += 1;
            pixels.push(p);
            let x = p % width;
            let y = p / width;
            let visit = |q: usize, label: &mut Vec<i64>, queue: &mut Vec<usize>, tail: &mut usize| {
                if mask[q] && label[q] < 0 {
                    label[q] = id;
                    queue[*tail] = q;
                    *tail += 1;
                }
            };
            if x > 0 {
                visit(p - 1, &mut label, &mut queue, &mut tail);
            }
            if x + 1 < width {
                visit(p + 1, &mut label, &mut queue, &mut tail);
            }
            if y > 0 {
                visit(p - width, &mut label, &mut queue, &mut tail);
            }
            if y + 1 < height {
                visit(p + width, &mut label, &mut queue, &mut tail);
            }
        }
        out.push(pixels);
    }
    Components { list: out, label }
}

// Pinhole camera for a plate covering the full sensor, with the image scale of the rig for sources at one distance (sensor::image_scale): across in x and down in y.
// bellows is across times down over eflX times efl, and a source's radiance is its plate value times bellows.
struct Pinhole {
    efl: f64,
    efl_x: f64,
    bellows: f64,
    sensor_w: f64,
    sensor_h: f64,
    width: f64,
    height: f64,
    pw: f64,
    ph: f64,
}

impl Pinhole {
    fn new(rig: &Rig, width: usize, height: usize, distance_mm: f64) -> Result<Self, SourceError> {
        let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
        let [across, down] = image_scale(rig, Some(distance_mm))?;
        Ok(Pinhole {
            efl: down,
            efl_x: across,
            bellows: ((across * down) / (para.efl_x * para.efl)).abs(),
            sensor_w: rig.sensor.width,
            sensor_h: rig.sensor.height,
            width: width as f64,
            height: height as f64,
            pw: rig.sensor.width / width as f64,
            ph: rig.sensor.height / height as f64,
        })
    }

    fn sensor_at(&self, col: f64, row: f64) -> [f64; 2] {
        [(0.5 - col / self.width) * self.sensor_w, (row / self.height - 0.5) * self.sensor_h]
    }

    fn dir_at(&self, x: f64, y: f64) -> [f64; 3] {
        let u = x / self.efl_x;
        let v = y / self.efl;
        let l = hypot3(u, v, 1.0);
        [-u / l, -v / l, -1.0 / l]
    }

    fn pixel_solid_angle(&self, x: f64, y: f64) -> f64 {
        let u = x / self.efl_x;
        let v = y / self.efl;
        let q = 1.0 + u * u + v * v;
        (self.pw * self.ph) / ((self.efl_x * self.efl).abs() * q * q.sqrt())
    }

    // A plate value as a radiance: the value times the bellows factor, the value itself when the factor is 1.
    fn radiance(&self, v: [f64; 3]) -> [f64; 3] {
        if self.bellows == 1.0 {
            v
        } else {
            [v[0] * self.bellows, v[1] * self.bellows, v[2] * self.bellows]
        }
    }
}

/// Points per ring when measuring the fraction of a ring inside the plate.
pub const RING_SAMPLES: usize = 90;

// Circle fit by algebraic least squares (Kasa 1976) on centered coordinates; None for fewer than three or collinear points.
fn fit_circle(xs: &[f64], ys: &[f64]) -> Option<(f64, f64, f64)> {
    let n = xs.len();
    if n < 3 {
        return None;
    }
    let mx = xs.iter().sum::<f64>() / n as f64;
    let my = ys.iter().sum::<f64>() / n as f64;
    let (mut sxx, mut sxy, mut syy, mut sxz, mut syz, mut sz) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for i in 0..n {
        let x = xs[i] - mx;
        let y = ys[i] - my;
        let z = x * x + y * y;
        sxx += x * x;
        sxy += x * y;
        syy += y * y;
        sxz += x * z;
        syz += y * z;
        sz += z;
    }
    let det = sxx * syy - sxy * sxy;
    if !(det.abs() > 1e-12 * (sxx + syy) * (sxx + syy)) {
        return None;
    }
    let d = (-sxz * syy + syz * sxy) / det;
    let e = (-syz * sxx + sxz * sxy) / det;
    let f = -sz / n as f64;
    let r2 = (d * d + e * e) / 4.0 - f;
    if !(r2 > 0.0) {
        return None;
    }
    Some((mx - d / 2.0, my - e / 2.0, r2.sqrt()))
}

struct EdgeEstimate {
    col: f64,
    row: f64,
    area: f64,
    hidden_fraction: f64,
    // No circle fits the outline, edgeEstimate's `unmeasured` in core/sources.js.
    unmeasured: bool,
}

// Edge rule (docs/EDGE.md): a component touching the plate edge is taken as a disk clipped by the plate.
#[allow(clippy::too_many_arguments)]
fn edge_estimate(
    pixels: &[usize],
    width: usize,
    height: usize,
    col: f64,
    row: f64,
    overscan: f64,
    in_component: impl Fn(usize) -> bool,
) -> Option<EdgeEstimate> {
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (width as i64, -1i64, height as i64, -1i64);
    let mut xs = vec![];
    let mut ys = vec![];
    for &p in pixels {
        let x = p % width;
        let y = p / width;
        min_x = min_x.min(x as i64);
        max_x = max_x.max(x as i64);
        min_y = min_y.min(y as i64);
        max_y = max_y.max(y as i64);
        if (x > 0 && !in_component(p - 1))
            || (x + 1 < width && !in_component(p + 1))
            || (y > 0 && !in_component(p - width))
            || (y + 1 < height && !in_component(p + width))
        {
            xs.push(x as f64 + 0.5);
            ys.push(y as f64 + 0.5);
        }
    }
    let left = min_x == 0;
    let right = max_x == width as i64 - 1;
    let top = min_y == 0;
    let bottom = max_y == height as i64 - 1;
    if !left && !right && !top && !bottom {
        return None;
    }
    let count = pixels.len() as f64;
    let Some((fcx, fcy, fr)) = fit_circle(&xs, &ys) else {
        return Some(EdgeEstimate { col, row, area: count, hidden_fraction: 0.0, unmeasured: true });
    };
    let (w, h) = (width as f64, height as f64);
    let mut c = col;
    let mut r = row;
    if left != right {
        c = if left { (-overscan * w).max(col.min(fcx)) } else { (w + overscan * w).min(col.max(fcx)) };
    }
    if top != bottom {
        r = if top { (-overscan * h).max(row.min(fcy)) } else { (h + overscan * h).min(row.max(fcy)) };
    }
    let mut reach = 0.0f64;
    for i in 0..xs.len() {
        reach = reach.max(hypot2(xs[i] - c, ys[i] - r));
    }
    let radius = fr.min(reach) + 0.5;
    let area = count.max(std::f64::consts::PI * radius * radius);
    Some(EdgeEstimate { col: c, row: r, area, hidden_fraction: 1.0 - count / area, unmeasured: false })
}

// Fraction of the circle of radius rho around (cx, cy) inside the plate, at least one sample's worth.
fn ring_inside(cx: f64, cy: f64, rho: f64, width: f64, height: f64) -> f64 {
    let mut inside = 0;
    for k in 0..RING_SAMPLES {
        let a = ((k as f64 + 0.5) / RING_SAMPLES as f64) * 2.0 * std::f64::consts::PI;
        let x = cx + rho * a.cos();
        let y = cy + rho * a.sin();
        if x >= 0.0 && x <= width && y >= 0.0 && y <= height {
            inside += 1;
        }
    }
    inside.max(1) as f64 / RING_SAMPLES as f64
}

struct Placed {
    dir: [f64; 3],
    distance_mm: f64,
}

fn emitters_from_components(
    components: &Components,
    image: &ImageView,
    rig: &Rig,
    cam: &Pinhole,
    place: impl Fn(&[usize], f64, f64) -> Option<Placed>,
    extrapolate: bool,
) -> Result<Vec<Emitter>, SourceError> {
    let ch = image.channels()?;
    let w = image.width;
    let h = image.height;
    let data = image.data;
    let px = |p: usize, c: usize| plate_value(data[p * ch + c]);
    let (comps, owner) = (&components.list, &components.label);
    let mut list: Vec<(f64, Emitter)> = vec![];
    for (index, pixels) in comps.iter().enumerate() {
        if pixels.len() < rig.sources.min_pixels as usize {
            continue;
        }
        let (mut sx, mut sy, mut omega) = (0.0, 0.0, 0.0);
        let mut power = [0.0; 3];
        let mut bbox = [w, h, 0, 0];
        for &p in pixels {
            let x = p % w;
            let y = p / w;
            bbox[0] = bbox[0].min(x);
            bbox[1] = bbox[1].min(y);
            bbox[2] = bbox[2].max(x + 1);
            bbox[3] = bbox[3].max(y + 1);
            sx += x as f64 + 0.5;
            sy += y as f64 + 0.5;
            let [mx, my] = cam.sensor_at(x as f64 + 0.5, y as f64 + 0.5);
            let o = cam.pixel_solid_angle(mx, my);
            omega += o;
            for c in 0..3 {
                power[c] += px(p, c) * o;
            }
        }
        let n = pixels.len() as f64;
        let mut col = sx / n;
        let mut row = sy / n;
        let edge = edge_estimate(pixels, w, h, col, row, rig.sources.overscan, |q| owner[q] == index as i64);
        // With extrapolation an unmeasured edge component is dropped, as emittersFromComponents in core/sources.js.
        if extrapolate && edge.as_ref().is_some_and(|e| e.unmeasured) {
            continue;
        }
        let mut radiance = cam.radiance([power[0] / omega, power[1] / omega, power[2] / omega]);
        let mut omega_out = omega;
        let mut hidden_fraction = 0.0;
        if let (Some(e), true) = (&edge, extrapolate) {
            col = e.col;
            row = e.row;
            hidden_fraction = e.hidden_fraction;
            omega_out = omega * (e.area / n);
            let mut ring: HashMap<i64, f64> = HashMap::new();
            let mut sum = [0.0; 3];
            let mut weight = 0.0;
            for &p in pixels {
                let x = p % w;
                let y = p / w;
                let bin = hypot2(x as f64 + 0.5 - col, y as f64 + 0.5 - row).floor() as i64;
                let f = *ring.entry(bin).or_insert_with(|| ring_inside(col, row, bin as f64 + 0.5, w as f64, h as f64));
                let [mx, my] = cam.sensor_at(x as f64 + 0.5, y as f64 + 0.5);
                let o = cam.pixel_solid_angle(mx, my) / f;
                weight += o;
                for c in 0..3 {
                    sum[c] += px(p, c) * o;
                }
            }
            radiance = cam.radiance([sum[0] / weight, sum[1] / weight, sum[2] / weight]);
        }
        let Some(placed) = place(pixels, col, row) else { continue };
        let in_frame = field_position(&placed.dir, rig, cam.efl, cam.efl_x).in_frame;
        let rank = if edge.is_some() && extrapolate { luminance(radiance, WorkingSpace::Rec709) * omega_out } else { luminance(power, WorkingSpace::Rec709) };
        list.push((
            rank,
            Emitter {
                dir: placed.dir,
                distance_mm: Some(placed.distance_mm),
                radiance,
                angular_radius: (omega_out / std::f64::consts::PI).sqrt(),
                pixel: Some([col, row]),
                pixel_count: Some(pixels.len()),
                bbox: Some(bbox),
                in_frame: Some(in_frame),
                edge: Some(edge.is_some()),
                hidden_fraction: Some(hidden_fraction),
                ..Default::default()
            },
        ));
    }
    // Stable sort, brightest first, as Array.prototype.sort with b.power - a.power.
    list.sort_by(|a, b| {
        let d = b.0 - a.0;
        if d > 0.0 {
            std::cmp::Ordering::Greater
        } else if d < 0.0 {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    });
    list.truncate(rig.sources.max_emitters as usize);
    // sources.gain scales the radiance of every source taken from the plate; the threshold, the size, and the order by power are the plate's own.
    let gain = rig.sources.gain;
    Ok(list
        .into_iter()
        .map(|(_, mut e)| {
            if gain != 1.0 {
                e.radiance = [e.radiance[0] * gain, e.radiance[1] * gain, e.radiance[2] * gain];
            }
            e
        })
        .collect())
}

/// The emitter of a disk of `radius_px` pixels around continuous plate pixel (col, row) of a plate of width by height pixels covering the full sensor, of the given linear plate value (`platePixelEmitter`): the direction of its center through a pinhole of the image scale at sources.assumedDistanceMm (sensor::image_scale), the angular radius of the disk's solid angle there, and the value as a radiance (the plate value times across times down over eflX times efl).
pub fn plate_pixel_emitter(rig: &Rig, width: usize, height: usize, col: f64, row: f64, radius_px: f64, radiance: [f64; 3]) -> Result<Emitter, SourceError> {
    let cam = Pinhole::new(rig, width, height, rig.sources.assumed_distance_mm)?;
    let [x, y] = cam.sensor_at(col, row);
    let omega = std::f64::consts::PI * radius_px * radius_px * cam.pixel_solid_angle(x, y);
    Ok(Emitter {
        dir: cam.dir_at(x, y),
        distance_mm: Some(rig.sources.assumed_distance_mm),
        radiance: cam.radiance(radiance),
        angular_radius: (omega / std::f64::consts::PI).sqrt(),
        ..Default::default()
    })
}

/// The sources of a host's Plate + 3D choice (`mergeSceneSources`): the scene's emitters, and each plate emitter that lies further than `radius_deg` beyond the disk of every scene emitter.
/// A plate emitter within `radius_deg` plus a scene emitter's angular radius of its direction is the same light, which draws once, from the scene; the plate's emitters come first, in their order, then the scene's.
pub fn merge_scene_sources(plate: Vec<Emitter>, scene: Vec<Emitter>, radius_deg: f64) -> Vec<Emitter> {
    let plate_dirs: Vec<[f64; 3]> = plate.iter().map(|e| e.dir).collect();
    let lights: Vec<([f64; 3], f64)> = scene.iter().map(|e| (e.dir, e.angular_radius)).collect();
    let keep = scene_source_keeps(&plate_dirs, &lights, radius_deg);
    let mut out: Vec<Emitter> = plate.into_iter().zip(keep).filter(|(_, k)| *k).map(|(e, _)| e).collect();
    out.extend(scene);
    out
}

/// Which plate emitters merge_scene_sources keeps, from the plate emitters' directions and each scene emitter's direction and angular radius: true for a plate emitter that lies further than `radius_deg` beyond the disk of every scene emitter.
pub fn scene_source_keeps(plate_dirs: &[[f64; 3]], scene: &[([f64; 3], f64)], radius_deg: f64) -> Vec<bool> {
    let unit = |d: &[f64; 3]| {
        let n = hypot3(d[0], d[1], d[2]);
        let n = if n > 0.0 { n } else { 1.0 };
        [d[0] / n, d[1] / n, d[2] / n]
    };
    let lights: Vec<([f64; 3], f64)> = scene.iter().map(|(dir, radius)| (unit(dir), radius_deg.to_radians() + radius)).collect();
    plate_dirs
        .iter()
        .map(|dir| {
            let u = unit(dir);
            !lights.iter().any(|(d, reach)| (d[0] * u[0] + d[1] * u[1] + d[2] * u[2]).clamp(-1.0, 1.0).acos() <= *reach)
        })
        .collect()
}

/// Where a direction falls on the frame through a pinhole of the rig's image scale (`fieldPosition`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldPosition {
    /// Image point [x, y] in mm, inverted as on the physical sensor; None at or behind the lens plane.
    pub sensor: Option<[f64; 2]>,
    /// Horizontal and vertical angles in degrees.
    pub deg: [f64; 2],
    /// Angle from the axis in degrees.
    pub field_deg: f64,
    pub in_frame: bool,
    pub in_overscan: bool,
}

/// Where a unit direction falls on the frame, with the image scale efl (down) and eflX (across) of sensor::image_scale.
pub fn field_position(dir: &[f64; 3], rig: &Rig, efl: f64, efl_x: f64) -> FieldPosition {
    field_position_of(dir, efl, efl_x, [rig.sensor.width, rig.sensor.height], rig.sources.overscan)
}

/// field_position for a sensor of `sensor` mm (width, height) and sources.overscan `overscan`.
pub fn field_position_of(dir: &[f64; 3], efl: f64, efl_x: f64, sensor: [f64; 2], overscan: f64) -> FieldPosition {
    let to_deg = 180.0 / std::f64::consts::PI;
    let deg = [dir[0].atan2(-dir[2]) * to_deg, dir[1].atan2(-dir[2]) * to_deg];
    let field_deg = (-dir[2] / hypot3(dir[0], dir[1], dir[2])).clamp(-1.0, 1.0).acos() * to_deg;
    if !(dir[2] < 0.0) {
        return FieldPosition { sensor: None, deg, field_deg, in_frame: false, in_overscan: false };
    }
    let x = (efl_x * dir[0]) / dir[2];
    let y = (efl * dir[1]) / dir[2];
    let hw = 0.5 * sensor[0];
    let hh = 0.5 * sensor[1];
    let o = overscan;
    FieldPosition {
        sensor: Some([x, y]),
        deg,
        field_deg,
        in_frame: x.abs() <= hw && y.abs() <= hh,
        in_overscan: x.abs() <= hw + o * sensor[0] && y.abs() <= hh + o * sensor[1],
    }
}

/// field_position with the image scale of the rig for a source at sources.assumedDistanceMm (sensor::image_scale).
pub fn field_position_for_rig(dir: &[f64; 3], rig: &Rig) -> Result<FieldPosition, ParaxialError> {
    let [across, down] = image_scale(rig, Some(rig.sources.assumed_distance_mm))?;
    Ok(field_position(dir, rig, down, across))
}

// The pixels whose Rec. 709 luminance is at or above the threshold, rows computed across the available cores; each pixel depends only on its own value.
fn threshold_mask(colors: &ImageView, threshold: f64) -> Result<Vec<bool>, SourceError> {
    let ch = colors.channels()?;
    let w = colors.width;
    let d = colors.data;
    let mut mask = vec![false; w * colors.height];
    crate::bands::for_rows(&mut mask, w, |y, row| {
        for (x, on) in row.iter_mut().enumerate() {
            let p = y * w + x;
            *on = luminance([plate_value(d[p * ch]), plate_value(d[p * ch + 1]), plate_value(d[p * ch + 2])], WorkingSpace::Rec709) >= threshold;
        }
    });
    Ok(mask)
}

/// Extracts emitters from a linear RGB plate (`emittersFromLuminance`) for a normalized rig.
/// Components touching the plate edge follow the edge rule: the disk center may lie outside the plate, the solid angle grows by disk area over visible pixels, and radiance is ring weighted.
pub fn emitters_from_luminance(image: &ImageView, rig: &Rig) -> Result<Vec<Emitter>, SourceError> {
    let distance = rig.sources.assumed_distance_mm;
    let cam = Pinhole::new(rig, image.width, image.height, distance)?;
    let mask = threshold_mask(image, rig.sources.threshold)?;
    let comps = components(&mask, image.width, image.height);
    emitters_from_components(
        &comps,
        image,
        rig,
        &cam,
        |_, col, row| {
            let [x, y] = cam.sensor_at(col, row);
            Some(Placed { dir: cam.dir_at(x, y), distance_mm: distance })
        },
        true,
    )
}

// Column vector layout keeps translation in elements 3, 7, 11; row vector layout (USD, Maya) in 12, 13, 14.
pub(crate) fn to_column_vector_matrix(m: &[f64; 16]) -> [f64; 16] {
    let col_t = m[3].abs() + m[7].abs() + m[11].abs();
    let row_t = m[12].abs() + m[13].abs() + m[14].abs();
    if row_t > 0.0 && col_t == 0.0 {
        return [m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14], m[3], m[7], m[11], m[15]];
    }
    *m
}

pub(crate) fn invert_affine(m: &[f64; 16]) -> Result<[f64; 16], SourceError> {
    let [a, b, c, tx, d, e, f, ty, g, h, i, tz, ..] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if det == 0.0 {
        return Err(SourceError("cameraToWorld: matrix is singular".into()));
    }
    let r = [
        (e * i - f * h) / det,
        (c * h - b * i) / det,
        (b * f - c * e) / det,
        (f * g - d * i) / det,
        (a * i - c * g) / det,
        (c * d - a * f) / det,
        (d * h - e * g) / det,
        (b * g - a * h) / det,
        (a * e - b * d) / det,
    ];
    Ok([
        r[0],
        r[1],
        r[2],
        -(r[0] * tx + r[1] * ty + r[2] * tz),
        r[3],
        r[4],
        r[5],
        -(r[3] * tx + r[4] * ty + r[5] * tz),
        r[6],
        r[7],
        r[8],
        -(r[6] * tx + r[7] * ty + r[8] * tz),
        0.0,
        0.0,
        0.0,
        1.0,
    ])
}

/// Extracts emitters from a world space position pass and a linear RGB color pass of the same size (`emittersFromPositions`).
/// `camera_to_world` is a 4x4 row major array in either layout; direction and distance come from the mean camera space position of each component, scaled by camera.sceneUnitToMm.
/// Components touching the plate edge are flagged but not extrapolated.
pub fn emitters_from_positions(positions: &ImageView, colors: &ImageView, camera_to_world: &[f64; 16], rig: &Rig) -> Result<Vec<Emitter>, SourceError> {
    if positions.width != colors.width || positions.height != colors.height {
        return Err(SourceError("emittersFromPositions: positions and colors must have the same size".into()));
    }
    let cam = Pinhole::new(rig, colors.width, colors.height, rig.sources.assumed_distance_mm)?;
    let m = invert_affine(&to_column_vector_matrix(camera_to_world))?;
    let pch = positions.channels()?;
    let pd = positions.data;
    let mut mask = threshold_mask(colors, rig.sources.threshold)?;
    for (p, on) in mask.iter_mut().enumerate() {
        if *on && !(pd[p * pch].is_finite() && pd[p * pch + 1].is_finite() && pd[p * pch + 2].is_finite()) {
            *on = false;
        }
    }
    let comps = components(&mask, colors.width, colors.height);
    let k = rig.camera.scene_unit_to_mm;
    emitters_from_components(
        &comps,
        colors,
        rig,
        &cam,
        |pixels, _, _| {
            let (mut cx, mut cy, mut cz) = (0.0, 0.0, 0.0);
            for &p in pixels {
                let x = pd[p * pch] as f64;
                let y = pd[p * pch + 1] as f64;
                let z = pd[p * pch + 2] as f64;
                cx += m[0] * x + m[1] * y + m[2] * z + m[3];
                cy += m[4] * x + m[5] * y + m[6] * z + m[7];
                cz += m[8] * x + m[9] * y + m[10] * z + m[11];
            }
            let n = pixels.len() as f64;
            cx = (cx / n) * k;
            cy = (cy / n) * k;
            cz = (cz / n) * k;
            let dist = hypot3(cx, cy, cz);
            if !(dist > 0.0) {
                return None;
            }
            Some(Placed { dir: [cx / dist, cy / dist, cz / dist], distance_mm: dist })
        },
        false,
    )
}

/// The paraxial entrance pupil position of the y z section behind the first surface vertex, in mm: where a 3D scene's camera center sits in the lens frame (fromEntrancePupil in core/sources.js).
pub fn entrance_pupil_offset(rig: &Rig) -> Result<f64, SourceError> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM).map_err(|e| SourceError(format!("entrance pupil: {e:?}")))?;
    Ok(para.entrance_pupil_z - rig.lens.surfaces[0].vertex_z.unwrap_or(0.0))
}

/// Emitters of a 3D scene measured from the camera's center, moved to the lens frame, fromEntrancePupil in core/sources.js: each emitter at distance d along dir from the entrance pupil is at d * dir + [0, 0, z] from the first vertex, z from entrance_pupil_offset.
/// Emitters without a finite distance are unchanged.
pub fn from_entrance_pupil(emitters: &mut [Emitter], rig: &Rig) -> Result<(), SourceError> {
    let z = entrance_pupil_offset(rig)?;
    if !z.is_finite() || z == 0.0 {
        return Ok(());
    }
    for e in emitters.iter_mut() {
        let Some(d) = e.distance_mm else { continue };
        if !(d > 0.0) || !d.is_finite() {
            continue;
        }
        let p = [e.dir[0] * d, e.dir[1] * d, e.dir[2] * d + z];
        let n = hypot3(p[0], p[1], p[2]);
        if !(n > 0.0) {
            continue;
        }
        e.dir = [p[0] / n, p[1] / n, p[2] / n];
        e.distance_mm = Some(n);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The threshold mask on one thread, pixel after pixel.
    fn serial_mask(colors: &ImageView, threshold: f64) -> Vec<bool> {
        let ch = colors.channels().unwrap();
        let d = colors.data;
        (0..colors.width * colors.height)
            .map(|p| luminance([plate_value(d[p * ch]), plate_value(d[p * ch + 1]), plate_value(d[p * ch + 2])], WorkingSpace::Rec709) >= threshold)
            .collect()
    }

    #[test]
    fn emitters_from_luminance_match_the_serial_mask() {
        let (w, h) = (320, 180);
        let mut rig = Rig::default_normalized();
        rig.sources.threshold = 4.0;
        for ch in [3, 4] {
            // A dim gradient with bright discs, some touching the edge, and values right at the threshold.
            let mut data: Vec<f32> = (0..w * h).flat_map(|p| [(p % w) as f32 / w as f32, (p / w) as f32 / h as f32, 0.2, 1.0][..ch].to_vec()).collect();
            for (cx, cy, r, v) in
                [(40.0, 30.0, 6.0, 20.0), (319.0, 90.0, 9.0, 8.0), (160.0, 0.0, 4.0, 50.0), (200.0, 120.0, 3.0, 4.0), (90.0, 150.0, 12.0, 5.0)]
            {
                for y in 0..h {
                    for x in 0..w {
                        if (x as f64 - cx).hypot(y as f64 - cy) <= r {
                            data[(y * w + x) * ch..(y * w + x) * ch + 3].copy_from_slice(&[v, v, v]);
                        }
                    }
                }
            }
            let view = ImageView { width: w, height: h, data: &data };
            let mask = threshold_mask(&view, rig.sources.threshold).unwrap();
            assert_eq!(mask, serial_mask(&view, rig.sources.threshold));
            assert!(mask.iter().any(|&m| m));
            let distance = rig.sources.assumed_distance_mm;
            let cam = Pinhole::new(&rig, w, h, distance).unwrap();
            let place = |_: &[usize], col: f64, row: f64| {
                let [x, y] = cam.sensor_at(col, row);
                Some(Placed { dir: cam.dir_at(x, y), distance_mm: distance })
            };
            let serial = emitters_from_components(&components(&serial_mask(&view, rig.sources.threshold), w, h), &view, &rig, &cam, place, true).unwrap();
            let ours = emitters_from_luminance(&view, &rig).unwrap();
            assert!(ours.len() >= 4, "{} sources", ours.len());
            assert_eq!(ours, serial);
        }
    }
    #[test]
    fn plate_values_follow_the_rule_for_values_that_are_not_finite() {
        let (w, h) = (64, 48);
        let mut rig = Rig::default_normalized();
        rig.sources.threshold = 1.0;
        let mut data = vec![0.05f32; w * h * 3];
        for y in 10..16 {
            for x in 10..16 {
                data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[10.0, 10.0, 10.0]);
            }
        }
        let mut zeroed = data.clone();
        // A NaN component inside the disc, lone NaN and negative infinite pixels away from it, and a lone positive infinite pixel, which is a source.
        data[(12 * w + 12) * 3 + 1] = f32::NAN;
        zeroed[(12 * w + 12) * 3 + 1] = 0.0;
        for (x, y, v, read) in [(40, 30, f32::INFINITY, PLATE_POSITIVE_INFINITY), (50, 20, f32::NEG_INFINITY, 0.0), (30, 40, f32::NAN, 0.0)] {
            data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[v, v, v]);
            zeroed[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[read, read, read]);
        }
        rig.sources.min_pixels = 1;
        let ours = emitters_from_luminance(&ImageView { width: w, height: h, data: &data }, &rig).unwrap();
        let expected = emitters_from_luminance(&ImageView { width: w, height: h, data: &zeroed }, &rig).unwrap();
        assert_eq!(ours.len(), 2);
        assert_eq!((plate_value(f32::INFINITY), plate_value(f32::NEG_INFINITY), plate_value(f32::NAN), plate_value(-2.5)), (65504.0, 0.0, 0.0, -2.5));
        assert!(ours[0].radiance.iter().all(|v| v.is_finite()));
        assert_eq!(ours, expected);
    }
}
