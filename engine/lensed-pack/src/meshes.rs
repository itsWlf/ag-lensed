// The trace tables of a frame: the path table, the emitter table with the footprint kernels, and the mesh table with its ghost ranges.
//
// Intensity model.
// A cell contributes L * omega * T * (pupil cell area * cos theta / sensor cell area) * efl^2 / A in pixel value units, with A the open iris area in mm^2.
// An emitter with angular radius 0 is given the solid angle of one pixel.
//
// Source footprint.
// An emitter whose primary image radius, the image scale down times tan a, is at most one sensor pixel is a point source.
// Any larger emitter is extended, with a disc kernel or, for an emitter extracted from the plate, the plate kernel of its own texels.
//
// Ghost culling with ghosts.minEnergy.
// A ghost's transfer at a field angle is its peak sensor irradiance over the irradiance its emitter delivers to the entrance pupil, measured on the fine probe of the field table.

use lensed_core::color::{luminance, spectrum_to_rgb, REC709_LUMA};
use lensed_core::cutoff::{field_of_direction, field_window, lands_on_sensor, FieldFit, FieldOfDirection, FieldProbe, ProbeBlock};
use lensed_core::energy::drawn_primary_gain;
use lensed_core::ghosts::{cull_fade, lod_grid_size};
use lensed_core::spectra::emitter_spectrum_weights;
use lensed_core::{Emitter, Rig, WorkingSpace};

use crate::bounds::{place_from, GridPlacer, Placement};
use crate::bytes::{padded_to, Words};
use crate::input::PlateImage;
use crate::optics::{emitter_distance, normalize3};
use crate::scene::MeshRange;
use crate::Error;

// Struct sizes in bytes, matching the WGSL structs.
pub const MESH_BYTES: usize = 48;
pub const EMITTER_BYTES: usize = 48;
pub const KERNEL_BYTES: usize = 96;
pub const PATH_BYTES: usize = 16;

// Smallest size of a buffer the engine grows.
const GROW_MIN_BYTES: usize = 256;

// Footprint floor of a direct path mesh in sensor pixels of area.
pub const FOOTPRINT_FLOOR_PIXELS: f64 = 1.0;

// Image radius in sensor pixels at or below which an emitter is a point source.
pub const POINT_SOURCE_RADIUS_PIXELS: f64 = 1.0;

// Fraction of the radius of an extended source's image through a ghost path that one grid cell of a kept pair may span (path_meshes).
pub const SOURCE_LOD_FRACTION: f64 = 0.25;

// Largest fraction of a kept pair's extent on the sensor one grid cell may span when the source's image sets the grid (path_meshes), 16 cells per side.
pub const SOURCE_LOD_SPAN: f64 = 0.0625;

// SourceKernel.kind values of kernels/ghost_quads.wgsl.
const KIND_POINT: u32 = 0;
const KIND_DISC: u32 = 1;
const KIND_PLATE: u32 = 2;

// A ghost path of the rig with its override settings.
#[derive(Clone, Debug)]
pub struct GhostInfo {
    pub id: String,
    pub path_index: usize,
    pub enabled: bool,
    pub gain: f64,
    pub tint: [f64; 3],
}

// The rig state the meshes read.
pub struct RigState<'a> {
    pub rig: &'a Rig,
    // The exposure in stops ghosts.minEnergy culls at: render.exposure plus the pack's cull headroom.
    pub cull_exposure: f64,
    pub lambdas: &'a [f64],
    pub efl: f64,
    // The image scale [across, down] in mm of a source at sources.assumedDistanceMm (lensed_core::sensor::image_scale), magnitudes.
    pub image_scale: [f64; 2],
    pub pupil_area: f64,
    pub iris_scale: f64,
    pub grid_size: u32,
    // ghosts.culledGridSize capped at grid_size: the grid of the pairs ghosts.minEnergy culls, 0 to drop them.
    pub culled_grid_size: u32,
    pub pixel_area: f64,
    pub pixel_pitch: f64,
    pub ghost_pixel_area: f64,
    pub ghosts: &'a [GhostInfo],
    // spectral_rgb_weights of `lambdas` in Rec. 709.
    pub rgb_weights: Vec<[f64; 3]>,
    // True when the wave stage draws the emitters' direct images (PackOptions::wave), which leaves the direct path out of the paths drawn.
    pub wave: bool,
}

// The emitter, kernel, and mesh tables of a frame.
pub struct MeshTables {
    pub emitters: Vec<u8>,
    pub kernels: Vec<u8>,
    pub meshes: Vec<u8>,
    pub count: u32,
    pub primary: u32,
    // The coarse range [start, end) of the table, as scene::Meshes.
    pub coarse: [u32; 2],
    pub ranges: Vec<MeshRange>,
}

// Path table flag of kernels/ghost_quads.wgsl PATH_WAVY: a wall path off a wall with waviness, laid out as facet cells (kernels/ghost_grid.wgsl).
pub const PATH_WAVY: u32 = 1;

// The PathInfo table: encounter start and count per path, the path's iris edge blur in stop UV (ghost_iris_blur) in word 2, and its flags in word 3.
pub fn path_table(encounters: &[(u32, u32)], blurs: &[f64], flags: &[u32]) -> Vec<u8> {
    let mut w = Words::zeros(encounters.len() * PATH_BYTES / 4);
    for (k, &(start, count)) in encounters.iter().enumerate() {
        w.u(k * 4, start);
        w.u(k * 4 + 1, count);
        w.f(k * 4 + 2, blurs.get(k).copied().unwrap_or(0.0));
        w.u(k * 4 + 3, flags.get(k).copied().unwrap_or(0));
    }
    crate::bytes::padded16(w.bytes())
}

