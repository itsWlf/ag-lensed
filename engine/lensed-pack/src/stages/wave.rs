// The wave images of the emitters: each emitter's image as the diffraction pattern of a pupil built from rays traced through the prescription (lensed_core::wave), drawn into the primary layer in place of the direct path's meshes while PackOptions::wave is set (kernels/wave.wgsl).
// The pack plans each image (lensed_core::wave::wave_plan: the traced rays, the pupil's phase, and the sampling), and the engine renders the plans on the GPU (kernels/wave_render.wgsl).
//
// Per emitter that draws a disk (not a scene light, and not a plate source while the plate is the primary image):
// - The image is planned on a frame of the traced image (the extent of the emitter's traced rays at the middle wavelength, widened by the radius of the source's own image) and WAVE_REACH_PIXELS on each side, so the plan takes the largest reach the largest grid affords; the frame drawn is then the traced image and that reach on each side, beyond which the image holds no light.
// - The image is planned at the frame's wavelengths, each weighted by the emitter's spectrum and the Rec. 709 weights of the wavelength, with the radiance's largest channel set to 1.
// - An emitter with an angular radius is the sum of its points' images. The pattern is taken as the same over the source's own extent, which makes that sum the point image spread over the source's geometric image, a disc of radius efl tan(angularRadius).
// - The layer value is the image times omega cos(theta) efl^2 / pupil area, the light a unit radiance source of the emitter's solid angle sends through the entrance pupil per unit of entrance irradiance (meshes::prepare_emitter), times the radiance's largest channel, the gain of the direct path, and the direct path's coating transmission at the emitter's field angle.
// - The gain is the direct path's without the starburst's share (primary_gain): the wave image holds the diffracted light, and the starburst of an emitter with a wave image draws only the far field the image leaves out (stages::starburst), at the fade returned per emitter.
// - The fade is pi w / (lambda d) per mm on the sensor at 550 nm, w the plan's edge smoothing width in the pupil plane and d the pupil plane's distance to the sensor: in focus the smoothed edge keeps K(u)^2 of the far field at the sensor radius r, u the fade times r, K the smoothing's frequency response (kernels/starburst.wgsl).
// - The frame is on the sensor's pixel grid: its pixels are the layer's pixels until WAVE_MAX_SIZE pixels a side, beyond which a pixel of the image covers several of the layer's.
// - The edges, the area, and the distance returned with the fade are those of the plan's outline (lensed_core::wave::WavePlan::outline and d): the starburst draws the far field of that outline, the traced pupil with the cuts of the hood, the rims, and the walls.
// - The radius and the centroid returned with the fade are those of the traced image, the distance from its centroid within which 95 percent of its rays land (and of an extended source's image): the starburst spreads the far field over that footprint, as the edges of a defocused image diffract.
//
// The plans are kept between packs by the prescription, the frame's wavelengths and pixel grid, and the emitter's place, size, and color.

use std::f64::consts::PI;
use std::sync::Arc;

use lensed_core::color::{spectral_rgb_weights, WorkingSpace};
use lensed_core::energy::primary_gain;
use lensed_core::spectra::emitter_spectrum_weights;
use lensed_core::wave::{readout, traced_spots, wave_plan, WaveMethod, WaveOptions};
use lensed_core::{paraxial_trace, Emitter};

use crate::bytes::{f32_bytes, padded16};
use crate::meshes::{from_plate, POINT_SOURCE_RADIUS_PIXELS};
use crate::optics::{direct_transmission, iris_scale_of};
use crate::scene::{self, Blob, SharedBlob};
use crate::stages::StageContext;
use crate::Error;

// Samples per side of the pupil grid at most and rays per side of the entrance grid of a wave image.
pub const WAVE_GRID: usize = 4096;
pub const WAVE_RAYS: usize = 161;
// Pixels per side of a wave image at most, and at least.
pub const WAVE_MAX_SIZE: usize = 1024;
pub const WAVE_MIN_SIZE: usize = 16;
// Pixels of the layer the planned frame reaches past the traced image on each side, up to WAVE_MAX_SIZE in all.
pub const WAVE_REACH_PIXELS: f64 = 512.0;
// Wave plans kept between packs.
pub const WAVE_KEPT: usize = 64;
// Floats per quad: center x, y and half width in mm, the image's side in pixels, and the color scale r, g, b, 0.
pub const QUAD_FLOATS: usize = 8;
// The share of the traced rays the image radius of the far field holds (stages::starburst).
pub const RADIUS_SHARE: f64 = 0.95;
// Bytes of a pass's parameters, the Pass struct of kernels/wave_render.wgsl.
pub const PASS_BYTES: usize = 112;