// True when an emitter comes from the plate (pixelCount above 0), so the plate already holds its light.
// A carried emitter (lensed_core::track) comes from a plate too: it is on the plate merged with another source or at the edge, or off the frame, and in every case a disk of its own would draw its light a second time.
pub(crate) fn from_plate(e: &Emitter) -> bool {
    e.pixel_count.is_some_and(|n| n > 0) || e.carried
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

// A footprint kernel (SourceKernel in ghost_quads.wgsl) with the plate fields of an extracted emitter.
struct Kernel {
    kind: u32,
    tilt_a: [f64; 3],
    tilt_b: [f64; 3],
    kappa_lo: [f64; 2],
    kappa_hi: [f64; 2],
    threshold: f64,
    inv_peak: f64,
    scale: f64,
    center: [f64; 2],
    texel: [f64; 2],
    norm: [f64; 3],
    bbox: [f64; 4],
    peak: f64,
    // Radius in sensor mm of the source along its narrowest axis, twice the root of the least eigenvalue of its texels' luminance weighted second moments (a uniform disc of radius R gives R), at most `scale`; 0 for a disc or a point.
    minor: f64,
}

impl Kernel {
    fn point() -> Kernel {
        Kernel {
            kind: KIND_POINT,
            tilt_a: [0.0; 3],
            tilt_b: [0.0; 3],
            kappa_lo: [0.0; 2],
            kappa_hi: [0.0; 2],
            threshold: 0.0,
            inv_peak: 0.0,
            scale: 0.0,
            center: [0.0; 2],
            texel: [0.0; 2],
            norm: [0.0; 3],
            bbox: [0.0; 4],
            peak: 0.0,
            minor: 0.0,
        }
    }
}

// Plate footprint kernel of an emitter extracted from the plate, or None when it has no usable pixels.
// The kernel's units are the sensor mm divided by `scale`, the radius of a disc with the source's area, and its center is the emitter's image point at the image scale (RigState image_scale).
// norm is scale^2 over the integral of each channel over the source in mm^2, the texel sum times the texel area.
fn plate_kernel(e: &Emitter, dir: [f64; 3], s: &RigState, plate: &PlateImage) -> Option<Kernel> {
    let r = s.rig;
    let bbox = e.bbox?;
    let (width, height) = (plate.width as f64, plate.height as f64);
    let ch = (plate.data.len() as f64 / (width * height)).round() as usize;
    let b = [(bbox[0] as f64).floor().max(0.0), (bbox[1] as f64).floor().max(0.0), (bbox[2] as f64).ceil().min(width), (bbox[3] as f64).ceil().min(height)];
    let threshold = r.sources.threshold;
    let mut sum = [0.0f64; 3];
    let mut count = 0usize;
    let mut peak = 0.0f64;
    // Luminance weighted moments of the source's texel positions, in texels.
    let mut m = [0.0f64; 6];
    for y in b[1] as usize..b[3] as usize {
        for x in b[0] as usize..b[2] as usize {
            let o = (y * plate.width as usize + x) * ch;
            let v = [plate.data[o] as f64, plate.data[o + 1] as f64, plate.data[o + 2] as f64];
            let l = luminance(v, WorkingSpace::Rec709);
            if !(l >= threshold) {
                continue;
            }
            count += 1;
            for c in 0..3 {
                sum[c] += v[c];
            }
            peak = peak.max(v[0]).max(v[1]).max(v[2]);
            let (px, py) = (x as f64 - b[0], y as f64 - b[1]);
            m[0] += l;
            m[1] += l * px;
            m[2] += l * py;
            m[3] += l * px * px;
            m[4] += l * px * py;
            m[5] += l * py * py;
        }
    }
    if count == 0 || !(peak > 0.0) {
        return None;
    }
    let texel = [r.sensor.width / width, r.sensor.height / height];
    // The covariance in sensor mm, each texel taken as a uniform box (variance texel^2 / 12 along each axis).
    let (mx, my) = (m[1] / m[0], m[2] / m[0]);
    let cxx = (m[3] / m[0] - mx * mx).max(0.0) * texel[0] * texel[0] + texel[0] * texel[0] / 12.0;
    let cyy = (m[5] / m[0] - my * my).max(0.0) * texel[1] * texel[1] + texel[1] * texel[1] / 12.0;
    let cxy = (m[4] / m[0] - mx * my) * texel[0] * texel[1];
    let least = 0.5 * (cxx + cyy) - (0.25 * (cxx - cyy) * (cxx - cyy) + cxy * cxy).sqrt();
    let texel_area = texel[0] * texel[1];
    let scale = ((count as f64 * texel_area) / std::f64::consts::PI).sqrt();
    let [across, down] = s.image_scale;
    let center = [(across * dir[0]) / dir[2], (down * dir[1]) / dir[2]];
    // The bilinear source reaches half a texel past its box.
    let xs = [(0.5 - (b[0] - 0.5) / width) * r.sensor.width, (0.5 - (b[2] + 0.5) / width) * r.sensor.width];
    let ys = [((b[1] - 0.5) / height - 0.5) * r.sensor.height, ((b[3] + 0.5) / height - 0.5) * r.sensor.height];
    // Direction toward the scene of a sensor point at the image scale, as dir_at in lensed_core::sources.
    let dir_at = |x: f64, y: f64| normalize3([if across == down { -x } else { (-x * down) / across }, -y, -down]);
    Some(Kernel {
        kind: KIND_PLATE,
        tilt_a: dir_at(center[0] + scale, center[1]),
        tilt_b: dir_at(center[0], center[1] + scale),
        threshold,
        inv_peak: 1.0 / peak,
        scale,
        center,
        kappa_lo: [(xs[0].min(xs[1]) - center[0]) / scale, (ys[0].min(ys[1]) - center[1]) / scale],
        kappa_hi: [(xs[0].max(xs[1]) - center[0]) / scale, (ys[0].max(ys[1]) - center[1]) / scale],
        texel,
        norm: sum.map(|v| if v > 0.0 { (scale * scale) / (v * texel_area) } else { 0.0 }),
        bbox: b,
        peak,
        minor: (2.0 * least.max(0.0).sqrt()).min(scale),
    })
}

// Footprint kernel of an emitter with unit direction dir and angular radius a.
// A disc's tilts point at the source points of kernel coordinates (1, 0) and (0, 1): dir turned by a toward two axes perpendicular to it.
fn footprint_kernel(e: &Emitter, dir: [f64; 3], a: f64, s: &RigState, plate: Option<&PlateImage>) -> Kernel {
    if !(s.image_scale[1] * a.tan() > s.pixel_pitch * POINT_SOURCE_RADIUS_PIXELS) {
        return Kernel::point();
    }
    if let Some(p) = plate {
        if from_plate(e) && !e.edge.unwrap_or(false) && e.bbox.is_some() {
            if let Some(own) = plate_kernel(e, dir, s, p) {
                return own;
            }
        }
    }
    let reference = if dir[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let axis_b = normalize3(cross3(dir, reference));
    let axis_a = cross3(axis_b, dir);
    let c = a.cos();
    let sn = a.sin();
    let mut k = Kernel::point();
    k.kind = KIND_DISC;
    k.tilt_a = [0, 1, 2].map(|i| dir[i] * c + axis_a[i] * sn);
    k.tilt_b = [0, 1, 2].map(|i| dir[i] * c + axis_b[i] * sn);
    k.kappa_lo = [-1.0, -1.0];
    k.kappa_hi = [1.0, 1.0];
    k
}

// An emitter ready for the meshes.
#[derive(Clone, Debug)]
struct Prepared {
    index: usize,
    dir: [f64; 3],
    luminance: f64,
    peak_radiance: f64,
    from_plate: bool,
    // A light of a 3D scene (light_path) is a source only: it never draws a disk of its own, plate or no plate.
    scene_light: bool,
    spectrum: Vec<f64>,
    scale: f64,
    footprint: f64,
    field: Option<FieldOfDirection>,
    // Angular radius in radians of the source along its narrowest axis: the disc's radius, the plate kernel's minor radius seen from the lens, 0 for a point.
    source_radius: f64,
}

// One emitter's slots in the emitter and kernel tables, and what its meshes read; `prepared` is None for an emitter that draws nothing (at or behind the lens plane, or black).
#[derive(Clone, Debug)]
pub struct PreparedEmitter {
    pub emitter_words: Vec<u32>,
    pub kernel_words: Vec<u32>,
    prepared: Option<Prepared>,
}

// The probed field bucket at or below an emitter's field angle, None for an emitter that draws nothing.
pub fn emitter_bucket(emitter: &PreparedEmitter) -> Option<i64> {
    emitter.prepared.as_ref().and_then(|e| e.field.as_ref()).map(|f| f.k)
}

// A path the frame draws.
#[derive(Clone, Debug)]
pub struct DrawPath {
    pub path_index: usize,
    pub gain: f64,
    pub tint: [f64; 3],
    pub primary: bool,
    pub id: Option<String>,
    /// A wall path off a wall with waviness (PATH_WAVY), which takes the full grid.
    pub wavy: bool,
}

// Peak sensor irradiance over entrance pupil irradiance of one path at probed field angle k.
// Returns Some(0) when the path is vignetted at that angle and None when it survives but no complete cell does.
pub(crate) fn bucket_irradiance(placer: &mut GridPlacer, k: i64, path_index: usize, iris_radius: f64, peak: f64) -> Result<Option<f64>, Error> {
    let Some(fit) = placer.table.fit(k, path_index, iris_radius)? else { return Ok(Some(0.0)) };
    Ok(fit_irradiance(&fit, iris_radius, peak))
}

// bucket_irradiance of a fit, kept with the fit for the peak fraction it was taken at.
fn fit_irradiance(fit: &FieldFit, iris_radius: f64, peak: f64) -> Option<f64> {
    if let Some((bits, v)) = fit.irradiance.get() {
        if bits == peak.to_bits() {
            return v;
        }
    }
    let v = fit_irradiance_of(fit, iris_radius, peak);
    fit.irradiance.set(Some((peak.to_bits(), v)));
    v
}

fn fit_irradiance_of(fit: &FieldFit, iris_radius: f64, peak: f64) -> Option<f64> {
    // A fit without throughput (a provisional fit before any throughput arrived) has no estimate.
    let tp = fit.throughput.as_ref()?;
    let f = fit.probe.fine.as_ref()?;
    let pass = |i: usize| f.alive[i] && f.stop_radius[i] <= iris_radius && tp[i] > 0.0;
    let mut cells: Vec<(f64, f64)> = vec![];
    let mut total = 0.0;
    for j in 0..f.nt.saturating_sub(1) {
        for i in 0..f.nr.saturating_sub(1) {
            let a = j * f.nr + i;
            let b = a + 1;
            let c = a + f.nr;
            let d = c + 1;
            if !pass(a) || !pass(b) || !pass(c) || !pass(d) {
                continue;
            }
            let flux = 0.25 * (tp[a] + tp[b] + tp[c] + tp[d]) * f.dr * f.dt;
            let area = 0.5 * ((f.sx[d] - f.sx[a]) * (f.sy[c] - f.sy[b]) - (f.sy[d] - f.sy[a]) * (f.sx[c] - f.sx[b])).abs();
            if !(area > 0.0) {
                continue;
            }
            cells.push((flux / area, flux));
            total += flux;
        }
    }
    if cells.is_empty() || !(total > 0.0) {
        return None;
    }
    // The irradiance below which the fraction `peak` of the ghost's flux lies: a peak that ignores the few caustic cells of near zero area.
    cells.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut acc = 0.0;
    let mut value = cells[cells.len() - 1].0;
    for &(irr, flux) in &cells {
        acc += flux;
        if acc >= peak * total {
            value = irr;
            break;
        }
    }
    Some(value)
}

// Brightness of one path for an emitter at field `f`, interpolated between the two probed angles around it.
// It is infinite when a probed angle has a surviving path without an estimate, so the pair is not culled.
fn field_irradiance(placer: &mut GridPlacer, f: &FieldOfDirection, path_index: usize, iris_radius: f64, peak: f64) -> Result<f64, Error> {
    let a = bucket_irradiance(placer, f.k, path_index, iris_radius, peak)?;
    let b = bucket_irradiance(placer, f.k + 1, path_index, iris_radius, peak)?;
    Ok(match (a, b) {
        (Some(a), Some(b)) => a * (1.0 - f.w) + b * f.w,
        _ => f64::INFINITY,
    })
}

// The weight of a ghost pair's meshes on its own grid (cull_fade) for an emitter at field `f`, with `rendered(transfer)` the pair's peak in the ghost layer for a transfer.
// With fade_stops above 0 each of the two probed angles around f gets its weight, 1 where the path survives without an estimate, and the weights are interpolated, so the weight is continuous in the field angle even where a probe sees a path first; with fade_stops 0 the interpolated transfer is compared with the threshold, a switch.
#[allow(clippy::too_many_arguments)]
fn field_cull_weight(
    placer: &mut GridPlacer,
    f: &FieldOfDirection,
    path_index: usize,
    iris_radius: f64,
    peak: f64,
    rendered: &dyn Fn(f64) -> f64,
    min_energy: f64,
    fade_stops: f64,
) -> Result<f64, Error> {
    if !(fade_stops > 0.0) {
        return Ok(cull_fade(rendered(field_irradiance(placer, f, path_index, iris_radius, peak)?), min_energy, 0.0));
    }
    let mut weight = |k: i64| -> Result<f64, Error> {
        Ok(match bucket_irradiance(placer, k, path_index, iris_radius, peak)? {
            Some(t) => cull_fade(rendered(t), min_energy, fade_stops),
            None => 1.0,
        })
    };
    let a = weight(f.k)?;
    let b = weight(f.k + 1)?;
    Ok(a * (1.0 - f.w) + b * f.w)
}

// Prepares emitter `index` for the meshes: its emitter and kernel table slots, its spectrum, scale, and footprint.
pub fn prepare_emitter(s: &RigState, index: usize, e: &Emitter, plate: Option<&PlateImage>) -> PreparedEmitter {
    let lambdas = s.lambdas;
    let wave_count = lambdas.len();
    let mut ew = Words::zeros(EMITTER_BYTES / 4);
    let mut kw = Words::zeros(KERNEL_BYTES / 4);
    let dir = normalize3(e.dir);
    ew.fs(0, &[dir[0], dir[1], dir[2], emitter_distance(e)]);
    let radiance = e.radiance;
    if !(dir[2] < 0.0) || (radiance[0] == 0.0 && radiance[1] == 0.0 && radiance[2] == 0.0) {
        return PreparedEmitter { emitter_words: ew.0, kernel_words: kw.0, prepared: None };
    }
    let a = if e.angular_radius > 0.0 { e.angular_radius } else { 0.0 };
    // Solid angle of a disc of angular radius a, 2 pi (1 - cos a), written as 4 pi sin^2(a / 2).
    let omega = if a > 0.0 { 4.0 * std::f64::consts::PI * (a / 2.0).sin().powi(2) } else { s.pixel_area / (s.efl * s.efl) };
    let image_radius = s.image_scale[1] * a.tan();
    let kernel = footprint_kernel(e, dir, a, s, plate);
    kw.u(0, kernel.kind);
    if kernel.kind != KIND_POINT {
        ew.fs(4, &kernel.tilt_a);
        ew.u(7, 1);
        ew.fs(8, &kernel.tilt_b);
        kw.fs(6, &kernel.kappa_lo);
        kw.fs(8, &kernel.kappa_hi);
    }
    if kernel.kind == KIND_PLATE {
        kw.f(1, kernel.threshold);
        kw.f(2, kernel.inv_peak);
        kw.f(3, kernel.scale);
        kw.fs(4, &kernel.center);
        kw.fs(10, &kernel.texel);
        kw.fs(12, &kernel.norm);
        kw.fs(16, &kernel.bbox);
        kw.fs(20, &REC709_LUMA);
    }
    // The emitter's spectrum (lensed_core::spectra): the smooth fit of its RGB, or a lamp spectrum at the luminance of its RGB.
    let spectrum = emitter_spectrum_weights(radiance, e.spectrum.as_deref(), lambdas, WorkingSpace::Rec709).unwrap_or_else(|| vec![0.0; wave_count]);
    // A lamp spectrum traces to its own color, so the radiance cap takes the largest channel of that color.
    let traced = if e.spectrum.as_deref().is_some_and(|n| n != "smooth") { spectrum_to_rgb(lambdas, &spectrum, WorkingSpace::Rec709) } else { radiance };
    let prepared = Prepared {
        index,
        dir,
        luminance: luminance(radiance, WorkingSpace::Rec709).max(0.0),
        // Largest radiance channel, the base of the radiance cap; a plate kernel scales it by its local value over its peak.
        // The plate peak is the unflickered source's, so it takes the flicker gain the radiance carries.
        peak_radiance: if kernel.kind == KIND_PLATE {
            kernel.peak * e.flicker_gain.unwrap_or(1.0)
        } else {
            0.0f64.max(traced[0]).max(traced[1]).max(traced[2])
        },
        from_plate: from_plate(e),
        scene_light: e.light_path.is_some(),
        spectrum,
        scale: (omega * s.efl * s.efl * -dir[2]) / s.pupil_area,
        footprint: if kernel.kind == KIND_POINT {
            (s.pixel_area * FOOTPRINT_FLOOR_PIXELS).max(std::f64::consts::PI * image_radius * image_radius)
        } else {
            s.pixel_area
        },
        field: field_of_direction(&dir),
        // A sensor offset d at field angle theta turns the direction by at least d cos^2(theta) / scale, the radial rate, with the image scale down.
        source_radius: match kernel.kind {
            KIND_DISC => a,
            KIND_PLATE => (kernel.minor * dir[2] * dir[2]) / s.image_scale[1],
            _ => 0.0,
        },
    };
    PreparedEmitter { emitter_words: ew.0, kernel_words: kw.0, prepared: Some(prepared) }
}

// The paths a frame draws: the direct path when the primary layer is drawn (shown, or read by the bloom), then every enabled reflection ghost when ghosts are shown (render.ghosts) and every enabled wall path, which the barrel layer holds and lens.barrel switches.
pub fn draw_paths(s: &RigState) -> Vec<DrawPath> {
    let r = s.rig;
    let mut paths = vec![];
    if (r.render.primary || r.sensor.bloom.enabled) && !s.wave {
        // The disks lose the energy the starburst and the glare draw elsewhere (drawn_primary_gain, drawnPrimaryGain in core/energy.js).
        paths.push(DrawPath { path_index: 0, gain: drawn_primary_gain(r), tint: [1.0; 3], primary: true, id: None, wavy: false });
    }
    for g in s.ghosts.iter().filter(|g| g.enabled && (r.render.ghosts || lensed_core::ghosts::is_wall_ghost_id(&g.id))) {
        // A wall path "w-n" or "w-n:+m" is wavy when wall n has waviness.
        let wavy =
            g.id.strip_prefix("w-")
                .and_then(|rest| rest.split(':').next()?.parse::<usize>().ok())
                .and_then(|n| r.lens.wall_list().get(n))
                .is_some_and(lensed_core::wallsurface::has_waviness);
        paths.push(DrawPath { path_index: g.path_index, gain: g.gain, tint: g.tint, primary: false, id: Some(g.id.clone()), wavy });
    }
    paths
}

// The mesh words of one (emitter, path) pair: `kept` on the grid `grid_size` (the grid its extent on the sensor asks for, lod_grid_size and ghosts.cellPixels), and `culled` on the coarse grid of culled_grid_size.
// A pair ghosts.minEnergy culls has only culled words, a kept pair only kept words, and a pair within ghosts.cullFadeStops above the threshold both, at weights that sum to one (cull_fade).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairMeshes {
    pub kept: Vec<u32>,
    pub culled: Vec<u32>,
    pub grid_size: u32,
}

// Extent on the sensor of one path at probed field angle k: the longer side of the bounding box of the fit's surviving samples' landing points, in mm; 0 when the path is vignetted there.
fn bucket_extent(placer: &mut GridPlacer, k: i64, path_index: usize, iris_radius: f64) -> Result<f64, Error> {
    let Some(fit) = placer.table.fit(k, path_index, iris_radius)? else { return Ok(0.0) };
    // The extent is kept with the fit.
    if let Some(v) = fit.extent.get() {
        return Ok(v);
    }
    let v = fit_extent(&fit);
    fit.extent.set(Some(v));
    Ok(v)
}

fn fit_extent(fit: &FieldFit) -> f64 {
    let Some(f) = fit.probe.fine.as_ref() else { return 0.0 };
    let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for &i in &fit.live {
        x0 = x0.min(f.sx[i]);
        x1 = x1.max(f.sx[i]);
        y0 = y0.min(f.sy[i]);
        y1 = y1.max(f.sy[i]);
    }
    (x1 - x0).max(y1 - y0)
}

// Extent on the sensor of one path for an emitter at field `f`: the larger of the two probed angles around it.
fn field_extent(placer: &mut GridPlacer, f: &FieldOfDirection, path_index: usize, iris_radius: f64) -> Result<f64, Error> {
    let last = placer.table.last_bucket;
    let mut e = |k: i64| -> Result<f64, Error> {
        if k >= 0 && k <= last + 1 {
            bucket_extent(placer, k, path_index, iris_radius)
        } else {
            Ok(0.0)
        }
    };
    let mid = e(f.k)?.max(e(f.k + 1)?);
    let lo = e(f.k - 1)?.max(mid);
    let hi = mid.max(e(f.k + 2)?);
    Ok(lo * (1.0 - f.w) + hi * f.w)
}

// Source map scale of one path at probed field angle k, in sensor mm per radian of source direction: source_map_scale of its fit against the probe at k + 1, or at k - 1 where k + 1 is vignetted; None when neither gives one.
fn bucket_source_map(placer: &mut GridPlacer, k: i64, path_index: usize, iris_radius: f64) -> Result<Option<f64>, Error> {
    let Some(fit) = placer.table.fit(k, path_index, iris_radius)? else { return Ok(None) };
    let other = match placer.table.fit(k + 1, path_index, iris_radius)? {
        Some(next) => Some(next),
        None => placer.table.fit(k - 1, path_index, iris_radius)?,
    };
    let Some(other) = other else { return Ok(None) };
    // The scale is kept with the fit, for the slope of the probe it was taken against.
    let bits = other.probe.tan.to_bits();
    if let Some((b, v)) = fit.source_map.get() {
        if b == bits {
            return Ok(Some(v).filter(|v| *v > 0.0));
        }
    }
    let v = source_map_scale(&fit, &other.probe).unwrap_or(0.0);
    fit.source_map.set(Some((bits, v)));
    Ok(Some(v).filter(|v| *v > 0.0))
}

// The landing point of fine sample (i, j) of a probe block when it is alive, with row -1 - j the mirror of row j about the meridional plane.
fn block_landing(b: &ProbeBlock, i: i64, j: i64) -> Option<[f64; 2]> {
    let (row, flip) = if j < 0 { (-1 - j, -1.0) } else { (j, 1.0) };
    if i < 0 || i >= b.nr as i64 || row >= b.nt as i64 {
        return None;
    }
    let k = row as usize * b.nr + i as usize;
    b.alive[k].then(|| [b.sx[k], flip * b.sy[k]])
}

// The landing point of entrance plane point (r, t) in a probe block, bilinear over the four samples around it when all four are alive.
fn block_landing_at(b: &ProbeBlock, r: f64, t: f64) -> Option<[f64; 2]> {
    let u = (r - b.r0) / b.dr - 0.5;
    let v = (t - b.t0) / b.dt - 0.5;
    let (i0, j0) = (u.floor(), v.floor());
    let (fu, fv) = (u - i0, v - j0);
    let (i0, j0) = (i0 as i64, j0 as i64);
    let a = block_landing(b, i0, j0)?;
    let c = block_landing(b, i0 + 1, j0)?;
    let d = block_landing(b, i0, j0 + 1)?;
    let e = block_landing(b, i0 + 1, j0 + 1)?;
    Some([0, 1].map(|n| (a[n] * (1.0 - fu) + c[n] * fu) * (1.0 - fv) + (d[n] * (1.0 - fu) + e[n] * fu) * fv))
}

// The derivative of the landing point along one axis of the block's grid at sample (i, j): central where both neighbors are alive, else one sided.
fn block_derivative(b: &ProbeBlock, i: i64, j: i64, di: i64, dj: i64, step: f64) -> Option<[f64; 2]> {
    let x = block_landing(b, i, j)?;
    match (block_landing(b, i + di, j + dj), block_landing(b, i - di, j - dj)) {
        (Some(p), Some(m)) => Some([(p[0] - m[0]) / (2.0 * step), (p[1] - m[1]) / (2.0 * step)]),
        (Some(p), None) => Some([(p[0] - x[0]) / step, (p[1] - x[1]) / step]),
        (None, Some(m)) => Some([(x[0] - m[0]) / step, (x[1] - m[1]) / step]),
        (None, None) => None,
    }
}

// The source map scale of a fit's path in sensor mm per radian of source direction: the first quartile, over the fit's surviving samples, of the smaller singular value of the map from source direction to landing point at the sample's entrance plane point.
// The map's radial column is the landing point's change from the fit's probe to `other`, a probe at another field angle; its sagittal column follows from the lens's rotational symmetry, (J x - (dx/dq) J q) / sin(theta) with J the quarter turn, x the landing point, and q the entrance plane point.
// On the axis the sagittal column is taken as the radial one turned a quarter turn.
// None when no sample gives a map.
fn source_map_scale(fit: &FieldFit, other: &FieldProbe) -> Option<f64> {
    let f = fit.probe.fine.as_ref()?;
    let g = other.fine.as_ref()?;
    let theta = fit.probe.tan.atan();
    let dtheta = other.tan.atan() - theta;
    if !(dtheta.abs() > 1e-9) {
        return None;
    }
    let sin = theta.sin();
    let mut values = Vec::with_capacity(fit.live.len());
    for &k in &fit.live {
        let (i, j) = ((k % f.nr) as i64, (k / f.nr) as i64);
        let (x, q) = ([f.sx[k], f.sy[k]], [f.r[k], f.t[k]]);
        let Some(y) = block_landing_at(g, q[0], q[1]) else { continue };
        let radial = [(y[0] - x[0]) / dtheta, (y[1] - x[1]) / dtheta];
        let sagittal = if sin > 1e-6 {
            let (Some(dr), Some(dt)) = (block_derivative(f, i, j, 1, 0, f.dr), block_derivative(f, i, j, 0, 1, f.dt)) else { continue };
            // J q = (-t, r), so (dx/dq) J q = -t dx/dr + r dx/dt.
            [0, 1].map(|n| ([-x[1], x[0]][n] - (-q[1] * dr[n] + q[0] * dt[n])) / sin)
        } else {
            [-radial[1], radial[0]]
        };
        let a = radial[0] * radial[0] + radial[1] * radial[1];
        let d = sagittal[0] * sagittal[0] + sagittal[1] * sagittal[1];
        let b = radial[0] * sagittal[0] + radial[1] * sagittal[1];
        let least = 0.5 * (a + d) - (0.25 * (a - d) * (a - d) + b * b).sqrt();
        values.push(least.max(0.0).sqrt());
    }
    if values.is_empty() {
        return None;
    }
    values.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
    Some(values[values.len() / 4])
}

// Source map scale of one path for an emitter at field `f`: the smaller of those of the two probed angles around it that give one, 0 when neither does.
fn field_source_map(placer: &mut GridPlacer, f: &FieldOfDirection, path_index: usize, iris_radius: f64) -> Result<f64, Error> {
    let a = bucket_source_map(placer, f.k, path_index, iris_radius)?;
    let b = bucket_source_map(placer, f.k + 1, path_index, iris_radius)?;
    Ok(match (a, b) {
        (Some(a), Some(b)) => a.min(b),
        (Some(v), None) | (None, Some(v)) => v,
        (None, None) => 0.0,
    })
}

// Appends the (bucket, path index) keys of the field probes path_meshes reads for one pair, in the order it first reads them: the field window of its reach test (cutoff::field_window), which holds every bucket its cull weight, extent, and placement read.
pub fn path_probe_keys(placer: &GridPlacer, emitter: &PreparedEmitter, p: &DrawPath, out: &mut Vec<(i64, usize)>) {
    let Some(e) = emitter.prepared.as_ref() else { return };
    let last = placer.table.last_bucket;
    let Some(f) = field_of_direction(&e.dir).filter(|f| f.k <= last) else { return };
    if f.k > 0 {
        out.push((f.k - 1, p.path_index));
    }
    out.push((f.k, p.path_index));
    out.push((f.k + 1, p.path_index));
    if f.k < last {
        out.push((f.k + 2, p.path_index));
    }
}

// The mesh words of one emitter on one drawn path; empty when the path does not land on the sensor at the emitter's field, when it is the direct disk of a plate emitter the plate already holds, when ghosts.minEnergy culls it and culled_grid_size is 0, or when it is vignetted.
// A ghost pair is drawn on the grid its extent asks for at the weight cull_fade gives it, and on the coarse grid of culled_grid_size at the rest of the weight.
// Whether a path lands is tested on its own; buildMeshes tests every drawn path at once and skips an emitter that none of them lands for, which leaves the same meshes.
pub fn path_meshes(s: &RigState, placer: &mut GridPlacer, emitter: &PreparedEmitter, p: &DrawPath, plate_primary: bool) -> Result<PairMeshes, Error> {
    let none = PairMeshes { grid_size: s.grid_size, ..PairMeshes::default() };
    let Some(e) = emitter.prepared.as_ref() else { return Ok(none) };
    let r = s.rig;
    // The path lands when the survivors of any probe of its field window do (cutoff::field_reach for this one path); the window also places the grid below.
    let Some(f) = e.field.as_ref().filter(|f| f.k <= placer.table.last_bucket) else { return Ok(none) };
    let window = field_window(&mut placer.table, f, p.path_index, s.iris_scale)?;
    if !window.iter().any(|fit| lands_on_sensor(fit.as_deref(), f.axis, [r.sensor.width, r.sensor.height], 0.0)) {
        return Ok(none);
    }
    if p.primary && (e.scene_light || (plate_primary && e.from_plate)) {
        return Ok(none);
    }
    let max_tint = p.tint[0].max(p.tint[1]).max(p.tint[2]);
    let mut weight = 1.0;
    if !p.primary && r.ghosts.min_energy > 0.0 {
        let exposure_gain = 2f64.powf(s.cull_exposure);
        let rendered = |transfer: f64| transfer * e.luminance * e.scale * p.gain * max_tint * exposure_gain;
        weight = match &e.field {
            Some(f) => {
                field_cull_weight(placer, f, p.path_index, s.iris_scale, r.ghosts.cull_peak_fraction, &rendered, r.ghosts.min_energy, r.ghosts.cull_fade_stops)?
            }
            None => 1.0,
        };
    }
    let culled_weight = if s.culled_grid_size > 0 { 1.0 - weight } else { 0.0 };
    if weight <= 0.0 && culled_weight <= 0.0 {
        return Ok(none);
    }
    // A wavy wall path takes twice the rig's grid, (gridSize)^2 facet cells of four entries each (kernels/ghost_grid.wgsl, facet cells): its facets, not its extent on the sensor, set the resolution it needs.
    let grid_size = if p.wavy {
        2 * s.grid_size
    } else if !p.primary && r.ghosts.cell_pixels > 0.0 {
        match &e.field {
            Some(f) => {
                let pitch = s.ghost_pixel_area.sqrt();
                let extent = field_extent(placer, f, p.path_index, s.iris_scale)? / pitch;
                // A kept pair of an extended source takes cells as wide as SOURCE_LOD_FRACTION of the radius of the source's image through the path, up to SOURCE_LOD_SPAN of its extent, when that is wider than ghosts.cellPixels.
                let mut cell = r.ghosts.cell_pixels;
                if e.source_radius > 0.0 && weight > 0.0 {
                    let blur = (e.source_radius * field_source_map(placer, f, p.path_index, s.iris_scale)?) / pitch;
                    cell = cell.max((SOURCE_LOD_FRACTION * blur).min(extent * SOURCE_LOD_SPAN));
                }
                lod_grid_size(s.grid_size, extent, cell)
            }
            None => s.grid_size,
        }
    } else {
        s.grid_size
    };
    let Some(place) = place_from(f, &window) else { return Ok(PairMeshes { grid_size, ..PairMeshes::default() }) };
    let kept = if weight > 0.0 { mesh_words(s, e, p, &place, grid_size, weight) } else { vec![] };
    let culled = if culled_weight > 0.0 { mesh_words(s, e, p, &place, s.culled_grid_size, culled_weight) } else { vec![] };
    Ok(PairMeshes { kept, culled, grid_size })
}

// The mesh words of one pair on a grid of `grid_size` at `weight` of its energy, one mesh per wavelength with any color.
fn mesh_words(s: &RigState, e: &Prepared, p: &DrawPath, place: &Placement, grid_size: u32, weight: f64) -> Vec<u32> {
    let span = (grid_size - 1) as f64;
    let max_tint = p.tint[0].max(p.tint[1]).max(p.tint[2]);
    // Entrance plane area of one grid cell.
    let cell = ((2.0 * place.half_r) / span) * ((2.0 * place.half_t) / span);
    // Radiance cap in layer units; the shader multiplies it by the path throughput for ghosts.
    // The engine multiplies it by the specular share of the lens contamination screen (DustScreen::specular).
    let cap = e.peak_radiance * p.gain * max_tint;
    let mut out = vec![];
    for w in 0..s.lambdas.len() {
        let k = e.spectrum[w] * e.scale * cell * p.gain * weight;
        let rgb = s.rgb_weights[w];
        let c = [k * rgb[0] * p.tint[0], k * rgb[1] * p.tint[1], k * rgb[2] * p.tint[2]];
        if c[0] == 0.0 && c[1] == 0.0 && c[2] == 0.0 {
            continue;
        }
        let mut m = Words::zeros(MESH_BYTES / 4);
        m.u(0, e.index as u32);
        m.u(1, p.path_index as u32);
        m.u(2, w as u32);
        m.f(3, if p.primary { e.footprint } else { s.ghost_pixel_area });
        m.fs(4, &c);
        m.f(7, cap);
        m.fs(8, &place.center);
        m.f(10, place.half_r);
        m.f(11, place.half_t);
        out.extend(m.0);
    }
    out
}

// Assembles the emitter, kernel, and mesh tables from the prepared emitters and the mesh words of each (path, emitter) pair, `words(path position, emitter index)`.
// Primary meshes come first, then each drawn ghost's kept meshes as one contiguous range with the finest grid first (one span per grid size), then every ghost's culled meshes together as the coarse range at the end.
// The footprint word of every ghost mesh is set to `ghost_pixel_area`, the area of one ghost layer pixel, as path_meshes writes it.
pub fn assemble_meshes<'a>(
    emitters: &[&PreparedEmitter],
    paths: &[DrawPath],
    ghost_pixel_area: f64,
    words: impl Fn(usize, usize) -> &'a PairMeshes,
) -> MeshTables {
    let slots = emitters.len().max(1);
    let mut ew: Vec<u32> = Vec::with_capacity(slots * EMITTER_BYTES / 4);
    let mut kw: Vec<u32> = Vec::with_capacity(slots * KERNEL_BYTES / 4);
    for e in emitters {
        ew.extend_from_slice(&e.emitter_words);
        kw.extend_from_slice(&e.kernel_words);
    }
    ew.resize(slots * EMITTER_BYTES / 4, 0);
    kw.resize(slots * KERNEL_BYTES / 4, 0);
    let mesh_words = MESH_BYTES / 4;
    let mut mw: Vec<u32> = vec![];
    let mut primary = 0usize;
    let mut ranges = vec![];
    // Per ghost path: its kept range, and its culled range once the coarse range is written.
    let mut per_path: Vec<(usize, MeshRange)> = vec![];
    for (j, p) in paths.iter().enumerate() {
        let start = mw.len() / mesh_words;
        // The kept meshes, finest grid first; the sort is stable, so pairs of one grid keep emitter order.
        let mut kept: Vec<(usize, u32)> = (0..emitters.len()).map(|i| (i, words(j, i).grid_size)).collect();
        kept.sort_by_key(|&(_, g)| std::cmp::Reverse(g));
        let mut spans: Vec<[u32; 3]> = vec![];
        for (i, g) in kept {
            let w = &words(j, i).kept;
            if w.is_empty() {
                continue;
            }
            let from = (mw.len() / mesh_words) as u32;
            mw.extend_from_slice(w);
            let to = (mw.len() / mesh_words) as u32;
            match spans.last_mut() {
                Some(last) if last[2] == g => last[1] = to,
                _ => spans.push([from, to, g]),
            }
        }
        let count = mw.len() / mesh_words;
        if p.primary {
            primary = count;
        } else {
            per_path
                .push((j, MeshRange { id: p.id.clone().unwrap_or_default(), start: start as u32, end: count as u32, coarse_start: 0, coarse_end: 0, spans }));
        }
    }
    let coarse_start = mw.len() / mesh_words;
    for (j, range) in per_path.iter_mut() {
        let from = mw.len() / mesh_words;
        for i in 0..emitters.len() {
            mw.extend_from_slice(&words(*j, i).culled);
        }
        range.coarse_start = from as u32;
        range.coarse_end = (mw.len() / mesh_words) as u32;
    }
    let count = mw.len() / mesh_words;
    let footprint = (ghost_pixel_area as f32).to_bits();
    for m in primary..count {
        mw[m * mesh_words + 3] = footprint;
    }
    for (_, range) in per_path {
        if range.end > range.start || range.coarse_end > range.coarse_start {
            ranges.push(range);
        }
    }
    if count == 0 {
        mw = vec![0; mesh_words];
    }
    MeshTables {
        coarse: [coarse_start as u32, count as u32],
        emitters: padded_to(Words(ew).bytes(), GROW_MIN_BYTES),
        kernels: padded_to(Words(kw).bytes(), GROW_MIN_BYTES),
        meshes: Words(mw).bytes(),
        count: count as u32,
        primary: primary as u32,
        ranges,
    }
}

// Builds the emitter, kernel, and mesh tables.
// Primary meshes come first, then each enabled ghost's meshes as one contiguous range.
// `plate_primary` is true when a plate is loaded and render.primarySource is not "emitters", so emitters from the plate draw no direct path disk.
pub fn build_meshes(s: &RigState, placer: &mut GridPlacer, emitters: &[Emitter], plate: Option<&PlateImage>, plate_primary: bool) -> Result<MeshTables, Error> {
    let prepared: Vec<PreparedEmitter> = emitters.iter().enumerate().map(|(i, e)| prepare_emitter(s, i, e, plate)).collect();
    let paths = draw_paths(s);
    let mut words: Vec<Vec<PairMeshes>> = vec![];
    for p in &paths {
        let mut row = vec![];
        for e in &prepared {
            row.push(path_meshes(s, placer, e, p, plate_primary)?);
        }
        words.push(row);
    }
    let refs: Vec<&PreparedEmitter> = prepared.iter().collect();
    Ok(assemble_meshes(&refs, &paths, s.ghost_pixel_area, |j, i| &words[j][i]))
}

#[cfg(test)]
mod source_map_tests {
    use super::{bucket_source_map, GridPlacer};
    use lensed_core::cutoff::{field_context, rig_paths};
    use lensed_core::Rig;