// A kept wave plan: what it was planned of, the plan as the engine reads it, and its frame.
struct Kept {
    key: String,
    plan: scene::WavePlan,
    center: [f64; 2],
    half: f64,
    far: WaveFar,
}

// The wave plans of the last packs, the latest first.
#[derive(Default)]
pub struct WaveCache {
    kept: Vec<Kept>,
}

// What the starburst needs of an emitter's wave image to draw its far field (pack): the fade of the image's edge per mm on the sensor, the radius and the centroid of its traced image in mm, the distance from the pupil plane to the sensor in mm, the traced pupil's area in square mm, and its edges (far_edges).
#[derive(Clone, Debug)]
pub struct WaveFar {
    pub fade: f64,
    pub radius: f64,
    pub centroid: [f64; 2],
    pub d: f64,
    pub area: f64,
    pub edges: Arc<Vec<[f64; 4]>>,
}

// The edges of a traced pupil's outline (lensed_core::wave::WavePlan::outline, counterclockwise, with its corners) as the far field draws them: per edge its outward normal at its middle (x, y), its length in mm, and the angle its normal turns along it in radians.
// At a corner an edge's normal is its own; at a smooth point it is the mean of the normals of the edges that meet there, so the edges of a smooth curve turn their normals as the curve does and a straight edge turns 0.
// Returns the edges and the outline's area in square mm.
pub fn far_edges(points: &[[f64; 2]], corners: &[bool]) -> (Vec<[f64; 4]>, f64) {
    let n = points.len();
    if n < 3 {
        return (vec![], 0.0);
    }
    let area = 0.5 * (0..n).map(|k| { let (a, b) = (points[k], points[(k + 1) % n]); a[0] * b[1] - b[0] * a[1] }).sum::<f64>();
    // The outward normal of edge k of a counterclockwise outline, (e.y, -e.x) for the edge e.
    let normal = |k: usize| { let (a, b) = (points[k % n], points[(k + 1) % n]); (a[0] - b[0]).atan2(b[1] - a[1]) };
    // The difference of two angles, in (-pi, pi].
    let turn = |from: f64, to: f64| { let t = (to - from).rem_euclid(2.0 * PI); if t > PI { t - 2.0 * PI } else { t } };
    let edges = (0..n)
        .map(|k| {
            let (a, b) = (points[k], points[(k + 1) % n]);
            let own = normal(k);
            let start = if corners[k] { own } else { own + 0.5 * turn(own, normal(k + n - 1)) };
            let end = if corners[(k + 1) % n] { own } else { own + 0.5 * turn(own, normal(k + 1)) };
            let middle = start + 0.5 * turn(start, end);
            [middle.cos(), middle.sin(), (b[0] - a[0]).hypot(b[1] - a[1]), turn(start, end).abs()]
        })
        .collect();
    (edges, area)
}

// Per emitter, its WaveFar, None for an emitter without a wave image.
pub type WaveFades = Vec<Option<WaveFar>>;

// True for an emitter the wave stage draws: one the direct path would draw a disk for (meshes::path_meshes).
pub fn draws(e: &Emitter, plate_primary: bool) -> bool {
    e.dir[2] < 0.0 && e.radiance.iter().any(|&v| v > 0.0) && e.light_path.is_none() && !(plate_primary && from_plate(e))
}

// A plan packed for kernels/wave_render.wgsl, with the image spread over a disc of `spread` pixels for an extended source (0 for a point).
pub fn plan_section(plan: &lensed_core::wave::WavePlan, spread: f64) -> scene::WavePlan {
    let n = plan.grid;
    let single = plan.method == WaveMethod::Single;
    let passes = plan
        .passes
        .iter()
        .map(|pass| {
            let rd = readout(plan, pass);
            // The intensity scale: a summed sample carries its share of the pixel, and the inverse transform's 1 / n^2 on the field is 1 / n^4 on the intensity.
            let share = if rd.points == 0 { (rd.pitch * rd.pitch) / (rd.px * rd.px) } else { 1.0 };
            let inverse = if single { 1.0 } else { 1.0 / (n as f64).powi(4) };
            let mut bytes = Vec::with_capacity(PASS_BYTES);
            for w in [n as u32, plan.out as u32, single as u32, rd.points as u32] {
                bytes.extend(w.to_le_bytes());
            }
            let triangles = (pass.vertices.len() / 3) as u32;
            let floats = [plan.dx, n as f64 / 2.0, rd.chirp, plan.ramp_stop, rd.scale, rd.bx, rd.by, rd.gain * share * inverse, rd.kk_bin, plan.stop_sd];
            for v in floats {
                bytes.extend((v as f32).to_le_bytes());
            }
            bytes.extend(triangles.to_le_bytes());
            bytes.extend((spread as f32).to_le_bytes());
            for v in [pass.weight[0], pass.weight[1], pass.weight[2], 0.0, plan.iris[0], plan.iris[1], plan.iris[2], plan.iris[3]] {
                bytes.extend((v as f32).to_le_bytes());
            }
            for v in [plan.ramp, 0.0, 0.0, 0.0] {
                bytes.extend((v as f32).to_le_bytes());
            }
            let mut vertices = Vec::with_capacity(pass.vertices.len() * 28);
            for v in &pass.vertices {
                for x in [v[0] / plan.dx, v[1] / plan.dx, v[2], v[3], v[4], v[5], v[6]] {
                    vertices.extend((x as f32).to_le_bytes());
                }
            }
            scene::WavePlanPass { params: Blob(bytes), vertices: SharedBlob(Arc::new(vertices)) }
        })
        .collect();
    scene::WavePlan { out: plan.out as u32, grid: n as u32, method: single as u32, spread: spread as f32, passes }
}