    // The placer of lenses/dgauss.50mm.json and its iris radius.
    fn placer() -> (GridPlacer, f64) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lenses/dgauss.50mm.json");
        let value: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("lens file")).expect("json");
        let rig = Rig::from_value(&value).expect("rig");
        let ctx = field_context(&rig).expect("field context");
        let (paths, _) = rig_paths(&rig);
        (GridPlacer::new(rig.lens.clone(), paths, ctx), ctx.iris_radius)
    }

    #[test]
    fn the_direct_path_maps_a_source_direction_at_the_focal_length() {
        // A lens of focal length f without distortion lands direction theta at f tan(theta): f / cos^2(theta) per radian along the radius and f / cos(theta) around it.
        let (mut placer, iris) = placer();
        let efl = 50.253;
        for k in [0i64, 5, 10, 15] {
            let v = bucket_source_map(&mut placer, k, 0, iris).expect("trace").expect("a scale");
            let want = efl / (k as f64).to_radians().cos();
            assert!((v / want - 1.0).abs() < 0.03, "bucket {k}: {v} mm per radian, expected about {want}");
        }
    }

    #[test]
    fn a_ghost_that_lands_has_a_positive_source_map_scale() {
        let (mut placer, iris) = placer();
        let mut found = 0;
        for path in 1..placer.table.paths.len() {
            if let Some(v) = bucket_source_map(&mut placer, 5, path, iris).expect("trace") {
                assert!(v.is_finite() && v > 0.0, "path {path}: {v}");
                found += 1;
            }
        }
        assert!(found > 0);
    }
}