// The wave section of the frame, or None when no emitter draws one, and per emitter of ctx the fade of its wave image's edge, None for an emitter without one.
pub fn pack(ctx: &StageContext, cache: &mut WaveCache, plate_primary: bool) -> Result<(Option<scene::Wave>, WaveFades), Error> {
    let rig = ctx.rig;
    let para = paraxial_trace(&rig.lens, lensed_core::rig::AUTO_FOCUS_LAMBDA_NM)?;
    let efl = para.efl.abs();
    let iris_scale = iris_scale_of(rig)?;
    let pupil_area = para.entrance_pupil_radius * para.entrance_pupil_radius * lensed_core::iris_area(&rig.iris, iris_scale);
    let (cols, rows) = (ctx.layer_size[0] as f64, ctx.layer_size[1] as f64);
    let pitch = [rig.sensor.width / cols, rig.sensor.height / rows];
    let pixel_area = pitch[0] * pitch[1];
    let pixel_pitch = pixel_area.sqrt();
    let rgb_weights = spectral_rgb_weights(ctx.lambdas, WorkingSpace::Rec709);
    let gain = primary_gain(None, rig.glare.enabled.then_some([rig.glare.gain, rig.glare.fraction, rig.glare.veil]));
    let mut fades: WaveFades = vec![None; ctx.emitters.len()];
    let rig_key = format!(
        "{}|{}|{:?}|{:?}|{:?}",
        serde_json::to_string(&rig.lens).map_err(|e| Error::new(e.to_string()))?,
        serde_json::to_string(&rig.iris).map_err(|e| Error::new(e.to_string()))?,
        [rig.sensor.z.mm(), rig.sensor.width, rig.sensor.height],
        ctx.layer_size,
        ctx.lambdas
    );
    let mut quads: Vec<f32> = vec![];
    let mut images: Vec<scene::WavePlan> = vec![];
    for (index, e) in ctx.emitters.iter().enumerate() {
        if !draws(e, plate_primary) {
            continue;
        }
        let peak = e.radiance[0].max(e.radiance[1]).max(e.radiance[2]);
        let unit = [e.radiance[0] / peak, e.radiance[1] / peak, e.radiance[2] / peak];
        let Some(spectrum) = emitter_spectrum_weights(unit, e.spectrum.as_deref(), ctx.lambdas, WorkingSpace::Rec709) else { continue };
        let source_radius = efl * e.angular_radius.max(0.0).tan();
        let extended = source_radius > pixel_pitch * POINT_SOURCE_RADIUS_PIXELS;
        let key = format!("{rig_key}|{:?}|{:?}|{:?}|{unit:?}|{:?}", e.dir, e.distance_mm, if extended { source_radius } else { 0.0 }, e.spectrum);
        let found = cache.kept.iter().position(|k| k.key == key);
        let at = match found {
            Some(i) => i,
            None => {
                let options = WaveOptions {
                    source_mm: e.distance_mm.map(|d| d * -e.dir[2]).unwrap_or(1e9),
                    field: [e.dir[0] / e.dir[2], e.dir[1] / e.dir[2]],
                    out: WAVE_MIN_SIZE,
                    half_mm: None,
                    center: None,
                    grid: WAVE_GRID,
                    rays: WAVE_RAYS,
                    lambdas: ctx.lambdas.to_vec(),
                    weights: spectrum.iter().zip(&rgb_weights).map(|(s, w)| [s * w[0], s * w[1], s * w[2]]).collect(),
                    method: None,
                    reach_mm: None,
                };
                // The frame from the traced rays at the middle wavelength; an emitter whose rays do not pass draws nothing.
                let Ok(spots) = traced_spots(rig, &WaveOptions { rays: 65, ..options.clone() }, ctx.lambdas[ctx.lambdas.len() / 2]) else { continue };
                if spots.is_empty() {
                    continue;
                }
                let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
                for s in &spots {
                    x0 = x0.min(s[0]);
                    x1 = x1.max(s[0]);
                    y0 = y0.min(s[1]);
                    y1 = y1.max(s[1]);
                }
                let image_half = 0.5 * (x1 - x0).max(y1 - y0) + if extended { source_radius } else { 0.0 };
                // On the pixel grid: an even count of pixels a side about a pixel boundary, the grid's boundaries lying at whole pitches from the sensor's center for an even count of pixels and at half pitches for an odd one.
                let snap = |v: f64, pitch: f64, count: f64| -> f64 {
                    let offset = if count as u64 % 2 == 1 { 0.5 * pitch } else { 0.0 };
                    ((v - offset) / pitch).round() * pitch + offset
                };
                let center = [snap((x0 + x1) / 2.0, pitch[0], cols), snap((y0 + y1) / 2.0, pitch[1], rows)];
                let frame = |half_mm: f64| {
                    let pixels = (2.0 * (half_mm / pixel_pitch).ceil()).max(WAVE_MIN_SIZE as f64) as usize;
                    (pixels.min(WAVE_MAX_SIZE), pixels as f64 * pixel_pitch / 2.0)
                };
                let (size, half) = frame(image_half + WAVE_REACH_PIXELS * pixel_pitch);
                let Ok(mut plan) = wave_plan(rig, &WaveOptions { out: size, half_mm: Some(half), center: Some(center), ..options }) else { continue };
                // The frame drawn: the traced image and the plan's reach on each side.
                let (size, half) = frame(image_half + plan.reach_mm);
                plan.out = size;
                plan.half_mm = half;
                let spread = if extended { source_radius / (2.0 * half / size as f64) } else { 0.0 };
                let fade = PI * plan.ramp / (lensed_core::rig::AUTO_FOCUS_LAMBDA_NM * 1e-6 * plan.d);
                // The traced image's radius: the distance from its centroid within which RADIUS_SHARE of its rays land, so a few strongly aberrated rays do not set it.
                let (cx, cy) = spots.iter().fold((0.0, 0.0), |(x, y), p| (x + p[0], y + p[1]));
                let (cx, cy) = (cx / spots.len() as f64, cy / spots.len() as f64);
                let mut reach_of: Vec<f64> = spots.iter().map(|p| (p[0] - cx).hypot(p[1] - cy)).collect();
                reach_of.sort_by(f64::total_cmp);
                let radius = reach_of[((reach_of.len() - 1) as f64 * RADIUS_SHARE) as usize] + if extended { source_radius } else { 0.0 };
                let (edges, area) = far_edges(&plan.outline, &plan.outline_corners);
                let far = WaveFar { fade, radius, centroid: [cx, cy], d: plan.d, area, edges: Arc::new(edges) };
                cache.kept.insert(0, Kept { key, plan: plan_section(&plan, spread), center, half, far });
                cache.kept.truncate(WAVE_KEPT.max(ctx.emitters.len()));
                0
            }
        };
        // The latest first, so the plans of this frame's emitters outlast the others.
        let k = cache.kept.remove(at);
        // The solid angle of the source: its own for a source with an angular radius, one pixel's for a point (meshes::prepare_emitter).
        let omega = if e.angular_radius > 0.0 { 2.0 * PI * (1.0 - e.angular_radius.cos()) } else { pixel_area / (efl * efl) };
        let theta = (-e.dir[2]).clamp(-1.0, 1.0).acos();
        let level = peak * omega * -e.dir[2] * efl * efl / pupil_area * gain * direct_transmission(rig, theta)?;
        quads.extend([k.center[0] as f32, k.center[1] as f32, k.half as f32, k.plan.out as f32, level as f32, level as f32, level as f32, 0.0]);
        images.push(k.plan.clone());
        fades[index] = Some(k.far.clone());
        cache.kept.insert(0, k);
    }
    if images.is_empty() {
        return Ok((None, fades));
    }
    Ok((Some(scene::Wave {
        params: Blob(padded16(f32_bytes(&[rig.sensor.width as f32, rig.sensor.height as f32, 0.0, 0.0]))),
        quads: Blob(padded16(f32_bytes(&quads))),
        images,
    }), fades))
}
