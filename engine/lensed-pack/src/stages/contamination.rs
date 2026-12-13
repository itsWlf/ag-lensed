// Lens contamination stage tables: the iris screen and the lens diffraction and scatter (core/contamination.js).
// The model, screen, fractions, kernel, and sources port core/contamination.js; pack builds the screen and lens tables for an export frame.
// Values the JavaScript stores into a Float32Array are kept as f32 here and read back as f64, as the JavaScript reads them.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::rc::Rc;
use std::sync::Arc;

use lensed_core::color::{spectral_rgb_weights, wavelength_samples, WorkingSpace};
use lensed_core::rig::{Iris, AUTO_FOCUS_LAMBDA_NM};
use lensed_core::trace::medium_indices;
use lensed_core::util::hypot2;
use lensed_core::{iris_edge_radius, paraxial_trace, Emitter, Rig};

use crate::bytes::{f32_bytes, padded16, u32_bytes, Words};
use crate::incremental::Recent;
use crate::optics::{chief_ray_image, delivered_share, emitter_energy_with, iris_scale_of, source_share};
use crate::scene::{self, Blob};
use crate::stages::disks::{self, Cone, DiskParticle, DiskSource, DiskTable};
use crate::stages::glare::bessel_i0e;
use crate::stages::StageContext;
use crate::textures::{GrayImage, TextureImages};
use crate::uniforms::IRIS_SIZE;
use crate::Error;
use lensed_core::energy::glare_share;
use lensed_core::spectra::{emitter_layer_color, emitter_layer_scale, spectrum_unit_power, SPECTRUM_PRESETS};

// Slope of the IEST-STD-CC1246E size law, CC1246_SLOPE in core/contamination.js.
pub const CC1246_SLOPE: f64 = 0.926;

// Area in mm^2 over which IEST-STD-CC1246E counts particles, 0.1 m^2, CC1246_AREA_MM2 in core/contamination.js.
pub const CC1246_AREA_MM2: f64 = 1e5;

// Largest number of dust particles per element, MAX_PARTICLES in core/contamination.js.
pub const MAX_PARTICLES: usize = 16384;

// Largest number of water drops per element, MAX_DROPS in core/contamination.js.
pub const MAX_DROPS: usize = 4096;

// Cells per side of the lookup grid over stop UV [-1, 1], SCREEN_GRID in core/contamination.js.
pub const SCREEN_GRID: usize = 32;

// Margin in stop UV units by which particles and scratches are entered into neighboring cells, SCREEN_MARGIN in core/contamination.js.
pub const SCREEN_MARGIN: f64 = 0.02;

// Radial texels of the dust diffraction kernel, HALO_KERNEL_SIZE in core/contamination.js.
pub const HALO_KERNEL_SIZE: usize = 512;

// Logarithmic particle radius bins of the dust diffraction kernel, HALO_RADIUS_BINS in core/contamination.js.
pub const HALO_RADIUS_BINS: usize = 48;

// Radii per bin over which each bin's Airy pattern is averaged, HALO_BIN_SAMPLES in core/contamination.js.
pub const HALO_BIN_SAMPLES: usize = 8;

// A halo row is blurred out to the texel whose spacing to the next one reaches this fraction of the blur's standard deviation, HALO_BLUR_SPACING in core/contamination.js.
pub const HALO_BLUR_SPACING: f64 = 0.25;

// Half width of the halo blur's integration window in standard deviations, HALO_BLUR_REACH in core/contamination.js.
pub const HALO_BLUR_REACH: f64 = 6.0;

// Half extent of a Gaussian scatter pattern in standard deviations, SCATTER_REACH in core/contamination.js.
pub const SCATTER_REACH: f64 = 4.0;

// Half extent of a scratch streak in zeros of its sinc^2 profile, SCRATCH_ZEROS in core/contamination.js.
pub const SCRATCH_ZEROS: f64 = 16.0;

// Samples per side of the grid over the iris used for scattered fractions, FRACTION_GRID in core/contamination.js.
const FRACTION_GRID: usize = 256;

// Samples along a scratch used for the length inside the iris, SCRATCH_SAMPLES in core/contamination.js.
const SCRATCH_SAMPLES: usize = 64;

// Largest turn in radians of one straight piece of a curved scratch, and most pieces per scratch, ARC_PIECE_TURN and ARC_MAX_PIECES in core/contamination.js.
pub const ARC_PIECE_TURN: f64 = PI / 36.0;
pub const ARC_MAX_PIECES: usize = 16;

// Bins of the streak direction of a curved wipe over [0, pi), WIPE_BINS in core/contamination.js.
pub const WIPE_BINS: usize = 12;

// Samples per side of the coarser grid over the iris used for each source's own smudge fractions, SOURCE_FRACTION_GRID in core/contamination.js.
pub const SOURCE_FRACTION_GRID: usize = 64;

// Equal weight quantiles of the standard normal at 1/8, 3/8, 5/8, and 7/8, the widths a scratch streak is averaged over, WIDTH_NODES in core/contamination.js.
pub const WIDTH_NODES: [f64; 4] = [-1.1503493803760079, -0.31863936396437514, 0.31863936396437514, 1.1503493803760079];

// Spreads of a smudge ridge's thickness and width and the range of its length, RIDGE_THICKNESS_SPREAD, RIDGE_WIDTH_SPREAD, and RIDGE_LENGTH_RANGE in core/contamination.js.
pub const RIDGE_THICKNESS_SPREAD: f64 = 0.75;
pub const RIDGE_WIDTH_SPREAD: f64 = 0.4;
pub const RIDGE_LENGTH_RANGE: [f64; 2] = [0.3, 1.2];

// Seed offsets of the second random streams, WIDTH_SEED and RIDGE_SEED in core/contamination.js.
const WIDTH_SEED: u32 = 0x5bd1e995;
const RIDGE_SEED: u32 = 0x27d4eb2f;

// Lanczos coefficients for g = 7, LANCZOS in core/contamination.js.
// The digits are those of the published coefficients, kept as written.
#[allow(clippy::excessive_precision)]
const LANCZOS: [f64; 9] = [
    0.99999999999980993,
    676.5203681218851,
    -1259.1392167224028,
    771.32342877765313,
    -176.61502916214059,
    12.507343278686905,
    -0.13857109526572012,
    9.9843695780195716e-6,
    1.5056327351493116e-7,
];

// Natural log of the gamma function for x > 0, lnGamma in core/contamination.js.
pub fn ln_gamma(x: f64) -> f64 {
    if x < 0.5 {
        return (PI / (PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let z = x - 1.0;
    let mut a = LANCZOS[0];
    let t = z + 7.5;
    for (i, &c) in LANCZOS.iter().enumerate().skip(1) {
        a += c / (z + i as f64);
    }
    0.5 * (2.0 * PI).ln() + (z + 0.5) * t.ln() - t + a.ln()
}

// Normalizations of the factors of a K-correlation pattern of exponent c along and across its axis, kcorrShape in core/contamination.js.
pub fn kcorr_shape(c: f64) -> [f64; 2] {
    let along = (ln_gamma(c / 2.0) - ln_gamma((c - 1.0) / 2.0)).exp() / PI.sqrt();
    [along, (c - 1.0) / (2.0 * PI * along)]
}

// Angular spread, as a standard deviation, of directions spread evenly over `range` radians, spreadOf in core/contamination.js.
pub fn spread_of(range: f64) -> f64 {
    range / 12f64.sqrt()
}

// Kinds of scatter pattern, matching kernels/contamination.wgsl.
pub const SCATTER_GAUSSIAN: u32 = 0;
pub const SCATTER_SCRATCH: u32 = 1;
pub const SCATTER_KCORR: u32 = 2;

// Byte sizes of the uniform buffers and table entries of kernels/contamination.wgsl.
const SCREEN_PARAMS_BYTES: usize = 80;
const HALO_PARAMS_BYTES: usize = 32;
const SCATTER_PARAMS_BYTES: usize = 32;
const HALO_BYTES: usize = 32;
const SCATTER_BYTES: usize = 80;

// Pixel filter of the scatter patterns in layer pixels.
const DUST_SCATTER_SIGMA_PIXELS: f64 = 0.5;

// Mulberry32 pseudo random generator giving numbers in [0, 1) from a 32 bit seed, mulberry32 in core/contamination.js.
#[derive(Clone, Debug)]
pub struct Mulberry32 {
    a: u32,
}

impl Mulberry32 {
    // The next number in [0, 1).
    pub fn draw(&mut self) -> f64 {
        self.a = self.a.wrapping_add(0x6d2b79f5);
        let mut t = self.a;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        (t ^ (t >> 14)) as f64 / 4294967296.0
    }
}

// A generator seeded with `seed`, mulberry32 in core/contamination.js.
pub fn mulberry32(seed: u32) -> Mulberry32 {
    Mulberry32 { a: seed }
}

// A standard normal number from two draws (Box and Muller), gaussian in core/contamination.js.
pub fn gaussian(rand: &mut Mulberry32) -> f64 {
    let a = 1.0 - rand.draw();
    let b = rand.draw();
    (-2.0 * a.ln()).sqrt() * (2.0 * PI * b).cos()
}

// Number of particles of size size_um or larger per 0.1 m^2 at cleanliness level `level` (IEST-STD-CC1246E), cc1246Count in core/contamination.js.
pub fn cc1246_count(level: f64, size_um: f64) -> f64 {
    let a = level.log10();
    let b = size_um.log10();
    10f64.powf(CC1246_SLOPE * (a * a - b * b))
}

// Size in micrometers at which cc1246_count(level, size) equals `count`, cc1246Size in core/contamination.js.
pub fn cc1246_size(level: f64, count: f64) -> f64 {
    let a = level.log10();
    let x = a * a - count.log10() / CC1246_SLOPE;
    // Math.max(0, x) keeps NaN.
    let x = if x.is_nan() || x > 0.0 { x } else { 0.0 };
    10f64.powf(x.sqrt())
}

// Sizes in micrometers of the dust on an area of area_mm2, drawn from `rand`, dustSizes in core/contamination.js.
pub fn dust_sizes(level: f64, min_size_um: f64, area_mm2: f64, rand: &mut Mulberry32) -> Vec<f64> {
    let mut min = min_size_um;
    let mut expected = (cc1246_count(level, min) * area_mm2) / CC1246_AREA_MM2;
    if expected > MAX_PARTICLES as f64 {
        min = cc1246_size(level, (MAX_PARTICLES as f64 * CC1246_AREA_MM2) / area_mm2);
        expected = MAX_PARTICLES as f64;
    }
    let f = (expected + rand.draw()).floor();
    let n = if f.is_nan() || f <= 0.0 { 0 } else { f.min(MAX_PARTICLES as f64) as usize };
    let top = cc1246_count(level, min);
    (0..n).map(|_| cc1246_size(level, (1.0 - rand.draw()) * top)).collect()
}

// Bessel function of the first kind of order 1, Abramowitz and Stegun 9.4.4 and 9.4.6, besselJ1 in core/contamination.js.
pub fn bessel_j1(x: f64) -> f64 {
    let ax = x.abs();
    if ax <= 3.0 {
        let t = (x / 3.0) * (x / 3.0);
        return x * (0.5 + t * (-0.56249985 + t * (0.21093573 + t * (-0.03954289 + t * (0.00443319 + t * (-0.00031761 + t * 0.00001109))))));
    }
    let t = 3.0 / ax;
    let f = 0.79788456 + t * (0.00000156 + t * (0.01659667 + t * (0.00017105 + t * (-0.00249511 + t * (0.00113653 - t * 0.00020033)))));
    let th = ax - 2.35619449 + t * (0.12499612 + t * (0.0000565 + t * (-0.00637879 + t * (0.00074348 + t * (0.00079824 - t * 0.00029166)))));
    let v = (f * th.cos()) / ax.sqrt();
    if x < 0.0 {
        -v
    } else {
        v
    }
}

// Airy pattern of an opaque disc of radius a mm per steradian, normalized to 1, airy in core/contamination.js.
pub fn airy(theta: f64, a_mm: f64, lambda_mm: f64) -> f64 {
    let x = (2.0 * PI * a_mm * theta) / lambda_mm;
    let j = if x < 1e-8 { 1.0 } else { (2.0 * bessel_j1(x)) / x };
    ((PI * a_mm * a_mm) / (lambda_mm * lambda_mm)) * j * j
}

// Pupil radius and angle to sensor distance of one element.
#[derive(Clone, Copy, Debug)]
pub struct ElementGeometry {
    pub pupil_radius_mm: f64,
    pub distance_mm: f64,
    // Radius of the element's clear aperture (its surface's semi-diameter).
    pub clear_radius_mm: f64,
    // Footprint shift: on the front element zEP - zF in mm per unit field tangent (shiftPerTanMm), on the rear element (zR - zXP) / (zS - zXP) per mm of image point (shiftPerImageMm).
    pub shift: f64,
}

impl ElementGeometry {
    // Radius in stop UV of the element's clear aperture, at least the axial footprint, clearRadiusUv in core/contamination.js.
    pub fn clear_radius_uv(&self) -> f64 {
        (self.clear_radius_mm / self.pupil_radius_mm).max(1.0)
    }
}

// Geometry of both elements, elementGeometry in core/contamination.js.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    // Front then rear.
    pub elements: [ElementGeometry; 2],
    pub efl: f64,
    pub iris_scale: f64,
}

// Pupil radius and angle to sensor distance of each element of a normalized rig, elementGeometry in core/contamination.js.
pub fn element_geometry(rig: &Rig) -> Result<Geometry, Error> {
    let para = paraxial_trace(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let surfaces = &rig.lens.surfaces;
    let efl = para.efl.abs();
    let sensor_z = rig.sensor.z.mm();
    // The rear element is the last lens surface; the plates of sensor.stack (surfaces marked plate) are not lens elements.
    let last = surfaces.iter().rev().find(|s| !s.extra.contains_key("plate")).ok_or_else(|| Error::new("contamination: the lens has no surfaces"))?;
    let first = &surfaces[0];
    let rear_distance = sensor_z - last.vz();
    // The axial cone converging from the full exit pupil to the sensor has the radius rearDistance * exitPupilRadius / (sensor.z - exitPupilZ) at the rear vertex.
    let rear_footprint = ((rear_distance * para.exit_pupil_radius) / (sensor_z - para.exit_pupil_z)).abs();
    Ok(Geometry {
        elements: [
            ElementGeometry {
                pupil_radius_mm: para.entrance_pupil_radius,
                distance_mm: efl,
                clear_radius_mm: first.semi_diameter,
                shift: para.entrance_pupil_z - first.vz(),
            },
            ElementGeometry {
                pupil_radius_mm: rear_footprint,
                distance_mm: rear_distance,
                clear_radius_mm: last.semi_diameter,
                shift: (last.vz() - para.exit_pupil_z) / (sensor_z - para.exit_pupil_z),
            },
        ],
        efl,
        iris_scale: iris_scale_of(rig)?,
    })
}

// An oil film smudge of the model.
#[derive(Clone, Debug)]
pub struct Smudge {
    pub element: usize,
    pub cx: f64,
    pub cy: f64,
    pub radius: f64,
    pub thickness_nm: f64,
    pub rms_nm: f64,
    pub index: f64,
    pub wipe: f64,
    // Radius in stop UV of the circular wipe through the center, 0 for a straight wipe.
    pub wipe_radius: f64,
    // Exponent of the K-correlation spectrum of the streaks, 0 for a Gaussian correlation.
    pub tail_exponent: f64,
    pub streak_width_um: f64,
    pub streak_length_um: f64,
    // The smudge texture, which replaces the profile m, or None for the procedural patch.
    pub image: Option<Arc<GrayImage>>,
}

// A straight piece of a dominant wipe ridge of a smudge, in stop UV, smudgeRidges in core/contamination.js.
#[derive(Clone, Copy, Debug)]
pub struct Ridge {
    pub u0: f64,
    pub v0: f64,
    pub u1: f64,
    pub v1: f64,
    pub hw: f64,
    pub thickness_nm: f64,
    pub element: usize,
    pub len: f64,
    pub dir: f64,
    // Turn in radians of this piece of the ridge's arc, 0 for a straight wipe.
    pub turn: f64,
    // Index of the smudge in Model.smudges.
    pub smudge: usize,
}

// The radius bins of the dust halo kernel on one element, dustBins in core/contamination.js.
#[derive(Clone, Debug)]
pub struct DustBins {
    pub lo: f64,
    pub span: f64,
    // Each disc's bin, -1 on the other element.
    pub bin: Vec<i16>,
}

// Haze over one element of the model.
#[derive(Clone, Debug)]
pub struct Haze {
    pub element: usize,
    pub rms_nm: f64,
    pub index: f64,
    pub correlation_um: f64,
    // The haze texture, its coverage, or None for a uniform haze.
    pub image: Option<Arc<GrayImage>>,
}

// A dust or scratch texture of the model: the intensity transmission over stop UV on one element.
#[derive(Clone, Debug)]
pub struct Textured {
    pub element: usize,
    // "dust" or "scratches".
    pub kind: &'static str,
    pub image: Arc<GrayImage>,
}

// Per cell lists flattened, as flatten in core/contamination.js returns them.
#[derive(Clone, Debug)]
pub struct Cells {
    // Cell c holds index[start[c]..start[c + 1]].
    pub start: Vec<u32>,
    // At least one entry.
    pub index: Vec<u32>,
}

// The contamination model of a rig, cachedModel in core/contamination.js.
#[derive(Clone, Debug)]
pub struct Model {
    // (u, v, r, element) per disc as the Float32Array stores them, at least one disc of zeros.
    pub discs: Vec<f32>,
    pub disc_count: usize,
    // Particle radius in mm per disc.
    pub disc_mm: Vec<f64>,
    pub disc_element: Vec<u8>,
    // 1 for a water drop, 0 for a dust speck, per disc.
    pub disc_drop: Vec<u8>,
    // (u0, v0, u1, v1, halfWidth, strength, element, lengthUv) per scratch as the Float32Array stores them, at least one scratch of zeros.
    pub segs: Vec<f32>,
    pub seg_count: usize,
    // Scratch direction in radians per scratch.
    pub seg_angle: Vec<f64>,
    // Turn in radians of each piece of a curved scratch, 0 for a straight one.
    pub seg_turn: Vec<f64>,
    // Spread of the widths along each scratch piece (widthVariation).
    pub seg_spread: Vec<f64>,
    pub ridges: Vec<Ridge>,
    pub dust_bins: [Option<DustBins>; 2],
    pub smudges: Vec<Smudge>,
    pub hazes: Vec<Haze>,
    pub textures: Vec<Textured>,
    pub grid: usize,
    pub geometry: Geometry,
    pub disc_cells: Cells,
    pub seg_cells: Cells,
    // The intensity transmission of every texture at the auto focus wavelength, TEXTURE_SCREEN_SIZE texels per side, or None without textures (composeTextures).
    pub composed: Option<GrayImage>,
}

// True when any contamination component of the rig is enabled, contaminationActive in core/contamination.js.
/// contamination.enabled false switches every component off at once.
pub fn contamination_active(rig: &Rig) -> bool {
    if !rig.contamination.enabled {
        return false;
    }
    let c = &rig.contamination;
    [&c.front, &c.rear].iter().any(|e| e.dust.enabled || e.scratches.enabled || e.smudge.enabled || e.haze.enabled || e.drops.enabled)
        || c.pane.dust.enabled
        || c.pane.drops.enabled
        || c.inner.dust.enabled
}

// The particles of the pane in front of the lens (contamination.pane), paneParticles in core/contamination.js.
pub struct Pane {
    // Every drop and every speck with diffuse light, as the disk pass draws them (cone class 1).
    pub drops: Vec<DiskParticle>,
    pub dust: Vec<DiskParticle>,
    // Half width in mm of the part of the pane whose rays can reach the table's grid.
    pub extent: f64,
    // Optical depth of the particles over the pane: their summed area over the area they are placed on.
    pub depth: f64,
}

// The pane's particles of a normalized rig with focal length efl: drops over a disc of radius `extent` until they cover `coverage` of it (at most MAX_DROPS, radii log uniform), dust over the square [-extent, extent]^2 at its cleanliness level (dust_sizes), every one at height distanceMm + the table plane's z in front of that plane (disks::disk_plane).
// `extent` is the table grid's half width plus that height times the largest field tangent, beyond which no ray of a particle reaches the grid.
pub fn pane_particles(rig: &Rig, efl: f64) -> Pane {
    let p = &rig.contamination.pane;
    let tau_max = hypot2(rig.sensor.width, rig.sensor.height) / 2.0 / efl;
    let (z, half) = disks::disk_plane(rig, tau_max);
    let h = p.distance_mm + z;
    let extent = half + h * tau_max;
    let mut out = Pane { drops: vec![], dust: vec![], extent, depth: 0.0 };
    let w = &p.drops;
    if w.enabled && w.coverage > 0.0 {
        let mut rand = mulberry32(w.seed.unwrap_or(0));
        let target = w.coverage * PI * extent * extent;
        let ratio = w.radius_max_mm / w.radius_min_mm;
        let mut covered = 0.0;
        while covered < target && out.drops.len() < MAX_DROPS {
            let radius = w.radius_min_mm * ratio.powf(rand.draw());
            let rr = extent * rand.draw().sqrt();
            let ang = 2.0 * PI * rand.draw();
            let area = PI * radius * radius;
            out.drops.push(DiskParticle { x: rr * ang.cos(), y: rr * ang.sin(), drop: area, dust: 0.0, radius, h, class: 1, table: 0, count: 1.0 });
            covered += area;
        }
        out.depth += covered / (PI * extent * extent);
    }
    let d = &p.dust;
    if d.enabled {
        let mut rand = mulberry32(d.seed.unwrap_or(0));
        let square = 4.0 * extent * extent;
        let mut covered = 0.0;
        for size in dust_sizes(d.level, d.min_size_um, square, &mut rand) {
            let x = extent * (2.0 * rand.draw() - 1.0);
            let y = extent * (2.0 * rand.draw() - 1.0);
            let radius = size / 2000.0;
            let area = PI * radius * radius;
            covered += area;
            if d.diffuse > 0.0 {
                out.dust.push(DiskParticle { x, y, drop: 0.0, dust: area * d.diffuse, radius, h, class: 1, table: 0, count: 1.0 });
            }
        }
        out.depth += covered / square;
    }
    out
}

// The dust on the inner surface (contamination.inner), innerParticles in core/contamination.js: the specks with diffuse light as the disk pass draws them (table 1), each at height plane z - sag in front of its table's plane (disks::disk_plane_of), and the optical depth of every speck over the square [-sd, sd]^2 they are placed on.
// Their weights are area times diffuse times (h0 / hj)^2, the irradiance on the surface over that on the front element, h0 / hj the height of an axial parallel ray at the front over its height at the surface.
// None when the dust is off or the surface carries none (disks::inner_start).
pub fn inner_particles(rig: &Rig) -> Option<(Vec<DiskParticle>, f64)> {
    let inner = &rig.contamination.inner;
    let d = &inner.dust;
    let j = inner.surface as usize;
    if !d.enabled || j >= rig.lens.surfaces.len() {
        return None;
    }
    disks::inner_start(rig, j)?;
    let sd = rig.lens.surfaces[j].semi_diameter;
    let (z, _) = disks::disk_plane_of(rig, j, 0.0);
    let gain = inner_irradiance(rig, j)?;
    let mut rand = mulberry32(d.seed.unwrap_or(0));
    let square = 4.0 * sd * sd;
    let (mut list, mut covered) = (vec![], 0.0);
    for size in dust_sizes(d.level, d.min_size_um, square, &mut rand) {
        let x = sd * (2.0 * rand.draw() - 1.0);
        let y = sd * (2.0 * rand.draw() - 1.0);
        let radius = size / 2000.0;
        let area = PI * radius * radius;
        covered += area;
        if d.diffuse > 0.0 {
            list.push(DiskParticle { x, y, drop: 0.0, dust: area * d.diffuse * gain, radius, h: z - disks::surface_sag(rig, j, x, y), class: 0, table: 1, count: 1.0 });
        }
    }
    Some((list, covered / square))
}

// The irradiance on lens surface j over that on the first surface for a source on the axis, innerIrradiance in core/contamination.js: (h0 / hj)^2 for a parallel ray entering at height h0 = DISK_MAP_HEIGHT times the first semi diameter.
fn inner_irradiance(rig: &Rig, j: usize) -> Option<f64> {
    use lensed_core::lens::SurfaceType;
    use lensed_core::trace::{intersect_surface, normalize, refract, surface_normal};
    let lens = &rig.lens;
    let n = medium_indices(lens, AUTO_FOCUS_LAMBDA_NM).ok()?;
    let h0 = disks::DISK_MAP_HEIGHT * lens.surfaces[0].semi_diameter;
    let mut pos = [h0, 0.0, lens.surfaces[0].vz() - 1.0];
    let mut d = [0.0, 0.0, 1.0];
    for (k, s) in lens.surfaces.iter().enumerate().take(j + 1) {
        let t = intersect_surface(s, &pos, &d);
        if !(t >= 0.0) {
            return None;
        }
        pos = [pos[0] + t * d[0], pos[1] + t * d[1], pos[2] + t * d[2]];
        if k == j {
            break;
        }
        if s.kind == SurfaceType::Stop && n[k] == n[k + 1] {
            continue;
        }
        d = normalize(&refract(&d, &surface_normal(s, &pos), n[k], n[k + 1])?);
    }
    (pos[0].abs() > 0.0).then(|| (h0 / pos[0]).powi(2))
}

// Inserts item i into every cell of the grid that the box [u0, u1] x [v0, v1] touches, insertBox in core/contamination.js.
fn insert_box(lists: &mut [Vec<u32>], grid: usize, i: usize, u0: f64, v0: f64, u1: f64, v1: f64) {
    let cell = |t: f64| (((t + 1.0) / 2.0) * grid as f64).floor().max(0.0).min((grid - 1) as f64) as usize;
    if u1 < -1.0 || u0 > 1.0 || v1 < -1.0 || v0 > 1.0 {
        return;
    }
    for y in cell(v0)..=cell(v1) {
        for x in cell(u0)..=cell(u1) {
            lists[y * grid + x].push(i as u32);
        }
    }
}

// Flattens per cell lists, flatten in core/contamination.js.
fn flatten(lists: &[Vec<u32>]) -> Cells {
    let mut start = vec![0u32; lists.len() + 1];
    let mut n = 0u32;
    for (c, l) in lists.iter().enumerate() {
        start[c] = n;
        n += l.len() as u32;
    }
    start[lists.len()] = n;
    let mut index: Vec<u32> = lists.iter().flatten().copied().collect();
    if index.is_empty() {
        index.push(0);
    }
    Cells { start, index }
}

// Builds the contamination model of a normalized rig with the texture images `images`, contaminationModel in core/contamination.js.
// A component that names a texture is drawn from its image, and left out while its image is missing.
fn contamination_model(rig: &Rig, images: &TextureImages) -> Result<Model, Error> {
    let geo = element_geometry(rig)?;
    let c = &rig.contamination;
    // (u, v, radius in stop UV, element, radius in mm, 1 for a drop).
    let mut discs: Vec<[f64; 6]> = vec![];
    let mut segs: Vec<[f64; 11]> = vec![];
    let mut ridges: Vec<Ridge> = vec![];
    let mut smudges = vec![];
    let mut hazes = vec![];
    let mut textures = vec![];
    for (e, el) in [&c.front, &c.rear].into_iter().enumerate() {
        let r_mm = geo.elements[e].pupil_radius_mm;
        let clear = geo.elements[e].clear_radius_uv();
        let d = &el.dust;
        if d.enabled && !d.texture.is_empty() {
            if let Some(image) = images.of(&d.texture) {
                textures.push(Textured { element: e, kind: "dust", image });
            }
        } else if d.enabled {
            let mut rand = mulberry32(d.seed.unwrap_or(0));
            let sizes = dust_sizes(d.level, d.min_size_um, 4.0 * r_mm * r_mm, &mut rand);
            for &size in &sizes {
                let u = 2.0 * rand.draw() - 1.0;
                let v = 2.0 * rand.draw() - 1.0;
                discs.push([u, v, size / 2000.0 / r_mm, e as f64, size / 2000.0, 0.0]);
            }
        }
        let s = &el.scratches;
        if s.enabled && !s.texture.is_empty() {
            if let Some(image) = images.of(&s.texture) {
                textures.push(Textured { element: e, kind: "scratches", image });
            }
        } else if s.enabled {
            let mut rand = mulberry32(s.seed.unwrap_or(0));
            // Each straight piece draws its own width from a second stream.
            let mut wrand = mulberry32(s.seed.unwrap_or(0) ^ WIDTH_SEED);
            let mut piece_hw = || (s.width_um * (s.width_variation * gaussian(&mut wrand)).exp()) / 2000.0 / r_mm;
            for _ in 0..s.count {
                let rr = clear * rand.draw().sqrt();
                let ang = 2.0 * PI * rand.draw();
                let cu = rr * ang.cos();
                let cv = rr * ang.sin();
                let dir = ((s.angle + s.angle_spread * (2.0 * rand.draw() - 1.0)) * PI) / 180.0;
                let half = s.length_mm / 2.0 / r_mm;
                if !(s.arc_radius_mm > 0.0) {
                    segs.push([
                        cu - half * dir.cos(),
                        cv - half * dir.sin(),
                        cu + half * dir.cos(),
                        cv + half * dir.sin(),
                        piece_hw(),
                        s.strength,
                        e as f64,
                        2.0 * half,
                        dir,
                        0.0,
                        s.width_variation,
                    ]);
                    continue;
                }
                // A curved scratch: an arc through (cu, cv) along dir, of radius arcRadiusMm times 0.5 to 1.5, bending to either side, as straight pieces of at most ARC_PIECE_TURN.
                let radius = (s.arc_radius_mm * (0.5 + rand.draw())) / r_mm;
                let side = if rand.draw() < 0.5 { -1.0 } else { 1.0 };
                let turn = PI.min((2.0 * half) / radius);
                let pieces = ((turn / ARC_PIECE_TURN).ceil() as usize).clamp(1, ARC_MAX_PIECES);
                let t = [dir.cos(), dir.sin()];
                let n = [-dir.sin(), dir.cos()];
                let at = |phi: f64| -> [f64; 2] {
                    [cu + radius * (side * n[0] * (1.0 - phi.cos()) + t[0] * phi.sin()), cv + radius * (side * n[1] * (1.0 - phi.cos()) + t[1] * phi.sin())]
                };
                for k in 0..pieces {
                    let [u0, v0] = at(-turn / 2.0 + (k as f64 * turn) / pieces as f64);
                    let [u1, v1] = at(-turn / 2.0 + ((k + 1) as f64 * turn) / pieces as f64);
                    segs.push([
                        u0,
                        v0,
                        u1,
                        v1,
                        piece_hw(),
                        s.strength,
                        e as f64,
                        hypot2(u1 - u0, v1 - v0),
                        (v1 - v0).atan2(u1 - u0),
                        turn / pieces as f64,
                        s.width_variation,
                    ]);
                }
            }
        }
        let m = &el.smudge;
        if m.enabled {
            let mut rand = mulberry32(m.seed.unwrap_or(0));
            let rr = clear * rand.draw().sqrt();
            let ang = 2.0 * PI * rand.draw();
            let image = images.of(&m.texture);
            // A smudge texture replaces the profile; the smudge waits for its image.
            if m.texture.is_empty() || image.is_some() {
                let sm = Smudge {
                    element: e,
                    cx: rr * ang.cos(),
                    cy: rr * ang.sin(),
                    radius: m.radius_mm / r_mm,
                    thickness_nm: m.thickness_nm,
                    rms_nm: m.rms_nm,
                    index: m.index,
                    wipe: (m.wipe_angle * PI) / 180.0,
                    wipe_radius: m.wipe_radius_mm / r_mm,
                    tail_exponent: m.tail_exponent,
                    streak_width_um: m.streak_width_um,
                    streak_length_um: m.streak_length_um,
                    image,
                };
                if m.ridge_count > 0 && m.ridge_thickness_nm > 0.0 {
                    smudge_ridges(&sm, m.seed.unwrap_or(0), m.ridge_count, m.ridge_thickness_nm, m.ridge_width_um, r_mm, smudges.len(), &mut ridges);
                }
                smudges.push(sm);
            }
        }
        let z = &el.haze;
        if z.enabled {
            let image = images.of(&z.texture);
            if z.texture.is_empty() || image.is_some() {
                hazes.push(Haze { element: e, rms_nm: z.rms_nm, index: z.index, correlation_um: z.correlation_um, image });
            }
        }
        // Water drops: circles over the element's clear aperture until they cover `coverage` of it, radii log uniform between radiusMinMm and radiusMaxMm, at most MAX_DROPS.
        let w = &el.drops;
        if w.enabled && w.coverage > 0.0 {
            let mut rand = mulberry32(w.seed.unwrap_or(0));
            let clear_mm = geo.elements[e].clear_radius_mm;
            let target = w.coverage * PI * clear_mm * clear_mm;
            let ratio = w.radius_max_mm / w.radius_min_mm;
            let mut covered = 0.0;
            let mut count = 0;
            while covered < target && count < MAX_DROPS {
                let radius = w.radius_min_mm * ratio.powf(rand.draw());
                let rr = clear_mm * rand.draw().sqrt();
                let ang = 2.0 * PI * rand.draw();
                discs.push([(rr * ang.cos()) / r_mm, (rr * ang.sin()) / r_mm, radius / r_mm, e as f64, radius, 1.0]);
                covered += PI * radius * radius;
                count += 1;
            }
        }
    }
    let grid = SCREEN_GRID;
    let mut disc_lists = vec![vec![]; grid * grid];
    let mut seg_lists = vec![vec![]; grid * grid];
    let mut disc_data = vec![0f32; discs.len().max(1) * 4];
    for (i, &[u, v, r, e, _, _]) in discs.iter().enumerate() {
        disc_data[i * 4..i * 4 + 4].copy_from_slice(&[u as f32, v as f32, r as f32, e as f32]);
        let k = r + SCREEN_MARGIN;
        insert_box(&mut disc_lists, grid, i, u - k, v - k, u + k, v + k);
    }
    let mut seg_data = vec![0f32; segs.len().max(1) * 8];
    for (i, s) in segs.iter().enumerate() {
        let [u0, v0, u1, v1, hw, st, e, len, _, _, _] = *s;
        seg_data[i * 8..i * 8 + 8].copy_from_slice(&[u0 as f32, v0 as f32, u1 as f32, v1 as f32, hw as f32, st as f32, e as f32, len as f32]);
        let k = hw + SCREEN_MARGIN;
        insert_box(&mut seg_lists, grid, i, u0.min(u1) - k, v0.min(v1) - k, u0.max(u1) + k, v0.max(v1) + k);
    }
    // The radius bins of the dust halo kernel per element, dustBins in core/contamination.js.
    let dust_bins = [0usize, 1].map(|e| {
        let mut lo = f64::INFINITY;
        let mut hi = 0.0f64;
        for d in discs.iter().filter(|d| d[3] as usize == e) {
            lo = lo.min(d[4]);
            hi = hi.max(d[4]);
        }
        if !(hi > 0.0) {
            return None;
        }
        let span = (hi / lo).ln();
        // Math.log(hi / lo) || 1 replaces 0 and NaN by 1.
        let span = if span == 0.0 || span.is_nan() { 1.0 } else { span };
        let bin = discs
            .iter()
            .map(|d| {
                if d[3] as usize == e {
                    ((((d[4] / lo).ln() / span) * HALO_RADIUS_BINS as f64).floor() as i64).min(HALO_RADIUS_BINS as i64 - 1) as i16
                } else {
                    -1
                }
            })
            .collect();
        Some(DustBins { lo, span, bin })
    });
    let mut model = Model {
        discs: disc_data,
        disc_count: discs.len(),
        disc_mm: discs.iter().map(|d| d[4]).collect(),
        disc_element: discs.iter().map(|d| d[3] as u8).collect(),
        disc_drop: discs.iter().map(|d| d[5] as u8).collect(),
        segs: seg_data,
        seg_count: segs.len(),
        seg_angle: segs.iter().map(|s| s[8]).collect(),
        seg_turn: segs.iter().map(|s| s[9]).collect(),
        seg_spread: segs.iter().map(|s| s[10]).collect(),
        ridges,
        dust_bins,
        smudges,
        hazes,
        textures,
        grid,
        geometry: geo,
        disc_cells: flatten(&disc_lists),
        seg_cells: flatten(&seg_lists),
        composed: None,
    };
    model.composed = compose_textures(&model, AUTO_FOCUS_LAMBDA_NM);
    Ok(model)
}

// The dominant wipe ridges of smudge `sm` (index `smudge` in Model.smudges) on an element of pupil radius r_mm, appended to `out`, smudgeRidges in core/contamination.js.
#[allow(clippy::too_many_arguments)]
fn smudge_ridges(sm: &Smudge, seed: u32, count: u32, thickness_nm: f64, width_um: f64, r_mm: f64, smudge: usize, out: &mut Vec<Ridge>) {
    let mut rand = mulberry32(seed ^ RIDGE_SEED);
    let wx = sm.cx - sm.wipe_radius * sm.wipe.sin();
    let wy = sm.cy + sm.wipe_radius * sm.wipe.cos();
    for _ in 0..count {
        let rho = sm.radius * rand.draw().sqrt();
        let phi = 2.0 * PI * rand.draw();
        let px = sm.cx + rho * phi.cos();
        let py = sm.cy + rho * phi.sin();
        let profile = smudge_m(sm, px, py);
        let thickness = thickness_nm * (RIDGE_THICKNESS_SPREAD * gaussian(&mut rand)).exp() * profile;
        let hw = (width_um * (RIDGE_WIDTH_SPREAD * gaussian(&mut rand)).exp()) / 2000.0 / r_mm;
        let length = sm.radius * (RIDGE_LENGTH_RANGE[0] + (RIDGE_LENGTH_RANGE[1] - RIDGE_LENGTH_RANGE[0]) * rand.draw());
        if !(thickness > 0.0) {
            continue;
        }
        let mut piece = |u0: f64, v0: f64, u1: f64, v1: f64, turn: f64| {
            out.push(Ridge {
                u0,
                v0,
                u1,
                v1,
                hw,
                thickness_nm: thickness,
                element: sm.element,
                len: hypot2(u1 - u0, v1 - v0),
                dir: (v1 - v0).atan2(u1 - u0),
                turn,
                smudge,
            });
        };
        if !(sm.wipe_radius > 0.0) {
            let c = sm.wipe.cos() * (length / 2.0);
            let s = sm.wipe.sin() * (length / 2.0);
            piece(px - c, py - s, px + c, py + s, 0.0);
            continue;
        }
        let radius = hypot2(px - wx, py - wy);
        if !(radius > 0.0) {
            continue;
        }
        let a0 = (py - wy).atan2(px - wx);
        let turn = PI.min(length / radius);
        let pieces = ((turn / ARC_PIECE_TURN).ceil() as usize).clamp(1, ARC_MAX_PIECES);
        for k in 0..pieces {
            let b0 = a0 - turn / 2.0 + (k as f64 * turn) / pieces as f64;
            let b1 = a0 - turn / 2.0 + ((k + 1) as f64 * turn) / pieces as f64;
            piece(wx + radius * b0.cos(), wy + radius * b0.sin(), wx + radius * b1.cos(), wy + radius * b1.sin(), turn / pieces as f64);
        }
    }
}

// The contamination model of a normalized rig with the texture images `images`, or None when no contamination component is enabled, cachedModel in core/contamination.js.
pub fn model(rig: &Rig, images: &TextureImages) -> Result<Option<Model>, Error> {
    if !contamination_active(rig) {
        return Ok(None);
    }
    Ok(Some(contamination_model(rig, images)?))
}

// Phase per unit profile of a film of index n and thickness h nm at wavelength lambda nm, filmPhase in core/contamination.js.
fn film_phase(index: f64, thickness_nm: f64, lambda_nm: f64) -> f64 {
    (2.0 * PI * (index - 1.0) * thickness_nm) / lambda_nm
}

// Profile of a smudge patch at (u, v), smudgeProfile in core/contamination.js.
fn smudge_profile(s: &Smudge, u: f64, v: f64) -> f64 {
    let q = ((u - s.cx) * (u - s.cx) + (v - s.cy) * (v - s.cy)) / (s.radius * s.radius);
    if q >= 1.0 {
        0.0
    } else {
        (1.0 - q) * (1.0 - q)
    }
}

// The profile m of a smudge at (u, v): its texture's value clamped to [0, 1], or the procedural patch.
fn smudge_m(s: &Smudge, u: f64, v: f64) -> f64 {
    match &s.image {
        Some(img) => clamp01(img.sample_uv(u, v)),
        None => smudge_profile(s, u, v),
    }
}

// The coverage of a haze at (u, v): its texture's value clamped to [0, 1], or 1 for a uniform haze.
fn haze_m(z: &Haze, u: f64, v: f64) -> f64 {
    match &z.image {
        Some(img) => clamp01(img.sample_uv(u, v)),
        None => 1.0,
    }
}

// Clamps to [0, 1] as Math.min(1, Math.max(0, x)), keeping NaN.
fn clamp01(x: f64) -> f64 {
    if x.is_nan() {
        x
    } else {
        x.clamp(0.0, 1.0)
    }
}

// Coverage of a texel at distance d from a disc of radius r, discCoverage in core/contamination.js.
fn disc_coverage(d: f64, r: f64, texel: f64) -> f64 {
    let re = r.max(0.5 * texel);
    let k = (r / re) * (r / re);
    k * clamp01((re - d) / texel + 0.5)
}

// Distance from (u, v) to a segment, segmentDistance in core/contamination.js.
fn segment_distance(u: f64, v: f64, u0: f64, v0: f64, u1: f64, v1: f64) -> f64 {
    let dx = u1 - u0;
    let dy = v1 - v0;
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { clamp01(((u - u0) * dx + (v - v0) * dy) / l2) } else { 0.0 };
    hypot2(u - u0 - t * dx, v - v0 - t * dy)
}

// Coverage of a texel at distance d from a line of half width hw, lineCoverage in core/contamination.js.
fn line_coverage(d: f64, hw: f64, texel: f64) -> f64 {
    let he = hw.max(0.5 * texel);
    (hw / he) * clamp01((he - d) / texel + 0.5)
}

// Lookup cell of (u, v), or None outside stop UV [-1, 1], cellIndex in core/contamination.js.
fn cell_index(model: &Model, u: f64, v: f64) -> Option<usize> {
    if u < -1.0 || u > 1.0 || v < -1.0 || v > 1.0 {
        return None;
    }
    let g = model.grid;
    let x = ((((u + 1.0) / 2.0) * g as f64).floor() as usize).min(g - 1);
    let y = ((((v + 1.0) / 2.0) * g as f64).floor() as usize).min(g - 1);
    Some(y * g + x)
}

// Procedural screen at (u, v) as (amp, trans, phase), proceduralAt in core/contamination.js.
fn procedural_at(model: &Model, u: f64, v: f64, texel: f64, lambda_nm: f64) -> (f64, f64, f64) {
    let mut amp = 1.0;
    let mut trans = 1.0;
    let mut phase = 0.0;
    if let Some(cell) = cell_index(model, u, v) {
        let dc = &model.disc_cells;
        for k in dc.start[cell] as usize..dc.start[cell + 1] as usize {
            let o = dc.index[k] as usize * 4;
            let d = &model.discs;
            let cov = disc_coverage(hypot2(u - d[o] as f64, v - d[o + 1] as f64), d[o + 2] as f64, texel);
            amp *= 1.0 - cov;
            trans *= 1.0 - cov;
        }
        let sc = &model.seg_cells;
        for k in sc.start[cell] as usize..sc.start[cell + 1] as usize {
            let o = sc.index[k] as usize * 8;
            let s = &model.segs;
            let dist = segment_distance(u, v, s[o] as f64, s[o + 1] as f64, s[o + 2] as f64, s[o + 3] as f64);
            let cov = line_coverage(dist, s[o + 4] as f64, texel);
            let st = s[o + 5] as f64;
            amp *= 1.0 - st * cov;
            trans *= 1.0 - cov * st * (2.0 - st);
        }
    }
    for s in model.smudges.iter().filter(|s| s.image.is_none()) {
        let m = smudge_profile(s, u, v);
        if m <= 0.0 {
            continue;
        }
        let p = film_phase(s.index, s.rms_nm * m, lambda_nm);
        amp *= (-0.5 * p * p).exp();
        trans *= (-p * p).exp();
        phase += film_phase(s.index, s.thickness_nm * m, lambda_nm);
    }
    for z in model.hazes.iter().filter(|z| z.image.is_none()) {
        let p = film_phase(z.index, z.rms_nm, lambda_nm);
        amp *= (-0.5 * p * p).exp();
        trans *= (-p * p).exp();
    }
    (amp, trans, phase)
}

// Texture part of the screen at (u, v) and wavelength lambda_nm as (amp, trans, phase), texturedAt in core/contamination.js.
fn textured_at(model: &Model, u: f64, v: f64, lambda_nm: f64) -> (f64, f64, f64) {
    let mut amp = 1.0;
    let mut trans = 1.0;
    let mut phase = 0.0;
    for t in &model.textures {
        let tr = clamp01(t.image.sample_uv(u, v));
        amp *= tr.sqrt();
        trans *= tr;
    }
    for s in model.smudges.iter().filter(|s| s.image.is_some()) {
        let m = smudge_m(s, u, v);
        let p = film_phase(s.index, s.rms_nm * m, lambda_nm);
        amp *= (-0.5 * p * p).exp();
        trans *= (-p * p).exp();
        phase += film_phase(s.index, s.thickness_nm * m, lambda_nm);
    }
    for z in model.hazes.iter().filter(|z| z.image.is_some()) {
        let m = haze_m(z, u, v);
        let p = film_phase(z.index, z.rms_nm * m, lambda_nm);
        amp *= (-0.5 * p * p).exp();
        trans *= (-p * p).exp();
    }
    (amp, trans, phase)
}

// Size in texels per side of the composed texture screen the GPU samples.
pub const TEXTURE_SCREEN_SIZE: usize = 512;

// The intensity transmission of every texture at lambda_nm as one image of TEXTURE_SCREEN_SIZE texels per side, or None when the model has no texture, composeTextures in core/contamination.js.
// kernels/contamination.wgsl samples it for the iris mask.
fn compose_textures(model: &Model, lambda_nm: f64) -> Option<GrayImage> {
    if model.textures.is_empty() && !model.smudges.iter().any(|s| s.image.is_some()) && !model.hazes.iter().any(|z| z.image.is_some()) {
        return None;
    }
    let n = TEXTURE_SCREEN_SIZE;
    let mut data = vec![0f32; n * n];
    for y in 0..n {
        let v = 1.0 - ((y as f64 + 0.5) / n as f64) * 2.0;
        for x in 0..n {
            let u = ((x as f64 + 0.5) / n as f64) * 2.0 - 1.0;
            data[y * n + x] = textured_at(model, u, v, lambda_nm).1 as f32;
        }
    }
    GrayImage::new(n as u32, n as u32, data).ok()
}

// The local complex screen at (u, v) as (amp, phase), with the textures sampled directly at lambda_nm, screenAt in core/contamination.js.
pub fn screen_at(model: &Model, u: f64, v: f64, texel: f64, lambda_nm: f64) -> (f64, f64) {
    let (pa, _, pp) = procedural_at(model, u, v, texel, lambda_nm);
    let (ta, _, tp) = textured_at(model, u, v, lambda_nm);
    (pa * ta, pp + tp)
}

// Intensity transmission at (u, v) for the iris mask at the auto focus wavelength, with the composed screen sampled bilinearly, transmissionAt in core/contamination.js.
// fsIrisScreen in kernels/contamination.wgsl computes the same value per iris texel.
pub fn transmission_at(model: &Model, u: f64, v: f64, texel: f64) -> f64 {
    let (_, trans, _) = procedural_at(model, u, v, texel, AUTO_FOCUS_LAMBDA_NM);
    trans * model.composed.as_ref().map_or(1.0, |c| c.sample_uv(u, v))
}

// The specular screen at (u, v) for the starburst raster as (amp, phase), starburstScreenAt in core/contamination.js.
// The procedural dust, scratches, and ridges enter as their uniform mean amplitude `uniform` (Shares::specular_amplitude), since the halos and streaks draw what they scatter; smudges, hazes, and textures enter as screen_at has them.
pub fn starburst_screen_at(model: &Model, uniform: f64, u: f64, v: f64, lambda_nm: f64) -> (f64, f64) {
    let mut amp = uniform;
    let mut phase = 0.0;
    for s in model.smudges.iter().filter(|s| s.image.is_none()) {
        let m = smudge_profile(s, u, v);
        if m <= 0.0 {
            continue;
        }
        let p = film_phase(s.index, s.rms_nm * m, lambda_nm);
        amp *= (-0.5 * p * p).exp();
        phase += film_phase(s.index, s.thickness_nm * m, lambda_nm);
    }
    for z in model.hazes.iter().filter(|z| z.image.is_none()) {
        let p = film_phase(z.index, z.rms_nm, lambda_nm);
        amp *= (-0.5 * p * p).exp();
    }
    let (ta, _, tp) = textured_at(model, u, v, lambda_nm);
    (amp * ta, phase + tp)
}

// Multiplies a size by size complex raster over stop UV [-half_width, half_width] by the specular screen at lambda_nm (starburst_screen_at), applyStarburstScreen in core/contamination.js.
// `re` holds the mask on entry and the real part on exit; `im` receives the imaginary part.
pub fn apply_starburst_screen(model: &Model, shares: &Shares, re: &mut [f64], im: &mut [f64], size: usize, half_width: f64, lambda_nm: f64) {
    let texel = (2.0 * half_width) / size as f64;
    let uniform = shares.specular_amplitude(model);
    for y in 0..size {
        let v = half_width - (y as f64 + 0.5) * texel;
        for x in 0..size {
            let i = y * size + x;
            if re[i] == 0.0 {
                continue;
            }
            let u = (x as f64 + 0.5) * texel - half_width;
            let (amp, phase) = starburst_screen_at(model, uniform, u, v, lambda_nm);
            let a = re[i] * amp;
            re[i] = a * phase.cos();
            im[i] = a * phase.sin();
        }
    }
}

// True when (u, v) lies inside the iris opening of scale `scale` and the stop rim, insideIris in core/contamination.js.
fn inside_iris(iris: &Iris, scale: f64, u: f64, v: f64) -> bool {
    let r = hypot2(u, v);
    r <= 1.0 && r <= iris_edge_radius(iris, scale, v.atan2(u))
}

// Scattered fraction of one scratch.
#[derive(Clone, Copy, Debug)]
// The axial fraction of a scratch is not kept: each source takes its own (source_fractions).
struct ScratchFraction {
    index: usize,
    element: usize,
}

// Scattered fractions of the open iris, scatterFractions in core/contamination.js.
#[derive(Clone, Debug)]
pub struct Fractions {
    pub iris_area_uv: f64,
    pub dust: [f64; 2],
    // Per smudge and per haze, one fraction per wavelength.
    pub smudge: Vec<Vec<f64>>,
    pub haze: Vec<Vec<f64>>,
    scratches: Vec<ScratchFraction>,
    pub shares: Shares,
}

// What each component of the screen leaves in the image and lets through, over the axial iris at the auto focus wavelength, screenShares in core/contamination.js.
// A structure of mean amplitude <t> and mean intensity transmission <|t|^2> keeps the specular share |<t>|^2 in the image and scatters <|t|^2> - |<t>|^2 (Goodman, Statistical Optics, section 8.2).
// Opaque specks that leave the fraction u of the beam uncovered keep u^2 and scatter u (1 - u); u is the mean over the axial iris of the screen the iris mask draws (dust_open).
// A scratch of covered fraction c and strength s keeps (1 - s c)^2 and scatters s^2 c (1 - c).
// A phase strip of covered fraction c and phase p keeps 1 - 4 c (1 - c) sin^2(p / 2); a fine structure keeps its screen intensity exp(-p^2).
#[derive(Clone, Debug, Default)]
pub struct Shares {
    // Optical depth of the procedural dust per element, -ln of the mean over the axial iris of its intensity transmission as the iris mask draws it (discCoverage at the mask's texel).
    pub dust: [f64; 2],
    // The same of the water drops alone and of the dust specks alone, per element.
    pub drops: [f64; 2],
    pub specks: [f64; 2],
    // Covered fraction of each procedural scratch piece.
    pub scratch: Vec<f64>,
    // Specular share of each ridge piece.
    pub ridge: Vec<f64>,
    // Mean amplitude sqrt(T) and mean intensity transmission T of each dust or scratch texture.
    pub texture: Vec<[f64; 2]>,
    // Specular share of each smudge's and each haze's fine structure, the mean of exp(-p^2).
    pub smudge: Vec<f64>,
    pub haze: Vec<f64>,
    // Optical depth of the pane's particles (Pane::depth) and of the inner surface's dust (inner_particles): the direct beam keeps exp(-pane - inner) of its light.
    pub pane: f64,
    pub inner: f64,
}

impl Shares {
    // The fraction of the beam the particles of the pane and the inner surface leave uncovered.
    pub fn pane_open(&self) -> f64 {
        (-self.pane - self.inner).exp()
    }

    // The fraction of the axial beam the dust of element e leaves uncovered.
    fn dust_open(&self, e: usize) -> f64 {
        (-self.dust[e]).exp()
    }

    // The parts of the axial beam the discs of element e cover that the drops and the specks take: the covered fraction 1 - u shared between them by the fraction each covers alone, so a speck on a drop is counted once.
    fn covered_split(&self, e: usize) -> [f64; 2] {
        let cd = 1.0 - (-self.drops[e]).exp();
        let cs = 1.0 - (-self.specks[e]).exp();
        if !(cd + cs > 0.0) {
            return [0.0, 0.0];
        }
        let covered = 1.0 - self.dust_open(e);
        [covered * cd / (cd + cs), covered * cs / (cd + cs)]
    }

    // The part of the axial beam the water drops of element e take out of it (covered_split).
    pub fn drops_covered(&self, e: usize) -> f64 {
        self.covered_split(e)[0]
    }

    // The part of the axial beam the dust specks of element e take out of it (covered_split).
    pub fn specks_covered(&self, e: usize) -> f64 {
        self.covered_split(e)[1]
    }

    fn scratch_specular(&self, model: &Model, i: usize) -> f64 {
        let st = model.segs[i * 8 + 5] as f64;
        (1.0 - st * self.scratch[i]).powi(2)
    }

    fn scratch_transmitted(&self, model: &Model, i: usize) -> f64 {
        let st = model.segs[i * 8 + 5] as f64;
        1.0 - self.scratch[i] * st * (2.0 - st)
    }

    // The uniform amplitude the starburst screen takes in place of the procedural dust, scratches, and ridges: the magnitude of their mean amplitude.
    pub fn specular_amplitude(&self, model: &Model) -> f64 {
        let mut a = self.dust_open(0) * self.dust_open(1) * self.pane_open().sqrt();
        for i in 0..self.scratch.len() {
            a *= self.scratch_specular(model, i).sqrt();
        }
        for s in &self.ridge {
            a *= s.sqrt();
        }
        a
    }

    // The uniform factor of the iris mask: for the dust, the scratches, and the textures their specular share over their mean intensity transmission, the part of the mask's shadows they scatter, and the ridges' specular share.
    pub fn mask_gain(&self, model: &Model) -> f64 {
        let mut g = self.dust_open(0) * self.dust_open(1) * self.pane_open();
        for i in 0..self.scratch.len() {
            let t = self.scratch_transmitted(model, i);
            if t > 0.0 {
                g *= self.scratch_specular(model, i) / t;
            }
        }
        for s in &self.ridge {
            g *= s;
        }
        for &[a, t] in &self.texture {
            if t > 0.0 {
                g *= (a * a) / t;
            }
        }
        g
    }

    // The specular share of the whole screen, the product of every component's.
    pub fn specular(&self, model: &Model) -> f64 {
        let mut p = self.specular_amplitude(model).powi(2);
        for &[a, _] in &self.texture {
            p *= a * a;
        }
        for s in self.smudge.iter().chain(&self.haze) {
            p *= s;
        }
        p
    }

    // The share of the light the screen lets through, specular and scattered: the product of the mean intensity transmissions; phase structures pass all of it.
    pub fn transmitted(&self, model: &Model) -> f64 {
        let mut t = self.dust_open(0) * self.dust_open(1) * self.pane_open();
        for i in 0..self.scratch.len() {
            t *= self.scratch_transmitted(model, i);
        }
        for &[_, tt] in &self.texture {
            t *= tt;
        }
        t
    }

    // The specular share of the components other than the one whose own share is `own`, by which that component's scatter is weighted.
    fn others(&self, model: &Model, own: f64) -> f64 {
        if own > 0.0 {
            self.specular(model) / own
        } else {
            0.0
        }
    }
}

// A source's own fractions, sourceFractions in core/contamination.js: per smudge its direction bins with light, per scratch and per ridge piece one fraction per wavelength, and per element the dust inside the footprint per radius bin.
struct OwnFractions {
    smudge: Vec<Vec<WipeBin>>,
    scratches: Vec<Vec<f64>>,
    ridges: Vec<Vec<f64>>,
    dust: [Vec<f64>; 2],
}

// Length in stop UV of the piece (u0, v0)-(u1, v1) inside the iris centered at (cu, cv), lengthInside in core/contamination.js.
#[allow(clippy::too_many_arguments)]
fn length_inside(iris: &Iris, scale: f64, u0: f64, v0: f64, u1: f64, v1: f64, cu: f64, cv: f64) -> f64 {
    let mut inside = 0;
    for k in 0..SCRATCH_SAMPLES {
        let t = (k as f64 + 0.5) / SCRATCH_SAMPLES as f64;
        if inside_iris(iris, scale, u0 + t * (u1 - u0) - cu, v0 + t * (v1 - v0) - cv) {
            inside += 1;
        }
    }
    (hypot2(u1 - u0, v1 - v0) * inside as f64) / SCRATCH_SAMPLES as f64
}

// Scattered fraction of a ridge piece over its length `len` inside the beam, per wavelength, ridgeFraction in core/contamination.js.
fn ridge_fraction(r: &Ridge, index: f64, len: f64, area: f64, lambdas: &[f64]) -> Vec<f64> {
    lambdas
        .iter()
        .map(|&lambda| {
            let s = (film_phase(index, r.thickness_nm, lambda) / 2.0).sin();
            // A phase strip covering c of the beam scatters 4 c (1 - c) sin^2(p / 2).
            let c = if area > 0.0 { (2.0 * r.hw * len) / area } else { 0.0 };
            4.0 * s * s * c * (1.0 - c)
        })
        .collect()
}

// Center in stop UV of a source's footprint on element e (0 front, 1 rear), or None when the source cannot reach it, footprintCenter in core/contamination.js.
fn footprint_center(geo: &Geometry, emitter: &Emitter, e: usize, image: Option<[f64; 2]>) -> Option<[f64; 2]> {
    if e == 0 {
        let d = emitter.dir;
        if !(d[2] < 0.0) {
            return None;
        }
        let k = geo.elements[0].shift / geo.elements[0].pupil_radius_mm;
        return Some([(d[0] / -d[2]) * k, (d[1] / -d[2]) * k]);
    }
    let [x, y] = image?;
    let k = geo.elements[1].shift / geo.elements[1].pupil_radius_mm;
    Some([x * k, y * k])
}

// The iris samples of SOURCE_FRACTION_GRID over stop UV, relative to a footprint's center, sourceSamples in core/contamination.js.
fn source_samples(rig: &Rig, model: &Model) -> Vec<[f64; 2]> {
    let scale = model.geometry.iris_scale;
    let n = SOURCE_FRACTION_GRID;
    let step = (2.0 * scale) / n as f64;
    let mut samples = vec![];
    for y in 0..n {
        let v = -scale + (y as f64 + 0.5) * step;
        for x in 0..n {
            let u = -scale + (x as f64 + 0.5) * step;
            if inside_iris(&rig.iris, scale, u, v) {
                samples.push([u, v]);
            }
        }
    }
    samples
}

// Direction in radians, in [0, pi), across a smudge's streaks at (u, v), smudgeAcross in core/contamination.js.
fn smudge_across(sm: &Smudge, u: f64, v: f64) -> f64 {
    let mut a = if sm.wipe_radius > 0.0 {
        let wx = sm.cx - sm.wipe_radius * sm.wipe.sin();
        let wy = sm.cy + sm.wipe_radius * sm.wipe.cos();
        (v - wy).atan2(u - wx)
    } else {
        sm.wipe + PI / 2.0
    };
    a %= PI;
    if a < 0.0 {
        a + PI
    } else {
        a
    }
}

// A smudge's scatter in one direction bin of its streaks: the direction across them and one fraction per wavelength.
type WipeBin = (f64, Vec<f64>);

// A source's own scattered fractions, with its footprints centered at centers[e] on each element, sourceFractions in core/contamination.js:
// per smudge the bins of its streak direction that have light, and per scratch one fraction per wavelength.
fn source_fractions(rig: &Rig, model: &Model, lambdas: &[f64], samples: &[[f64; 2]], centers: [Option<[f64; 2]>; 2], fractions: &Fractions) -> OwnFractions {
    let scale = model.geometry.iris_scale;
    let smudge = model
        .smudges
        .iter()
        .map(|sm| {
            let Some(c) = centers[sm.element] else { return vec![] };
            if samples.is_empty() {
                return vec![];
            }
            let curved = sm.wipe_radius > 0.0;
            let mut bins = vec![vec![0.0; lambdas.len()]; if curved { WIPE_BINS } else { 1 }];
            for &[u, v] in samples {
                let (x, y) = (u + c[0], v + c[1]);
                let m = smudge_m(sm, x, y);
                if m <= 0.0 {
                    continue;
                }
                let b = if curved { (((smudge_across(sm, x, y) / PI) * WIPE_BINS as f64).floor() as usize).min(WIPE_BINS - 1) } else { 0 };
                for (w, &lambda) in lambdas.iter().enumerate() {
                    let p = film_phase(sm.index, sm.rms_nm * m, lambda);
                    bins[b][w] += 1.0 - (-p * p).exp();
                }
            }
            bins.into_iter()
                .enumerate()
                .filter(|(_, f)| f.iter().any(|&v| v > 0.0))
                .map(|(b, f)| {
                    let across = if curved { ((b as f64 + 0.5) * PI) / WIPE_BINS as f64 } else { smudge_across(sm, sm.cx, sm.cy) };
                    (across, f.iter().map(|v| v / samples.len() as f64).collect())
                })
                .collect()
        })
        .collect();
    let area = fractions.iris_area_uv;
    let mut scratches = vec![];
    for i in 0..model.seg_count {
        let o = i * 8;
        let sg = |k: usize| model.segs[o + k] as f64;
        let e = sg(6) as usize;
        let mut inside = 0;
        if let Some(c) = centers[e] {
            for k in 0..SCRATCH_SAMPLES {
                let t = (k as f64 + 0.5) / SCRATCH_SAMPLES as f64;
                if inside_iris(&rig.iris, scale, sg(0) + t * (sg(2) - sg(0)) - c[0], sg(1) + t * (sg(3) - sg(1)) - c[1]) {
                    inside += 1;
                }
            }
        }
        let len = (sg(7) * inside as f64) / SCRATCH_SAMPLES as f64;
        // A scratch covering c of the beam with amplitude 1 - s scatters s^2 c (1 - c).
        let c = if area > 0.0 { (2.0 * sg(4) * len) / area } else { 0.0 };
        scratches.push(vec![sg(5) * sg(5) * c * (1.0 - c); lambdas.len()]);
    }
    let ridges = model
        .ridges
        .iter()
        .map(|r| {
            let len = centers[r.element].map_or(0.0, |c| length_inside(&rig.iris, scale, r.u0, r.v0, r.u1, r.v1, c[0], c[1]));
            ridge_fraction(r, model.smudges[r.smudge].index, len, area, lambdas)
        })
        .collect();
    // The dust specks inside the footprint, as fractions of the iris area per radius bin of the halo kernel.
    let dust = [0usize, 1].map(|e| {
        let mut w = vec![0.0f64; HALO_RADIUS_BINS];
        let (Some(c), Some(bins)) = (centers[e], model.dust_bins[e].as_ref()) else { return w };
        if !(area > 0.0) {
            return w;
        }
        for i in 0..model.disc_count {
            if model.disc_element[i] as usize != e {
                continue;
            }
            let o = i * 4;
            if !inside_iris(&rig.iris, scale, model.discs[o] as f64 - c[0], model.discs[o + 1] as f64 - c[1]) {
                continue;
            }
            let r = model.discs[o + 2] as f64;
            w[bins.bin[i] as usize] += (PI * r * r) / area;
        }
        // The screen is the axial footprint's for every source, so the specks scatter u (1 - u) of the beam, u the fraction they leave uncovered (Shares::dust_open), shared among the bins by the area of the specks inside the footprint.
        let f: f64 = w.iter().sum();
        if f > 0.0 {
            let u = fractions.shares.dust_open(e);
            for v in w.iter_mut() {
                *v *= (u * (1.0 - u)) / f;
            }
        }
        w
    });
    OwnFractions { smudge, scratches, ridges, dust }
}

// Scattered fractions of the open iris for each element and component of a normalized rig, per wavelength, scatterFractions in core/contamination.js.
pub fn scatter_fractions(rig: &Rig, model: &Model, lambdas: &[f64]) -> Fractions {
    let scale = model.geometry.iris_scale;
    let iris = &rig.iris;
    let n = FRACTION_GRID;
    let step = (2.0 * scale) / n as f64;
    let mut samples = vec![];
    for y in 0..n {
        let v = -scale + (y as f64 + 0.5) * step;
        for x in 0..n {
            let u = -scale + (x as f64 + 0.5) * step;
            if inside_iris(iris, scale, u, v) {
                samples.push([u, v]);
            }
        }
    }
    let area = samples.len() as f64 * step * step;
    let fraction = |index: f64, rms_nm: f64, profile: &dyn Fn(f64, f64) -> f64| -> Vec<f64> {
        lambdas
            .iter()
            .map(|&lambda| {
                if samples.is_empty() {
                    return 0.0;
                }
                let mut sum = 0.0;
                for &[u, v] in &samples {
                    let m = profile(u, v);
                    if m <= 0.0 {
                        continue;
                    }
                    let p = film_phase(index, rms_nm * m, lambda);
                    sum += 1.0 - (-p * p).exp();
                }
                sum / samples.len() as f64
            })
            .collect()
    };
    let smudge = model.smudges.iter().map(|s| fraction(s.index, s.rms_nm, &|u, v| smudge_m(s, u, v))).collect();
    let haze = model.hazes.iter().map(|z| fraction(z.index, z.rms_nm, &|u, v| haze_m(z, u, v))).collect();
    let mut dust = [0.0; 2];
    for i in 0..model.disc_count {
        let o = i * 4;
        let u = model.discs[o] as f64;
        let v = model.discs[o + 1] as f64;
        let r = model.discs[o + 2] as f64;
        if area > 0.0 && inside_iris(iris, scale, u, v) {
            dust[model.disc_element[i] as usize] += (PI * r * r) / area;
        }
    }
    let scratches = (0..model.seg_count).map(|i| ScratchFraction { index: i, element: model.segs[i * 8 + 6] as usize }).collect();
    let mut shares = screen_shares(rig, model, &samples, area);
    shares.pane = pane_particles(rig, model.geometry.efl).depth;
    shares.inner = inner_particles(rig).map_or(0.0, |(_, depth)| depth);
    Fractions { iris_area_uv: area, dust, smudge, haze, scratches, shares }
}

// The shares of the screen over the axial iris (Shares), from the iris samples and area of scatter_fractions and its dust fractions, screenShares in core/contamination.js.
fn screen_shares(rig: &Rig, model: &Model, samples: &[[f64; 2]], area: f64) -> Shares {
    let scale = model.geometry.iris_scale;
    // The dust's mean intensity transmission per element, at the iris mask's texel, as fsIrisScreen draws it.
    let texel = 2.0 / IRIS_SIZE as f64;
    // Per element: all discs, the drops alone, and the specks alone.
    let mut open = [[0.0f64; 2]; 3];
    for &[u, v] in samples {
        let mut t = [[1.0f64; 2]; 3];
        if let Some(cell) = cell_index(model, u, v) {
            let dc = &model.disc_cells;
            for k in dc.start[cell] as usize..dc.start[cell + 1] as usize {
                let i = dc.index[k] as usize;
                let o = i * 4;
                let d = &model.discs;
                let e = model.disc_element[i] as usize;
                let x = 1.0 - disc_coverage(hypot2(u - d[o] as f64, v - d[o + 1] as f64), d[o + 2] as f64, texel);
                t[0][e] *= x;
                t[if model.disc_drop[i] != 0 { 1 } else { 2 }][e] *= x;
            }
        }
        for (o, t) in open.iter_mut().zip(t) {
            o[0] += t[0];
            o[1] += t[1];
        }
    }
    let depth = |open: [f64; 2]| open.map(|o| if samples.is_empty() || !(o > 0.0) { 0.0 } else { -(o / samples.len() as f64).ln() });
    let [dust, drops, specks] = open.map(depth);
    let covered = |hw: f64, len: f64| if area > 0.0 { (2.0 * hw * len) / area } else { 0.0 };
    let scratch = (0..model.seg_count)
        .map(|i| {
            let s = |k: usize| model.segs[i * 8 + k] as f64;
            covered(s(4), length_inside(&rig.iris, scale, s(0), s(1), s(2), s(3), 0.0, 0.0))
        })
        .collect();
    let ridge = model
        .ridges
        .iter()
        .map(|r| {
            let c = covered(r.hw, length_inside(&rig.iris, scale, r.u0, r.v0, r.u1, r.v1, 0.0, 0.0));
            let s = (film_phase(model.smudges[r.smudge].index, r.thickness_nm, AUTO_FOCUS_LAMBDA_NM) / 2.0).sin();
            1.0 - 4.0 * c * (1.0 - c) * s * s
        })
        .collect();
    let n = samples.len().max(1) as f64;
    let texture = model
        .textures
        .iter()
        .map(|t| {
            let (mut a, mut tt) = (0.0, 0.0);
            for &[u, v] in samples {
                let x = clamp01(t.image.sample_uv(u, v));
                a += x.sqrt();
                tt += x;
            }
            if samples.is_empty() {
                [1.0, 1.0]
            } else {
                [a / n, tt / n]
            }
        })
        .collect();
    let kept = |index: f64, rms_nm: f64, profile: &dyn Fn(f64, f64) -> f64| -> f64 {
        if samples.is_empty() {
            return 1.0;
        }
        let mut sum = 0.0;
        for &[u, v] in samples {
            let m = profile(u, v);
            let p = if m > 0.0 { film_phase(index, rms_nm * m, AUTO_FOCUS_LAMBDA_NM) } else { 0.0 };
            sum += (-p * p).exp();
        }
        sum / n
    };
    let smudge = model.smudges.iter().map(|s| kept(s.index, s.rms_nm, &|u, v| smudge_m(s, u, v))).collect();
    let haze = model.hazes.iter().map(|z| kept(z.index, z.rms_nm, &|u, v| haze_m(z, u, v))).collect();
    Shares { dust, drops, specks, scratch, ridge, texture, smudge, haze, pane: 0.0, inner: 0.0 }
}

// The RGB radial kernel of dust diffraction, dustHaloKernel in core/contamination.js.
// The element rows of dustHaloKernel (the axial iris's dust) are left out: every halo draws from its own row (dust_halo_rows).
struct HaloKernel {
    count: usize,
    scale_mm: f64,
    u_max: f64,
    extent_mm: f64,
    // Per element, one row per radius bin at unit weight (HALO_RADIUS_BINS rows of count texels).
    bin_rows: [Option<Vec<f32>>; 2],
    // The same rows per lamp spectrum (lampRows), each wavelength weighted by spectrum_unit_power times its CIE weights, in SPECTRUM_PRESETS order without smooth.
    lamp_rows: Vec<(&'static str, [Option<Vec<f32>>; 2])>,
}

// Builds the RGB radial kernel of dust diffraction for both elements of a normalized rig, for a layer of cols by rows pixels, dustHaloKernel in core/contamination.js.
fn dust_halo_kernel(rig: &Rig, model: &Model, lambdas: &[f64], cols: u32, rows: u32, fractions: &Fractions) -> Result<HaloKernel, Error> {
    let count = HALO_KERNEL_SIZE;
    let geo = &model.geometry;
    let weights = spectral_rgb_weights(lambdas, WorkingSpace::Rec709);
    let lamps: Vec<&'static str> = SPECTRUM_PRESETS.iter().copied().filter(|&n| n != "smooth").collect();
    let lamp_weights: Vec<Vec<[f64; 3]>> = lamps
        .iter()
        .map(|&n| {
            let unit = spectrum_unit_power(Some(n), lambdas, WorkingSpace::Rec709).unwrap_or_else(|| vec![0.0; lambdas.len()]);
            weights.iter().enumerate().map(|(w, c)| [c[0] * unit[w], c[1] * unit[w], c[2] * unit[w]]).collect()
        })
        .collect();
    let mut lamp_rows: Vec<(&'static str, [Option<Vec<f32>>; 2])> = lamps.iter().map(|&n| (n, [None, None])).collect();
    let pixel = ((rig.sensor.width / cols as f64) * (rig.sensor.height / rows as f64)).sqrt();
    let scale_mm = 0.5 * pixel;
    let extent_mm = hypot2(rig.sensor.width, rig.sensor.height);
    let u_max = (extent_mm / scale_mm).ln_1p();
    let mut bin_rows: [Option<Vec<f32>>; 2] = [None, None];
    let area = fractions.iris_area_uv;
    for e in 0..2 {
        let l = geo.elements[e].distance_mm;
        let Some(bins) = model.dust_bins[e].as_ref() else { continue };
        if !(area > 0.0) {
            continue;
        }
        let (lo, span) = (bins.lo, bins.span);
        let mut unit = vec![0f32; HALO_RADIUS_BINS * count * 4];
        let mut lamp_unit: Vec<Vec<f32>> = lamps.iter().map(|_| vec![0f32; HALO_RADIUS_BINS * count * 4]).collect();
        for i in 0..count {
            let r = scale_mm * ((i as f64 * u_max) / (count - 1) as f64).exp_m1();
            let theta = (r / l).atan();
            // The density per steradian becomes a density per mm^2 on the sensor with the paraxial factor 1 / L^2.
            for b in 0..HALO_RADIUS_BINS {
                let o = (b * count + i) * 4;
                for w in 0..lambdas.len() {
                    let lambda_mm = lambdas[w] * 1e-6;
                    let mut q = 0.0;
                    for j in 0..HALO_BIN_SAMPLES {
                        let radius = lo * (((b as f64 + (j as f64 + 0.5) / HALO_BIN_SAMPLES as f64) / HALO_RADIUS_BINS as f64) * span).exp();
                        q += airy(theta, radius, lambda_mm);
                    }
                    let p = (q / HALO_BIN_SAMPLES as f64) * (1.0 / (l * l));
                    for ch in 0..3 {
                        unit[o + ch] = (unit[o + ch] as f64 + weights[w][ch] * p) as f32;
                    }
                    for (j, lw) in lamp_weights.iter().enumerate() {
                        for ch in 0..3 {
                            lamp_unit[j][o + ch] = (lamp_unit[j][o + ch] as f64 + lw[w][ch] * p) as f32;
                        }
                    }
                }
            }
        }
        bin_rows[e] = Some(unit);
        for (j, rows) in lamp_unit.into_iter().enumerate() {
            lamp_rows[j].1[e] = Some(rows);
        }
    }
    Ok(HaloKernel { count, scale_mm, u_max, extent_mm, bin_rows, lamp_rows })
}

// The radii of a halo kernel's texels and their trapezoid half spans, haloTexels in core/contamination.js.
fn halo_texels(kernel: &HaloKernel) -> (Vec<f64>, Vec<f64>) {
    let n = kernel.count;
    let r: Vec<f64> = (0..n).map(|i| kernel.scale_mm * ((i as f64 * kernel.u_max) / (n - 1) as f64).exp_m1()).collect();
    let dr: Vec<f64> = (0..n).map(|j| 0.5 * (r[(j + 1).min(n - 1)] - r[j.saturating_sub(1)])).collect();
    (r, dr)
}

// The weights of a 2D Gaussian blur of standard deviation sigma mm on the texels of a halo kernel, haloBlurWeights in core/contamination.js.
// Texel i takes sum_j w_ij f_j, the trapezoid rule over rho of the radial form rho f(rho) / sigma^2 exp(-(r_i - rho)^2 / (2 sigma^2)) I0e(r_i rho / sigma^2), within HALO_BLUR_REACH sigma of r_i.
// Only the texels whose spacing to the next one is below HALO_BLUR_SPACING sigma get weights; farther out the row is kept as it is.
fn halo_blur_weights(r: &[f64], dr: &[f64], sigma: f64) -> Vec<Vec<(usize, f64)>> {
    let n = r.len();
    let s2 = sigma * sigma;
    let reach = HALO_BLUR_REACH * sigma;
    let mut rows = vec![];
    for i in 0..n - 1 {
        if r[i + 1] - r[i] >= HALO_BLUR_SPACING * sigma {
            break;
        }
        let mut row = vec![];
        for j in 0..n {
            let d = r[i] - r[j];
            if d > reach {
                continue;
            }
            if -d > reach {
                break;
            }
            row.push((j, (dr[j] * r[j] * (-(d * d) / (2.0 * s2)).exp() * bessel_i0e((r[i] * r[j]) / s2)) / s2));
        }
        rows.push(row);
    }
    rows
}

// Blurs one halo row (count texels of 4 channels) with halo_blur_weights and scales each channel back to the energy it had, the trapezoid sum of 2 pi r times the row, blurHaloRow in core/contamination.js.
fn blur_halo_row(row: &mut [f32], r: &[f64], dr: &[f64], weights: &[Vec<(usize, f64)>]) {
    let energy = |row: &[f64], ch: usize| -> f64 { (0..r.len()).map(|j| dr[j] * r[j] * row[j * 4 + ch]).sum() };
    let f: Vec<f64> = row.iter().map(|&v| v as f64).collect();
    let mut g = f.clone();
    for (i, w) in weights.iter().enumerate() {
        for ch in 0..4 {
            g[i * 4 + ch] = w.iter().map(|&(j, wj)| wj * f[j * 4 + ch]).sum();
        }
    }
    for ch in 0..4 {
        let (ef, eg) = (energy(&f, ch), energy(&g, ch));
        let k = if eg > 0.0 { ef / eg } else { 0.0 };
        for i in 0..r.len() {
            row[i * 4 + ch] = (g[i * 4 + ch] * k) as f32;
        }
    }
}

// Per halo kernel rows, dustHaloRows in core/contamination.js: halo k's row is the sum over radius bins of its weights times the kernel's unit row of that bin, of its source's spectrum.
// Each row is then blurred by its source's image and the pixel filter `sigma_px` mm, of combined standard deviation hypot(sigma_px, sigma) (blur_halo_row), as the scatter patterns are; a row whose combined deviation is 0 is kept.
fn dust_halo_rows(kernel: &HaloKernel, halos: &[Halo], sigma_px: f64) -> Vec<f32> {
    let n = kernel.count * 4;
    let mut data = vec![0f32; halos.len().max(1) * n];
    let (r, dr) = halo_texels(kernel);
    let mut blurs: HashMap<u64, Vec<Vec<(usize, f64)>>> = HashMap::new();
    for (k, h) in halos.iter().enumerate() {
        if let Some(row) = &h.fixed {
            data[k * n..(k + 1) * n].copy_from_slice(row);
        }
        let rows = match h.spectrum.as_deref() {
            None => &kernel.bin_rows,
            Some(name) => match kernel.lamp_rows.iter().find(|(n, _)| *n == name) {
                Some((_, r)) => r,
                None => &kernel.bin_rows,
            },
        };
        let unit = rows[h.element].as_ref();
        if unit.is_none() && h.fixed.is_none() {
            continue;
        }
        for (b, &w) in h.weights.iter().enumerate() {
            let Some(unit) = unit else { break };
            if !(w > 0.0) {
                continue;
            }
            for i in 0..n {
                data[k * n + i] = (data[k * n + i] as f64 + w * unit[b * n + i] as f64) as f32;
            }
        }
        let sigma = hypot2(sigma_px, h.sigma);
        if !(sigma > 0.0) {
            continue;
        }
        let weights = blurs.entry(sigma.to_bits()).or_insert_with(|| halo_blur_weights(&r, &dr, sigma));
        blur_halo_row(&mut data[k * n..(k + 1) * n], &r, &dr, weights);
    }
    data
}

// Center and energy of an emitter's patterns of one element.
#[derive(Clone, Copy, Debug)]
struct PatternSource {
    x: f64,
    y: f64,
    energy: [f64; 3],
    // The energy at the source's layer color (emitter_layer_color), for the gray rows of the rear drops and dust.
    color: [f64; 3],
    // Standard deviation in mm of the source's image, sourceSigma in core/contamination.js.
    sigma: f64,
}

// Standard deviation in mm along any axis of the image of an emitter's disc, sourceSigma in core/contamination.js.
fn source_sigma(emitter: &Emitter, efl: f64) -> f64 {
    let a = if emitter.angular_radius > 0.0 { emitter.angular_radius.min(0.49 * PI) } else { 0.0 };
    (efl * a.tan()) / 2.0
}

// Energy and center of an emitter's patterns, on either element, patternSource in core/contamination.js: the energy its light on the sensor carries (optics::source_share: what its direct path delivers, or all of it for a source the plate holds), centered on its chief ray hit.
// Small angle scatter follows the source's own path through the rest of the lens, so the scatter of either element is a share of the light the direct path carries.
// The energy of a lamp emitter is taken at its luminance in every channel (emitter_layer_scale), since its patterns carry the color of its spectrum per wavelength.
fn pattern_source(
    rig: &Rig,
    emitter: &Emitter,
    efl: f64,
    plate_loaded: bool,
    lambdas: &[f64],
    delivered: &mut HashMap<i64, f64>,
) -> Result<Option<PatternSource>, Error> {
    let scale = emitter_layer_scale(emitter.radiance, lamp_name(emitter), WorkingSpace::Rec709);
    let Some(energy) = emitter_energy_with(rig, emitter, efl, scale) else { return Ok(None) };
    let rgb = emitter_layer_color(emitter.radiance, lamp_name(emitter), lambdas, WorkingSpace::Rec709);
    let color = emitter_energy_with(rig, emitter, efl, rgb).unwrap_or([0.0; 3]);
    let sigma = source_sigma(emitter, efl);
    let Some(hit) = chief_ray_image(rig, emitter, AUTO_FOCUS_LAMBDA_NM)? else { return Ok(None) };
    let share = source_share(rig, emitter, plate_loaded, delivered)?;
    if !(share > 0.0) {
        return Ok(None);
    }
    Ok(Some(PatternSource { x: hit.x, y: hit.y, energy: energy.map(|v| v * share), color: color.map(|v| v * share), sigma }))
}

// The lamp spectrum of an emitter, or None for the smooth spectrum.
fn lamp_name(e: &Emitter) -> Option<&str> {
    match e.spectrum.as_deref() {
        None | Some("smooth") => None,
        Some(n) => Some(n),
    }
}

// A dust diffraction halo of one emitter and element, with the radius bin weights of the dust in its source's footprint and its source's lamp spectrum (None for smooth).
#[derive(Clone, Debug)]
struct Halo {
    x: f64,
    y: f64,
    element: usize,
    weights: Vec<f64>,
    spectrum: Option<String>,
    color: [f64; 3],
    // Standard deviation in mm of the source's image.
    sigma: f64,
    // A row of its own in place of the radius bins: the cone of the rear element's drops or the diffuse veil of its dust (rear_rows).
    fixed: Option<Rc<Vec<f32>>>,
}

// A scatter pattern of one emitter: smudge or haze scatter, or a scratch streak.
#[derive(Clone, Copy, Debug)]
struct Scatter {
    x: f64,
    y: f64,
    axis: [f64; 2],
    width_a: f64,
    width_b: f64,
    // Angular spread of the pattern's directions as a standard deviation (spreadOf); scatterDensity in core/contamination.js.
    wedge: f64,
    // Exponent of a K-correlation pattern.
    exponent: f64,
    // Standard deviation in mm of the source's image.
    sigma: f64,
    // A scratch streak's width spread.
    spread: f64,
    // A K-correlation pattern's factor normalizations (kcorrShape).
    shape: [f64; 2],
    kind: u32,
    component: u32,
    color: [f64; 3],
}

// Which of a source's own fractions a per source pattern takes (sourceFractions).
#[derive(Clone, Copy, Debug)]
enum OwnFraction {
    Smudge(usize),
    Scratch(usize),
    Ridge(usize),
}

// A scatter pattern before it is placed at an emitter: haze has one component for every source, smudges and scratches one per source (own).
#[derive(Clone, Copy, Debug)]
struct ScatterDef {
    element: usize,
    kind: u32,
    component: Option<u32>,
    own: Option<OwnFraction>,
    axis: [f64; 2],
    width_a: f64,
    width_b: f64,
    wedge: f64,
    exponent: f64,
    spread: f64,
    shape: [f64; 2],
    gain: f64,
}

// Per emitter patterns of the contamination, contaminationSources in core/contamination.js.
struct Sources {
    halos: Vec<Halo>,
    // Glare layer entries first, then the scratch streaks.
    scatter: Vec<Scatter>,
    glare_scatter: usize,
    // Per component, one fraction per wavelength, as the Float32Array stores them.
    fractions: Vec<f32>,
}

// The key of a source's own fractions in a model's cache: the bits of its footprint centers on the two elements, the only input of source_fractions that differs between the sources of one model.
type CentersKey = [Option<[u64; 2]>; 2];

fn centers_key(centers: &[Option<[f64; 2]>; 2]) -> CentersKey {
    centers.map(|c| c.map(|[u, v]| [u.to_bits(), v.to_bits()]))
}

// Own fractions kept per model before the cache is emptied.
const OWN_FRACTIONS_KEPT: usize = 8192;

// Returns the per emitter patterns of the contamination of a normalized rig, contaminationSources in core/contamination.js.
// `own_cache` keeps each source's own fractions by its footprint centers; it must belong to the model, lambdas, and rig iris given.
#[allow(clippy::too_many_arguments)]
fn contamination_sources(
    rig: &Rig,
    model: &Model,
    emitters: &[Emitter],
    lambdas: &[f64],
    fractions: &Fractions,
    own_cache: &mut HashMap<CentersKey, Rc<OwnFractions>>,
    delivered: &mut HashMap<i64, f64>,
    plate_loaded: bool,
    rear_rows: &[Option<Rc<Vec<f32>>>; 2],
) -> Result<Sources, Error> {
    let geo = &model.geometry;
    let efl = geo.efl;
    // Every pattern carries contamination.gain and is drawn into the contamination layer whether or not the starburst and the glare are on.
    // A component's scatter is weighted by the specular share of the other components (Shares::others), and the glare takes its share of the scattered light as it takes the specular light (glare_share).
    let sh = &fractions.shares;
    let gain = rig.contamination.gain * (1.0 - glare_share(rig));
    let weight = |own: f64| gain * sh.others(model, own);
    let mut components: Vec<Vec<f64>> = vec![];
    let mut defs: Vec<ScatterDef> = vec![];
    let nm = 1e-6;
    {
        for k in 0..fractions.smudge.len() {
            let s = &model.smudges[k];
            let l = geo.elements[s.element].distance_mm;
            let across = s.wipe + PI / 2.0;
            // A Gaussian correlation of length l scatters a Gaussian of standard deviation L lambda / (sqrt 2 pi l); a K-correlation spectrum has the scale L lambda / (2 pi l).
            let kcorr = s.tail_exponent > 1.0;
            let d = if kcorr { 2.0 * PI } else { std::f64::consts::SQRT_2 * PI };
            defs.push(ScatterDef {
                element: s.element,
                kind: if kcorr { SCATTER_KCORR } else { SCATTER_GAUSSIAN },
                component: None,
                own: Some(OwnFraction::Smudge(k)),
                axis: [across.cos(), across.sin()],
                width_a: (l * nm) / (d * s.streak_width_um * 1e-3),
                width_b: (l * nm) / (d * s.streak_length_um * 1e-3),
                wedge: 0.0,
                exponent: if kcorr { s.tail_exponent } else { 0.0 },
                spread: 0.0,
                shape: if kcorr { kcorr_shape(s.tail_exponent) } else { [0.0, 0.0] },
                gain: weight(sh.smudge[k]),
            });
        }
        for (k, f) in fractions.haze.iter().enumerate() {
            let z = &model.hazes[k];
            let l = geo.elements[z.element].distance_mm;
            let w = (l * nm) / (std::f64::consts::SQRT_2 * PI * z.correlation_um * 1e-3);
            components.push(f.clone());
            defs.push(ScatterDef {
                element: z.element,
                kind: SCATTER_GAUSSIAN,
                component: Some((components.len() - 1) as u32),
                own: None,
                axis: [1.0, 0.0],
                width_a: w,
                width_b: w,
                wedge: 0.0,
                exponent: 0.0,
                spread: 0.0,
                shape: [0.0, 0.0],
                gain: weight(sh.haze[k]),
            });
        }
        // A smudge ridge piece diffracts as a scratch piece does.
        for (i, r) in model.ridges.iter().enumerate() {
            let l = geo.elements[r.element].distance_mm;
            let r_mm = geo.elements[r.element].pupil_radius_mm;
            let across = r.dir + PI / 2.0;
            defs.push(ScatterDef {
                element: r.element,
                kind: SCATTER_SCRATCH,
                component: None,
                own: Some(OwnFraction::Ridge(i)),
                axis: [across.cos(), across.sin()],
                width_a: (l * nm) / (2.0 * r.hw * r_mm),
                width_b: (l * nm) / (r.len * r_mm * (2.0 * PI).sqrt()),
                wedge: spread_of(r.turn),
                exponent: 0.0,
                spread: 0.0,
                shape: [0.0, 0.0],
                gain: weight(sh.ridge[i]),
            });
        }
    }
    let glare_defs = defs.len();
    {
        for f in &fractions.scratches {
            let e = f.element;
            let l = geo.elements[e].distance_mm;
            let r_mm = geo.elements[e].pupil_radius_mm;
            let o = f.index * 8;
            let w_mm = 2.0 * model.segs[o + 4] as f64 * r_mm;
            let l_mm = model.segs[o + 7] as f64 * r_mm;
            let across = model.seg_angle[f.index] + PI / 2.0;
            defs.push(ScatterDef {
                element: e,
                kind: SCATTER_SCRATCH,
                component: None,
                own: Some(OwnFraction::Scratch(f.index)),
                axis: [across.cos(), across.sin()],
                width_a: (l * nm) / w_mm,
                width_b: (l * nm) / (l_mm * (2.0 * PI).sqrt()),
                wedge: spread_of(model.seg_turn[f.index]),
                exponent: 0.0,
                spread: model.seg_spread[f.index],
                shape: [0.0, 0.0],
                gain: weight(sh.scratch_specular(model, f.index)),
            });
        }
    }
    let mut halos = vec![];
    let mut glare_scatter = vec![];
    let mut scatter = vec![];
    let samples = source_samples(rig, model);
    // Component rows of the shared components weighted by a lamp spectrum, by component and spectrum.
    let mut lamp_components: Vec<((u32, String), u32)> = vec![];
    for em in emitters {
        let lamp = lamp_name(em);
        let unit = lamp.and_then(|n| spectrum_unit_power(Some(n), lambdas, WorkingSpace::Rec709));
        // A component row for this source: the fractions for the smooth spectrum, times the lamp's unit power for a lamp.
        let weigh = |f: &Vec<f64>| -> Vec<f64> {
            match &unit {
                Some(u) => f.iter().enumerate().map(|(w, &v)| v * u[w]).collect(),
                None => f.clone(),
            }
        };
        // The rear element source is traced only when a pattern needs it, as sourceOf does.
        let source = pattern_source(rig, em, efl, plate_loaded, lambdas, delivered)?;
        let source_of = |_e: usize| -> Result<Option<PatternSource>, Error> { Ok(source) };
        // This source's own fractions, from its footprints on the two elements, made when a pattern first needs them.
        let mut own: Option<Rc<OwnFractions>> = None;
        macro_rules! own_fractions {
            () => {{
                if own.is_none() {
                    let rear = source_of(1)?;
                    let centers = [footprint_center(geo, em, 0, None), rear.and_then(|r| footprint_center(geo, em, 1, Some([r.x, r.y])))];
                    let key = centers_key(&centers);
                    let kept = match own_cache.get(&key) {
                        Some(f) => f.clone(),
                        None => {
                            if own_cache.len() >= OWN_FRACTIONS_KEPT {
                                own_cache.clear();
                            }
                            let f = Rc::new(source_fractions(rig, model, lambdas, &samples, centers, fractions));
                            own_cache.insert(key, f.clone());
                            f
                        }
                    };
                    own = Some(kept);
                }
                own.as_ref().unwrap()
            }};
        }
        // Each source's dust halo comes from the specks inside its own footprint, as a kernel row of its own.
        {
            for e in 0..2 {
                if !(fractions.dust[e] > 0.0) {
                    continue;
                }
                let Some(p) = source_of(e)? else { continue };
                let weights = own_fractions!().dust[e].clone();
                if !weights.iter().any(|&w| w > 0.0) {
                    continue;
                }
                let w = weight(sh.dust_open(e).powi(2));
                halos.push(Halo {
                    x: p.x,
                    y: p.y,
                    element: e,
                    weights,
                    spectrum: lamp.map(|n| n.to_string()),
                    color: p.energy.map(|v| v * w),
                    sigma: p.sigma,
                    fixed: None,
                });
            }
            // The rear element's drops send the light they cover into their cone, and its dust the share `diffuse` of the light it blocks into a Lambertian lobe, both centered on the source's image (rear_rows); the screen is the axial footprint's, so the covered fractions are the axial ones.
            if let Some(p) = source_of(1)? {
                let w = weight(sh.dust_open(1).powi(2));
                let shares = [sh.drops_covered(1), sh.specks_covered(1) * rig.contamination.rear.dust.diffuse];
                for (row, share) in rear_rows.iter().zip(shares) {
                    let Some(row) = row else { continue };
                    if !(share > 0.0) {
                        continue;
                    }
                    halos.push(Halo {
                        x: p.x,
                        y: p.y,
                        element: 1,
                        weights: vec![],
                        spectrum: None,
                        color: p.color.map(|v| v * w * share),
                        sigma: p.sigma,
                        fixed: Some(row.clone()),
                    });
                }
            }
        }
        for (k, d) in defs.iter().enumerate() {
            let Some(p) = source_of(d.element)? else { continue };
            // (component, axis, wedge) of each pattern this definition draws for this source.
            let mut placed: Vec<(u32, [f64; 2], f64)> = vec![];
            match d.component {
                Some(c) => match lamp {
                    None => placed.push((c, d.axis, d.wedge)),
                    Some(n) => {
                        let key = (c, n.to_string());
                        let at = match lamp_components.iter().find(|(k, _)| *k == key) {
                            Some(&(_, at)) => at,
                            None => {
                                let row = weigh(&components[c as usize]);
                                components.push(row);
                                let at = (components.len() - 1) as u32;
                                lamp_components.push((key, at));
                                at
                            }
                        };
                        placed.push((at, d.axis, d.wedge));
                    }
                },
                None => {
                    let own = own_fractions!();
                    let mut single = |f: &Vec<f64>| {
                        if f.iter().any(|&v| v > 0.0) {
                            components.push(weigh(f));
                            placed.push(((components.len() - 1) as u32, d.axis, d.wedge));
                        }
                    };
                    match d.own {
                        // One pattern per direction bin of the smudge's streaks, each across its own bin's direction and spread over its bin's width when the wipe is curved.
                        Some(OwnFraction::Smudge(i)) => {
                            let wedge = if model.smudges[i].wipe_radius > 0.0 { spread_of(PI / WIPE_BINS as f64) } else { 0.0 };
                            for (across, f) in &own.smudge[i] {
                                components.push(weigh(f));
                                placed.push(((components.len() - 1) as u32, [across.cos(), across.sin()], wedge));
                            }
                        }
                        Some(OwnFraction::Scratch(i)) => single(&own.scratches[i]),
                        Some(OwnFraction::Ridge(i)) => single(&own.ridges[i]),
                        None => {}
                    }
                }
            }
            for (component, axis, wedge) in placed {
                let entry = Scatter {
                    x: p.x,
                    y: p.y,
                    axis,
                    width_a: d.width_a,
                    width_b: d.width_b,
                    wedge,
                    exponent: d.exponent,
                    sigma: p.sigma,
                    spread: d.spread,
                    shape: d.shape,
                    kind: d.kind,
                    component,
                    color: p.energy.map(|v| v * d.gain),
                };
                if k < glare_defs {
                    glare_scatter.push(entry);
                } else {
                    scatter.push(entry);
                }
            }
        }
    }
    let wave_count = lambdas.len();
    let mut table = vec![0f32; components.len().max(1) * wave_count];
    for (k, f) in components.iter().enumerate() {
        for (w, &v) in f.iter().enumerate() {
            table[k * wave_count + w] = v as f32;
        }
    }
    let glare_count = glare_scatter.len();
    glare_scatter.extend(scatter);
    Ok(Sources { halos, scatter: glare_scatter, glare_scatter: glare_count, fractions: table })
}

// Distance in mm along a scratch streak beyond which it stays below min_value in the displayed layer at exposure_gain, streakReach in core/contamination.js.
fn streak_reach(s: &Scatter, peak_fraction: f64, lambda_max_nm: f64, sigma_px: f64, min_value: f64, exposure_gain: f64) -> f64 {
    if !(min_value > 0.0) {
        return f64::INFINITY;
    }
    let sp = hypot2(sigma_px, s.sigma);
    let widest = if s.spread > 0.0 { (-s.spread * WIDTH_NODES[0]).exp() } else { 1.0 };
    let k = s.width_a * lambda_max_nm * widest;
    let sb = hypot2(s.width_b * lambda_max_nm, sp);
    let peak = s.color[0].max(s.color[1]).max(s.color[2]) * peak_fraction * exposure_gain;
    let pi = std::f64::consts::PI;
    let bound = (peak * k * (pi / (2.0 * std::f64::consts::SQRT_2))) / (2.0 * pi * pi * (2.0 * pi).sqrt() * sb);
    (bound.max(0.0) / min_value).sqrt()
}

// Half extents in mm of a scatter pattern along its axis and across it at the longest wavelength, on a sensor of `sensor` [width, height] mm, scatterExtent in core/contamination.js; a scratch streak stops at `reach` when that is shorter than its zeros.
fn scatter_extent(s: &Scatter, lambda_max_nm: f64, sigma_px: f64, sensor: [f64; 2], reach: f64) -> [f64; 2] {
    let sp = hypot2(sigma_px, s.sigma);
    if s.kind == SCATTER_SCRATCH {
        let widest = if s.spread > 0.0 { (-s.spread * WIDTH_NODES[0]).exp() } else { 1.0 };
        let along = (SCRATCH_ZEROS * s.width_a * lambda_max_nm * widest).min(reach) + 2.0 * sp;
        let (b, w) = (s.width_b * lambda_max_nm, s.wedge * along);
        return [along, SCATTER_REACH * (b * b + sp * sp + w * w).sqrt()];
    }
    let sa = hypot2(s.width_a * lambda_max_nm, sp);
    let sb = hypot2(s.width_b * lambda_max_nm, sp);
    if s.kind == SCATTER_KCORR {
        let q = ((SCATTER_REACH * SCATTER_REACH) / (s.exponent - 1.0)).exp_m1().sqrt();
        let frame = hypot2(s.x.abs() + sensor[0] / 2.0, s.y.abs() + sensor[1] / 2.0);
        return [(q * sa).min(frame), (q * hypot2(sb, s.wedge * q * sa)).min(frame)];
    }
    [SCATTER_REACH * sa, SCATTER_REACH * hypot2(sb, s.wedge * SCATTER_REACH * sa)]
}

// The iris screen tables for an iris mask of `size` texels per side, with the uniform mask gain of the screen's shares (Shares::mask_gain) and the screen's specular share (Shares::specular).
fn screen_section(model: &Model, shares: &Shares, size: u32) -> scene::DustScreen {
    let g = model.grid;
    let dc = &model.disc_cells;
    let sc = &model.seg_cells;
    let n0 = g * g + 1;
    let mut cells = Vec::with_capacity(n0 + dc.index.len() + n0 + sc.index.len());
    cells.extend_from_slice(&dc.start);
    cells.extend_from_slice(&dc.index);
    let seg_start = n0 + dc.index.len();
    cells.extend_from_slice(&sc.start);
    cells.extend_from_slice(&sc.index);
    let mut p = Words::zeros(SCREEN_PARAMS_BYTES / 4);
    p.f(0, size as f64);
    p.f(1, 2.0 / size as f64);
    p.u(2, g as u32);
    p.u(3, model.disc_count as u32);
    p.u(4, model.seg_count as u32);
    // The kernel draws the procedural smudges and hazes; the textured ones are in the composed screen.
    let procedural: Vec<&Smudge> = model.smudges.iter().filter(|s| s.image.is_none()).collect();
    p.u(5, procedural.len() as u32);
    p.u(6, model.composed.is_some() as u32);
    p.u(7, n0 as u32);
    p.u(8, seg_start as u32);
    p.u(9, (seg_start + n0) as u32);
    let mut haze = 1.0;
    for z in model.hazes.iter().filter(|z| z.image.is_none()) {
        let ph = (2.0 * PI * (z.index - 1.0) * z.rms_nm) / AUTO_FOCUS_LAMBDA_NM;
        haze *= (-ph * ph).exp();
    }
    p.f(10, haze);
    p.f(11, shares.mask_gain(model));
    for (k, s) in procedural.iter().take(2).enumerate() {
        p.fs(12 + 4 * k, &[s.cx, s.cy, s.radius, (2.0 * PI * (s.index - 1.0) * s.rms_nm) / AUTO_FOCUS_LAMBDA_NM]);
    }
    scene::DustScreen {
        params: Blob(p.bytes()),
        discs: Blob(padded16(f32_bytes(&model.discs))),
        segs: Blob(padded16(f32_bytes(&model.segs))),
        cells: Blob(padded16(u32_bytes(&cells))),
        composed: model.composed.as_ref().map(|c| scene::Image1 { width: c.width, height: c.height, data: Blob(f32_bytes(&c.data)) }),
        specular: shares.specular(model),
    }
}

// The diffraction and scatter tables for a layer of cols by rows pixels with pre-scale 1.
// `fractions` are the scatter_fractions of the model and `kernel` its dust_halo_kernel at the layer size.
#[allow(clippy::too_many_arguments)]
fn lens_section(
    ctx: &StageContext,
    model: &Model,
    layer: [u32; 2],
    fractions: &Fractions,
    kernel: &HaloKernel,
    kept_disks: Option<&KeptDisks>,
    own_cache: &mut HashMap<CentersKey, Rc<OwnFractions>>,
    delivered: &mut HashMap<i64, f64>,
) -> Result<scene::DustLens, Error> {
    let rig = ctx.rig;
    let lambdas = ctx.lambdas;
    let pre_scale = 1.0;
    let sigma_px = DUST_SCATTER_SIGMA_PIXELS * ((rig.sensor.width / layer[0] as f64) * (rig.sensor.height / layer[1] as f64)).sqrt();
    let rows = rear_rows(rig, model, kernel, kept_disks);
    let sources = contamination_sources(rig, model, ctx.emitters, lambdas, fractions, own_cache, delivered, ctx.plate.is_some(), &rows)?;
    let disks = match kept_disks {
        Some(kd) => disk_section(ctx, model, fractions, kd, layer, delivered)?,
        None => None,
    };
    let lmax = lambdas.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    let hw = HALO_BYTES / 4;
    let mut hd = Words::zeros(sources.halos.len().max(1) * hw);
    for (k, h) in sources.halos.iter().enumerate() {
        let o = k * hw;
        hd.f(o, h.x);
        hd.f(o + 1, h.y);
        hd.u(o + 2, k as u32);
        hd.fs(o + 4, &h.color.map(|v| v * pre_scale));
    }
    let sw = SCATTER_BYTES / 4;
    let mut sd = Words::zeros(sources.scatter.len().max(1) * sw);
    // A scratch streak stops where it stays below contamination.minValue at render.exposure (streak_reach).
    let exposure_gain = 2f64.powf(rig.render.exposure);
    let wave_count = lambdas.len();
    let peak_fraction = |s: &Scatter| -> f64 {
        let row = s.component as usize * wave_count;
        sources.fractions[row..row + wave_count].iter().fold(0.0f64, |m, &v| m.max(v as f64))
    };
    for (k, s) in sources.scatter.iter().enumerate() {
        let o = k * sw;
        let reach = if s.kind == SCATTER_SCRATCH {
            streak_reach(s, peak_fraction(s), lmax, sigma_px, rig.contamination.min_value, exposure_gain)
        } else {
            f64::INFINITY
        };
        let [ea, eb] = scatter_extent(s, lmax, sigma_px, [rig.sensor.width, rig.sensor.height], reach);
        sd.fs(o, &[s.x, s.y, s.axis[0], s.axis[1], s.width_a, s.width_b, ea, eb]);
        sd.u(o + 8, s.kind);
        sd.u(o + 9, s.component);
        // Words 13 and 14: a scratch streak's width spread, or a K-correlation pattern's normalizations (kernels/contamination.wgsl Scatter).
        let shape = if s.kind == SCATTER_KCORR { s.shape } else { [s.spread, 0.0] };
        sd.fs(o + 10, &[s.wedge, s.exponent, s.sigma, shape[0], shape[1]]);
        sd.fs(o + 16, &s.color.map(|v| v * pre_scale));
    }
    let weights = spectral_rgb_weights(lambdas, WorkingSpace::Rec709);
    let mut wd = Words::zeros(lambdas.len() * 4);
    for (w, &l) in lambdas.iter().enumerate() {
        wd.fs(w * 4, &[l, weights[w][0], weights[w][1], weights[w][2]]);
    }

    let mut hp = Words::zeros(HALO_PARAMS_BYTES / 4);
    hp.fs(0, &[rig.sensor.width, rig.sensor.height, kernel.scale_mm, kernel.u_max, kernel.extent_mm, kernel.count as f64]);
    let mut sp = Words::zeros(SCATTER_PARAMS_BYTES / 4);
    sp.fs(0, &[rig.sensor.width, rig.sensor.height, sigma_px]);
    sp.u(3, lambdas.len() as u32);

    Ok(scene::DustLens {
        halo_params: Blob(hp.bytes()),
        halos: Blob(padded16(hd.bytes())),
        halo_count: sources.halos.len() as u32,
        // One kernel row per halo (dust_halo_rows); the halo's element word names its row.
        kernel: scene::Kernel1d { count: kernel.count as u32, data: Blob(f32_bytes(&dust_halo_rows(kernel, &sources.halos, sigma_px))) },
        scatter_params: Blob(sp.bytes()),
        scatter: Blob(padded16(sd.bytes())),
        waves: Blob(padded16(wd.bytes())),
        fractions: Blob(padded16(f32_bytes(&sources.fractions))),
        glare_scatter: sources.glare_scatter as u32,
        streaks: (sources.scatter.len() - sources.glare_scatter) as u32,
        disks,
    })
}

// The kernel rows of the rear element's drop cone and dust veil on the sensor at the rear distance D, per unit of energy and mm^2, or None for an element without them, rearRows in core/contamination.js.
// A ray turned by the angle delta at the rear element lands D tan(delta) from the source's image, so a lobe f(delta) per steradian lands as f(delta) cos^3(delta) / D^2 per mm^2.
// The cone is the drops' (disks::drop_cone); the veil is the Lambertian lobe cos(delta) / pi of the share `diffuse` of the light the dust blocks.
fn rear_rows(rig: &Rig, model: &Model, kernel: &HaloKernel, kept: Option<&KeptDisks>) -> [Option<Rc<Vec<f32>>>; 2] {
    let d = model.geometry.elements[1].distance_mm;
    let (r, _) = halo_texels(kernel);
    let row = |f: &dyn Fn(f64) -> f64| -> Rc<Vec<f32>> {
        let mut out = vec![0f32; kernel.count * 4];
        for (i, &ri) in r.iter().enumerate() {
            let delta = (ri / d).atan();
            let c = delta.cos();
            let v = (f(delta) * c * c * c / (d * d)) as f32;
            out[i * 4..i * 4 + 3].copy_from_slice(&[v, v, v]);
        }
        Rc::new(out)
    };
    let cone = kept.and_then(|k| k.cones[1].as_ref()).map(|cone| row(&|delta| disks::cone_at(cone, delta)));
    let dust = &rig.contamination.rear.dust;
    let specks = (0..model.disc_count).any(|i| model.disc_element[i] == 1 && model.disc_drop[i] == 0);
    let veil = if dust.enabled && dust.diffuse > 0.0 && specks { Some(row(&|delta| delta.cos() / PI)) } else { None };
    [cone, veil]
}

// The disk tables of the front element for a pattern layer of `layer` pixels, diskSection in core/contamination.js, or None without drops or diffuse dust there.
// Each source's irradiance on the front element is its entering energy (emitter_energy at its layer color) over the open area of the entrance pupil, times contamination.gain, the throughput of the axial direct path, the glare's share, and the specular share of the components off the front element's discs (Shares::others), the same for every particle.
// While the plate is the primary image (a plate loaded and render.primarySource not "emitters") the sources the plate holds are left out and the plate lights the drops instead, as PLATE_LIGHT_COLS columns of cells, each a source at its center with its summed energy.
fn disk_section(
    ctx: &StageContext,
    model: &Model,
    fractions: &Fractions,
    kd: &KeptDisks,
    layer: [u32; 2],
    delivered: &mut HashMap<i64, f64>,
) -> Result<Option<scene::DustDisks>, Error> {
    let Some(table) = &kd.table else { return Ok(None) };
    if kd.particles.is_empty() {
        return Ok(None);
    }
    let rig = ctx.rig;
    let geo = &model.geometry;
    let efl = geo.efl;
    let sh = &fractions.shares;
    let r_mm = geo.elements[0].pupil_radius_mm;
    let open = fractions.iris_area_uv * r_mm * r_mm;
    if !(open > 0.0) {
        return Ok(None);
    }
    let axial = delivered_share(rig, &[0.0, 0.0, -1.0], delivered)?;
    let k = (rig.contamination.gain * (1.0 - glare_share(rig)) * sh.others(model, sh.dust_open(0).powi(2)) * axial) / open;
    let pixel = ((rig.sensor.width / layer[0] as f64) * (rig.sensor.height / layer[1] as f64)).sqrt();
    let sigma_px = DUST_SCATTER_SIGMA_PIXELS * pixel;
    let plate_light = ctx.plate.is_some() && rig.render.primary_source != "emitters";
    // The cone of each class: the front element's drops and the pane's.
    let classes = [kd.cones[0].as_ref(), kd.cones[2].as_ref()];
    let cone = classes.iter().copied().flatten().next();
    let mut sources: Vec<DiskSource> = vec![];
    let mut dust = [0.0f64; 3];
    for em in ctx.emitters {
        if plate_light && crate::meshes::from_plate(em) {
            continue;
        }
        let rgb = emitter_layer_color(em.radiance, lamp_name(em), ctx.lambdas, WorkingSpace::Rec709);
        let Some(e) = emitter_energy_with(rig, em, efl, rgb) else { continue };
        let color = e.map(|v| v * k);
        for c in 0..3 {
            dust[c] += color[c];
        }
        // Centered on the chief ray hit, or on the paraxial image of the direction when no chief ray reaches the sensor.
        let d = crate::optics::normalize3(em.dir);
        let [x, y] = match chief_ray_image(rig, em, AUTO_FOCUS_LAMBDA_NM)? {
            Some(h) if h.x.is_finite() && h.y.is_finite() => [h.x, h.y],
            _ => [(efl * d[0]) / d[2], (efl * d[1]) / d[2]],
        };
        sources.push(DiskSource { x, y, edge: 12f64.sqrt() * hypot2(sigma_px, source_sigma(em, efl)), color });
    }
    // The emitters are the point sources whose light carries speckle; the plate's cells, wide sources, follow them in the list.
    let points = sources.len();
    if plate_light {
        if let Some(plate) = ctx.plate {
            let (w, h) = (plate.width as usize, plate.height as usize);
            let ch = (plate.data.len() as f64 / (w * h) as f64).round() as usize;
            let cols = disks::PLATE_LIGHT_COLS;
            let rows = ((cols as f64 * rig.sensor.height) / rig.sensor.width).round().max(1.0) as usize;
            let texel = (rig.sensor.width / w as f64) * (rig.sensor.height / h as f64);
            let mut cells = vec![[0.0f64; 3]; cols * rows];
            for y in 0..h {
                let cy = ((y * rows) / h).min(rows - 1);
                for x in 0..w {
                    let cx = ((x * cols) / w).min(cols - 1);
                    let o = (y * w + x) * ch;
                    for c in 0..3 {
                        let v = plate.data[o + c] as f64;
                        if v.is_finite() && v > 0.0 {
                            cells[cy * cols + cx][c] += v * texel;
                        }
                    }
                }
            }
            let (cw, chh) = (rig.sensor.width / cols as f64, rig.sensor.height / rows as f64);
            for (i, e) in cells.iter().enumerate() {
                if !(e[0] + e[1] + e[2] > 0.0) {
                    continue;
                }
                let color = e.map(|v| v * k);
                for c in 0..3 {
                    dust[c] += color[c];
                }
                if cone.is_none() {
                    continue;
                }
                let (col, row) = ((i % cols) as f64 + 0.5, (i / cols) as f64 + 0.5);
                let x = (0.5 - col / cols as f64) * rig.sensor.width;
                let y = (row / rows as f64 - 0.5) * rig.sensor.height;
                sources.push(DiskSource { x, y, edge: hypot2(cw, chh), color });
            }
        }
    }
    let diffuse = kd.particles.iter().any(|p| p.dust > 0.0);
    if (cone.is_none() || sources.is_empty()) && !(diffuse && dust.iter().any(|&v| v > 0.0)) {
        return Ok(None);
    }
    let reach_angle = classes.iter().flatten().fold(0.0f64, |m, c| m.max(c.max));
    let sw = disks::DISK_SOURCE_BYTES / 4;
    let mut sd = Words::zeros(sources.len().max(1) * sw);
    for (i, s) in sources.iter().enumerate() {
        let reach = efl * reach_angle.min(0.49 * PI).tan() + s.edge;
        sd.fs(i * sw, &[s.x, s.y, s.edge, reach, s.color[0], s.color[1], s.color[2]]);
    }
    let pw = disks::DISK_PARTICLE_FLOATS;
    let mut pd = Words::zeros(kd.particles.len().max(1) * pw);
    for (i, p) in kd.particles.iter().enumerate() {
        pd.fs(i * pw, &[p.x, p.y, p.drop, p.dust, p.radius, p.h, p.class as f64, p.table as f64, p.count]);
    }
    // Per class its largest deviation and its bins, DROP_CONE_TEXELS + 1 values; a class without drops has none.
    let mut cone_bins: Vec<f32> = vec![];
    for c in classes {
        match c {
            Some(c) => {
                cone_bins.push(c.max as f32);
                cone_bins.extend(c.bins.iter().map(|&v| v as f32));
            }
            None => cone_bins.extend(std::iter::repeat_n(0.0, disks::DROP_CONE_TEXELS + 1)),
        }
    }
    let layers = disks::field_nodes(table) as u32;
    let mut p = Words::zeros(disks::DISK_PARAMS_BYTES / 4);
    p.fs(0, &[rig.sensor.width, rig.sensor.height, efl, table.tau_max, layers as f64, table.sd]);
    p.u(6, kd.particles.len() as u32);
    p.u(7, disks::DROP_CONE_TEXELS as u32);
    let stop = disks::disk_stop(rig);
    p.fs(8, &[0.0, rig.iris.blades as f64, rig.iris.rotation, rig.iris.roundness, geo.iris_scale, pixel, stop[0], stop[1]]);
    p.u(8, disks::DISK_CONE_CLASSES as u32);
    p.fs(16, &dust);
    p.fs(19, &[points as f64]);
    p.fs(20, &disks::disk_wavelengths(rig));
    p.u(23, sources.len() as u32);
    // Per table (the front element's, then the inner surface's): a, b, sd, tau_max, and its first layer, in DISK_TABLE_FLOATS values; the layers of the tables follow one another in the texture.
    let tables: Vec<&DiskTable> = std::iter::once(table).chain(kd.inner.as_ref()).collect();
    let tw = disks::DISK_TABLE_FLOATS;
    let mut td = Words::zeros(tables.len() * tw);
    let mut table_bytes: Vec<u8> = vec![];
    let mut base = 0usize;
    for (i, t) in tables.iter().enumerate() {
        td.fs(i * tw, &[t.a, t.b, t.sd, t.tau_max, base as f64]);
        base += t.data.len() / (t.nodes * t.nodes * 4);
        table_bytes.extend(t.data.iter().flat_map(|&v| half::f16::from_f32(v).to_le_bytes()));
    }
    Ok(Some(scene::DustDisks {
        params: Blob(p.bytes()),
        particles: Blob(padded16(pd.bytes())),
        particle_count: kd.particles.len() as u32,
        sources: Blob(padded16(sd.bytes())),
        source_count: sources.len() as u32,
        cone: Blob(padded16(f32_bytes(&cone_bins))),
        table_nodes: table.nodes as u32,
        table_layers: base as u32,
        table: Blob(table_bytes),
        tables: Blob(padded16(td.bytes())),
    }))
}

// The dust section of the packed scene for a frame whose rig enables a contamination component.
// The screen is drawn by encodeIris at IRIS_SIZE when the lookup margin bounds its texel; the lens tables, the contamination layer's patterns, are drawn by encodeLens at the pattern layer size.
pub fn pack(ctx: &StageContext) -> Result<scene::Dust, Error> {
    pack_cached(ctx, &mut ModelCache::default())
}

// What the dust section keeps of a rig: the model, the screen tables, the scattered fractions, the halo kernel, and each source's own fractions by its footprint centers.
pub struct Kept {
    model: Option<Model>,
    screen: Option<scene::DustScreen>,
    fractions: Option<Fractions>,
    kernel: Option<HaloKernel>,
    disks: Option<KeptDisks>,
    own: HashMap<CentersKey, Rc<OwnFractions>>,
    // The share of a source's energy its direct path delivers, by field bucket, the axial count at -1 (delivered_share).
    delivered: HashMap<i64, f64>,
}

// What a model is keyed on: the parts of the rig it reads (crate::incremental::contamination_key) with the texture images it names stamped in, the wavelengths, and the layer size.
pub type ModelKey = (Rig, Vec<f64>, [u32; 2]);

// Models kept, most recently used first.
pub const CONTAMINATION_MODELS: usize = 2;

// The models and the tables built from them for the last CONTAMINATION_MODELS keys packed.
// While `deferred` is set, a model the cache lacks is left to a job of the host (crate::probes): the pack draws the section of the last pack, or none before the first, and `pending` names the key it waits for.
#[derive(Default)]
pub struct ModelCache {
    kept: Recent<ModelKey, Kept>,
    pub(crate) deferred: bool,
    pub(crate) pending: Option<ModelKey>,
    // The jobs handed out, by number.
    jobs: Vec<(u32, ModelKey)>,
    next_job: u32,
    // The section of the last deferred pack, the stand-in while a model is out.
    last: Option<scene::Dust>,
    // The share of the light the screen of the last section packed lets through (Shares::transmitted), None without a screen.
    transmitted: Option<f64>,
    // The sections of the last packs, by SectionKey.
    sections: Recent<SectionKey, scene::Dust>,
    // The plate generation of the pack (crate::incremental::PackCache), which the sections read through the plate.
    pub(crate) plate_generation: u64,
}

// What a packed section is keyed on besides its model: crate::incremental::contamination_section_key, the emitters past the hood, and the plate generation.
type SectionKey = (ModelKey, Rig, Vec<lensed_core::Emitter>, u64);

// The key of a stage context's model.
fn model_key(ctx: &StageContext) -> ModelKey {
    (ctx.images.stamp_contamination(crate::incremental::contamination_key(ctx.rig)), ctx.lambdas.to_vec(), ctx.pattern_size)
}

// Builds the model of a stage context with its screen, scattered fractions, and halo kernel.
fn build_kept(ctx: &StageContext) -> Result<Kept, Error> {
    let rig = ctx.rig;
    let layer = ctx.pattern_size;
    let model = model(rig, ctx.images)?;
    let size = IRIS_SIZE;
    let (fractions, kernel) = match &model {
        Some(m) => {
            let f = scatter_fractions(rig, m, ctx.lambdas);
            let k = dust_halo_kernel(rig, m, ctx.lambdas, layer[0], layer[1], &f)?;
            (Some(f), Some(k))
        }
        None => (None, None),
    };
    let screen = match (&model, &fractions) {
        (Some(m), Some(f)) if 2.0 / size as f64 <= SCREEN_MARGIN => Some(screen_section(m, &f.shares, size)),
        _ => None,
    };
    let disks = match (&model, &fractions) {
        (Some(m), Some(f)) => kept_disks(rig, m, f)?,
        _ => None,
    };
    Ok(Kept { model, screen, fractions, kernel, disks, own: HashMap::new(), delivered: HashMap::new() })
}

// What the drops and the diffuse dust keep of a model: the pass table and the particles of the front element and the pane when either has drops or diffuse dust, and the cone of the drops of the front element, the rear element, and the pane.
#[derive(Clone, Debug)]
pub struct KeptDisks {
    table: Option<DiskTable>,
    inner: Option<DiskTable>,
    particles: Vec<DiskParticle>,
    cones: [Option<Cone>; 3],
}

// The index of the medium before the rear element's last face: the last lens surface, the plates of sensor.stack left out.
fn rear_glass_index(rig: &Rig) -> usize {
    rig.lens.surfaces.iter().rposition(|s| !s.extra.contains_key("plate")).unwrap_or(0)
}

// The disk tables of a model, keptDisks in core/contamination.js, or None when no element and no pane has drops or diffuse dust.
// The particle weights of each kind on the front element are scaled down so that those inside the axial iris cover no more than the part of the beam the screen takes for that kind (Shares::drops_covered, Shares::specks_covered), which counts overlapping particles once.
// The disk section's irradiance carries the pane's open fraction and the specular share of the screen other than the front dust; the pane's particles see the source before the pane and send their light through the whole screen, so their weights are times the front dust's specular share over the pane's open fraction.
fn kept_disks(rig: &Rig, model: &Model, fractions: &Fractions) -> Result<Option<KeptDisks>, Error> {
    let c = &rig.contamination;
    let n = medium_indices(&rig.lens, AUTO_FOCUS_LAMBDA_NM)?;
    let glass = [n[1], n[rear_glass_index(rig)]];
    let has = |e: usize, drop: u8| (0..model.disc_count).any(|i| model.disc_element[i] as usize == e && model.disc_drop[i] == drop);
    let els = [&c.front, &c.rear];
    let geo = &model.geometry;
    let pane = pane_particles(rig, geo.efl);
    let pane_cone = if pane.drops.is_empty() { None } else { Some(disks::drop_cone(c.pane.drops.contact_angle, c.pane.index, false)) };
    let cones = [
        if has(0, 1) { Some(disks::drop_cone(els[0].drops.contact_angle, glass[0], false)) } else { None },
        if has(1, 1) { Some(disks::drop_cone(els[1].drops.contact_angle, glass[1], true)) } else { None },
        pane_cone,
    ];
    let diffuse = [0usize, 1].map(|e| if els[e].dust.enabled && has(e, 0) { els[e].dust.diffuse } else { 0.0 });
    let front = cones[0].is_some() || diffuse[0] > 0.0;
    let panes = !pane.drops.is_empty() || !pane.dust.is_empty();
    let inner = inner_particles(rig).filter(|(l, _)| !l.is_empty());
    let inner_table = match &inner {
        Some(_) => disks::inner_table(rig, c.inner.surface as usize)?,
        None => None,
    };
    let inner = inner.filter(|_| inner_table.is_some());
    if !front && !panes && inner.is_none() && cones[1].is_none() && !(diffuse[1] > 0.0) {
        return Ok(None);
    }
    let (mut table, mut particles) = (None, vec![]);
    if front || panes || inner.is_some() {
        let t = disks::disk_table(rig, geo.efl)?;
        let sh = &fractions.shares;
        if front {
            let r_mm = geo.elements[0].pupil_radius_mm;
            let sd = rig.lens.surfaces[0].semi_diameter;
            let scale = geo.iris_scale;
            let mut inside = [0.0f64; 2];
            let mut raw = vec![];
            for i in 0..model.disc_count {
                if model.disc_element[i] != 0 {
                    continue;
                }
                let o = i * 4;
                let (u, v, r) = (model.discs[o] as f64, model.discs[o + 1] as f64, model.discs[o + 2] as f64);
                let drop = model.disc_drop[i] != 0;
                if inside_iris(&rig.iris, scale, u, v) {
                    inside[if drop { 0 } else { 1 }] += PI * r * r;
                }
                let area = PI * model.disc_mm[i] * model.disc_mm[i];
                let (x, y) = (u * r_mm, v * r_mm);
                // A particle wholly off the first surface's clear aperture sends no ray into the lens; the table's margin cuts the others.
                if hypot2(x, y) > sd + model.disc_mm[i] {
                    continue;
                }
                raw.push(DiskParticle {
                    x,
                    y,
                    drop: if drop { area } else { 0.0 },
                    dust: if drop { 0.0 } else { area * diffuse[0] },
                    radius: model.disc_mm[i],
                    h: t.z - disks::front_sag(rig, x, y),
                    class: 0,
                    table: 0,
                    count: 1.0,
                });
            }
            let area = fractions.iris_area_uv;
            let k = [sh.drops_covered(0), sh.specks_covered(0)]
                .map(|cov| cov * area)
                .iter()
                .zip(inside)
                .map(|(&want, got)| if got > 0.0 { (want / got).min(1.0) } else { 1.0 })
                .collect::<Vec<f64>>();
            for p in raw.iter_mut() {
                p.drop *= k[0];
                p.dust *= k[1];
            }
            particles = disks::disk_particles(&raw, sd, disks::DISK_KEPT);
        }
        if panes {
            let w = sh.dust_open(0).powi(2) / (-sh.pane).exp();
            let scaled = |list: &[DiskParticle]| list.iter().map(|p| DiskParticle { drop: p.drop * w, dust: p.dust * w, ..*p }).collect::<Vec<_>>();
            // Every drop on the pane draws its own disk; the specks beyond the DISK_KEPT largest are gathered.
            particles.extend(disks::disk_particles(&scaled(&pane.drops), pane.extent, MAX_DROPS));
            particles.extend(disks::disk_particles(&scaled(&pane.dust), pane.extent, disks::DISK_KEPT));
        }
        if let Some((list, _)) = &inner {
            // The inner surface's dust sees the source after the front dust and the pane, and sends its light through the screen behind it.
            let w = sh.dust_open(0).powi(2) / (-sh.inner).exp();
            let scaled: Vec<DiskParticle> = list.iter().map(|p| DiskParticle { dust: p.dust * w, ..*p }).collect();
            let sd = rig.lens.surfaces[c.inner.surface as usize].semi_diameter;
            particles.extend(disks::disk_particles(&scaled, sd, disks::DISK_KEPT));
        }
        table = Some(t);
    }
    Ok(Some(KeptDisks { table, inner: inner_table, particles, cones }))
}

impl ModelCache {
    // The share of the light the screen of the stage context's rig lets through (Shares::transmitted), 1 without contamination; the glare and the halation take it (crate::pack).
    // A model the cache holds gives it; a stage packed alone (a capture or a present) builds the model when the cache lacks it and is not deferred, and a deferred cache gives the share of the last section packed.
    pub fn transmitted_for(&mut self, ctx: &StageContext) -> Result<f64, Error> {
        if !contamination_active(ctx.rig) {
            return Ok(1.0);
        }
        let key = model_key(ctx);
        if let Some((_, kept)) = self.kept.0.iter().find(|(k, _)| *k == key) {
            return Ok(match (&kept.model, &kept.fractions) {
                (Some(m), Some(f)) => f.shares.transmitted(m),
                _ => 1.0,
            });
        }
        if self.deferred {
            return Ok(self.transmitted.unwrap_or(1.0));
        }
        let kept = build_kept(ctx)?;
        let t = match (&kept.model, &kept.fractions) {
            (Some(m), Some(f)) => f.shares.transmitted(m),
            _ => 1.0,
        };
        self.kept.insert(key, kept, CONTAMINATION_MODELS);
        Ok(t)
    }

    // The number of the job that builds the model the last pack lacked, when none is out for it (model_job, on the rig of the last pack).
    pub(crate) fn next_job(&mut self) -> Option<u32> {
        let key = self.pending.as_ref()?;
        if self.jobs.iter().any(|(_, k)| k == key) {
            return None;
        }
        self.next_job = self.next_job.wrapping_add(1);
        self.jobs.push((self.next_job, key.clone()));
        Some(self.next_job)
    }

    // Keeps the model job `id` built (model_job), or forgets the job with None; true when the last pack waited for it.
    // `images` are the packer's texture images, from which the model's textures are taken by their digests.
    pub(crate) fn insert(&mut self, id: u32, bytes: Option<&[u8]>, images: &TextureImages) -> Result<bool, Error> {
        let Some(at) = self.jobs.iter().position(|(n, _)| *n == id) else { return Ok(false) };
        let (_, key) = self.jobs.remove(at);
        let Some(bytes) = bytes else { return Ok(false) };
        let mut r = wire::Reader::new(bytes);
        let short = || Error::new("contamination job: the bytes end early");
        let echo = r.text().ok_or_else(short)?;
        if echo != key_echo(&key) {
            return Err(Error::new("contamination job: the model was built for another rig"));
        }
        let kept = wire::kept(&mut r, images)?.ok_or_else(short)?;
        let waited = self.pending.as_ref() == Some(&key);
        if waited {
            self.pending = None;
        }
        // A model the last pack did not wait for is kept behind the one it drew.
        let first = if waited { None } else { self.kept.0.first().map(|(k, _)| k.clone()) };
        self.kept.insert(key, kept, CONTAMINATION_MODELS);
        if let Some(k) = first {
            self.kept.touch(&k);
        }
        Ok(waited)
    }
}

// What a model job's bytes carry of the key they were built for: the parts of the rig as JSON text, the bits of the wavelengths, and the layer size.
fn key_echo(key: &ModelKey) -> String {
    let lambdas: Vec<String> = key.1.iter().map(|l| format!("{:016x}", l.to_bits())).collect();
    format!("{} {} {}x{}", serde_json::to_string(&key.0).unwrap_or_default(), lambdas.join(","), key.2[0], key.2[1])
}

// The bytes ModelCache::insert takes for the model of a rig, with its screen, scattered fractions, and halo kernel, built on any thread with the texture images `images`.
// The wavelengths and the layer size are those a pack of the rig draws the section with.
pub fn model_job(rig: &Rig, images: &TextureImages) -> Result<Vec<u8>, Error> {
    let lambdas = wavelength_samples(rig.render.wavelengths as usize);
    let ctx = StageContext {
        rig,
        emitters: &[],
        lambdas: &lambdas,
        layer_size: [rig.sensor.cols, rig.sensor.rows],
        pattern_size: crate::pack::pattern_drawn_size(rig),
        frame: 0,
        plate: None,
        images,
        wave_fades: None,
    };
    let key = model_key(&ctx);
    let kept = build_kept(&ctx)?;
    let mut w = wire::Writer::default();
    w.text(&key_echo(&key));
    wire::put_kept(&mut w, &kept);
    Ok(w.0)
}

// As pack, building the model, the screen, the scattered fractions, and the halo kernel only when the parts of the rig they read, the wavelengths, or the layer size differ from those the cache holds them for.
// Each source's own fractions are kept with the model by the source's footprint centers.
pub fn pack_cached(ctx: &StageContext, cache: &mut ModelCache) -> Result<scene::Dust, Error> {
    let key = model_key(ctx);
    let section_key = (key.clone(), crate::incremental::contamination_section_key(ctx.rig), ctx.emitters.to_vec(), cache.plate_generation);
    if cache.kept.touch(&key) {
        cache.pending = None;
    } else if cache.deferred {
        // The host builds the model; until it arrives the section of the last pack is drawn.
        cache.pending = Some(key);
        if cache.last.is_none() {
            cache.transmitted = None;
        }
        return Ok(cache.last.clone().unwrap_or(scene::Dust { screen: None, lens: None }));
    } else {
        cache.pending = None;
        let kept = build_kept(ctx)?;
        cache.kept.insert(key, kept, CONTAMINATION_MODELS);
    }
    let kept = &mut cache.kept.0[0].1;
    cache.transmitted = match (&kept.model, &kept.fractions) {
        (Some(m), Some(f)) => Some(f.shares.transmitted(m)),
        _ => None,
    };
    let section = cache
        .sections
        .entry_of(section_key, CONTAMINATION_MODELS, || {
            Ok(match (&kept.model, &kept.fractions, &kept.kernel) {
                // The contamination layer draws whether or not the starburst and the glare are on.
                (Some(model), Some(fractions), Some(kernel)) => {
                    let lens = Some(lens_section(ctx, model, ctx.pattern_size, fractions, kernel, kept.disks.as_ref(), &mut kept.own, &mut kept.delivered)?);
                    scene::Dust { screen: kept.screen.clone(), lens }
                }
                _ => scene::Dust { screen: None, lens: None },
            })
        })?
        .clone();
    // A capture's section (stages packed with `only`, never deferred) is no stand-in for the scene.
    if cache.deferred {
        cache.last = Some(section.clone());
    }
    Ok(section)
}

// The model, its fractions, and its kernel as bytes, for model_job and ModelCache::insert.
// Every number is written with its bits; a texture image is written as its digest and taken from the reader's images.
mod wire {
    use super::*;

    #[derive(Default)]
    pub struct Writer(pub Vec<u8>);

    impl Writer {
        pub fn u(&mut self, v: u64) {
            self.0.extend_from_slice(&v.to_le_bytes());
        }

        pub fn f(&mut self, v: f64) {
            self.u(v.to_bits());
        }

        pub fn text(&mut self, t: &str) {
            self.u(t.len() as u64);
            self.0.extend_from_slice(t.as_bytes());
        }

        pub fn f32s(&mut self, v: &[f32]) {
            self.u(v.len() as u64);
            for x in v {
                self.0.extend_from_slice(&x.to_bits().to_le_bytes());
            }
        }

        pub fn f64s(&mut self, v: &[f64]) {
            self.u(v.len() as u64);
            for &x in v {
                self.f(x);
            }
        }

        pub fn u32s(&mut self, v: &[u32]) {
            self.u(v.len() as u64);
            for x in v {
                self.0.extend_from_slice(&x.to_le_bytes());
            }
        }

        pub fn bytes(&mut self, v: &[u8]) {
            self.u(v.len() as u64);
            self.0.extend_from_slice(v);
        }

        pub fn i16s(&mut self, v: &[i16]) {
            self.u(v.len() as u64);
            for x in v {
                self.0.extend_from_slice(&x.to_le_bytes());
            }
        }

        // An image as 1 and its digest, or 0 for none.
        pub fn image(&mut self, img: Option<&Arc<GrayImage>>) {
            match img {
                Some(i) => {
                    self.u(1);
                    self.u(i.digest);
                }
                None => self.u(0),
            }
        }

        pub fn opt_f32s(&mut self, v: Option<&Vec<f32>>) {
            match v {
                Some(v) => {
                    self.u(1);
                    self.f32s(v);
                }
                None => self.u(0),
            }
        }
    }

    pub struct Reader<'a> {
        data: &'a [u8],
        at: usize,
    }

    impl<'a> Reader<'a> {
        pub fn new(data: &'a [u8]) -> Reader<'a> {
            Reader { data, at: 0 }
        }

        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let s = self.data.get(self.at..self.at.checked_add(n)?)?;
            self.at += n;
            Some(s)
        }

        pub fn u(&mut self) -> Option<u64> {
            Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
        }

        pub fn n(&mut self) -> Option<usize> {
            usize::try_from(self.u()?).ok()
        }

        pub fn f(&mut self) -> Option<f64> {
            Some(f64::from_bits(self.u()?))
        }

        pub fn text(&mut self) -> Option<String> {
            let n = self.n()?;
            String::from_utf8(self.take(n)?.to_vec()).ok()
        }

        pub fn f32s(&mut self) -> Option<Vec<f32>> {
            let n = self.n()?;
            Some(self.take(n.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|b| f32::from_bits(u32::from_le_bytes(*b))).collect())
        }

        pub fn f64s(&mut self) -> Option<Vec<f64>> {
            let n = self.n()?;
            Some(self.take(n.checked_mul(8)?)?.as_chunks::<8>().0.iter().map(|b| f64::from_bits(u64::from_le_bytes(*b))).collect())
        }

        pub fn u32s(&mut self) -> Option<Vec<u32>> {
            let n = self.n()?;
            Some(self.take(n.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect())
        }

        pub fn bytes(&mut self) -> Option<Vec<u8>> {
            let n = self.n()?;
            Some(self.take(n)?.to_vec())
        }

        pub fn i16s(&mut self) -> Option<Vec<i16>> {
            let n = self.n()?;
            Some(self.take(n.checked_mul(2)?)?.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect())
        }

        pub fn opt_f32s(&mut self) -> Option<Option<Vec<f32>>> {
            Some(if self.u()? != 0 { Some(self.f32s()?) } else { None })
        }
    }

    // An image of `images` by its digest: Ok(None) when the bytes end early, Err when the reader's images do not hold it.
    fn image(r: &mut Reader, images: &TextureImages) -> Result<Option<Option<Arc<GrayImage>>>, Error> {
        let Some(flag) = r.u() else { return Ok(None) };
        if flag == 0 {
            return Ok(Some(None));
        }
        let Some(digest) = r.u() else { return Ok(None) };
        let img = images.by_digest(digest).ok_or_else(|| Error::new("contamination job: a texture image the model names is not held"))?;
        Ok(Some(Some(img)))
    }

    fn put_cells(w: &mut Writer, c: &Cells) {
        w.u32s(&c.start);
        w.u32s(&c.index);
    }

    fn cells(r: &mut Reader) -> Option<Cells> {
        Some(Cells { start: r.u32s()?, index: r.u32s()? })
    }

    pub fn put_kept(w: &mut Writer, k: &Kept) {
        let Some(m) = &k.model else {
            w.u(0);
            return;
        };
        w.u(1);
        w.f32s(&m.discs);
        w.u(m.disc_count as u64);
        w.f64s(&m.disc_mm);
        w.bytes(&m.disc_element);
        w.bytes(&m.disc_drop);
        w.f32s(&m.segs);
        w.u(m.seg_count as u64);
        w.f64s(&m.seg_angle);
        w.f64s(&m.seg_turn);
        w.f64s(&m.seg_spread);
        w.u(m.ridges.len() as u64);
        for r in &m.ridges {
            for v in [r.u0, r.v0, r.u1, r.v1, r.hw, r.thickness_nm, r.len, r.dir, r.turn] {
                w.f(v);
            }
            w.u(r.element as u64);
            w.u(r.smudge as u64);
        }
        for b in &m.dust_bins {
            match b {
                Some(b) => {
                    w.u(1);
                    w.f(b.lo);
                    w.f(b.span);
                    w.i16s(&b.bin);
                }
                None => w.u(0),
            }
        }
        w.u(m.smudges.len() as u64);
        for s in &m.smudges {
            w.u(s.element as u64);
            for v in [s.cx, s.cy, s.radius, s.thickness_nm, s.rms_nm, s.index, s.wipe, s.wipe_radius, s.tail_exponent, s.streak_width_um, s.streak_length_um] {
                w.f(v);
            }
            w.image(s.image.as_ref());
        }
        w.u(m.hazes.len() as u64);
        for z in &m.hazes {
            w.u(z.element as u64);
            for v in [z.rms_nm, z.index, z.correlation_um] {
                w.f(v);
            }
            w.image(z.image.as_ref());
        }
        w.u(m.textures.len() as u64);
        for t in &m.textures {
            w.u(t.element as u64);
            w.text(t.kind);
            w.image(Some(&t.image));
        }
        w.u(m.grid as u64);
        for e in &m.geometry.elements {
            for v in [e.pupil_radius_mm, e.distance_mm, e.clear_radius_mm, e.shift] {
                w.f(v);
            }
        }
        w.f(m.geometry.efl);
        w.f(m.geometry.iris_scale);
        put_cells(w, &m.disc_cells);
        put_cells(w, &m.seg_cells);
        match &m.composed {
            Some(c) => {
                w.u(1);
                w.u(c.width as u64);
                w.u(c.height as u64);
                w.f32s(&c.data);
            }
            None => w.u(0),
        }
        let f = k.fractions.as_ref().expect("a model has its fractions");
        w.f(f.iris_area_uv);
        w.f(f.dust[0]);
        w.f(f.dust[1]);
        for list in [&f.smudge, &f.haze] {
            w.u(list.len() as u64);
            for v in list {
                w.f64s(v);
            }
        }
        w.u(f.scratches.len() as u64);
        for s in &f.scratches {
            w.u(s.index as u64);
            w.u(s.element as u64);
        }
        let sh = &f.shares;
        for v in [sh.dust, sh.drops, sh.specks].iter().flatten() {
            w.f(*v);
        }
        w.f64s(&sh.scratch);
        w.f64s(&sh.ridge);
        w.f64s(&sh.texture.iter().flatten().copied().collect::<Vec<f64>>());
        w.f64s(&sh.smudge);
        w.f64s(&sh.haze);
        w.f(sh.pane);
        w.f(sh.inner);
        let h = k.kernel.as_ref().expect("a model has its kernel");
        w.u(h.count as u64);
        for v in [h.scale_mm, h.u_max, h.extent_mm] {
            w.f(v);
        }
        for row in &h.bin_rows {
            w.opt_f32s(row.as_ref());
        }
        w.u(h.lamp_rows.len() as u64);
        for (name, rows) in &h.lamp_rows {
            w.text(name);
            for row in rows {
                w.opt_f32s(row.as_ref());
            }
        }
        put_disks(w, k.disks.as_ref());
    }

    fn put_disks(w: &mut Writer, d: Option<&KeptDisks>) {
        let Some(d) = d else {
            w.u(0);
            return;
        };
        w.u(1);
        for table in [&d.table, &d.inner] {
            match table {
                Some(t) => {
                    w.u(1);
                    for v in [t.tau_max, t.sd, t.z, t.a, t.b] {
                        w.f(v);
                    }
                    for v in [t.surface, t.start, t.nodes, t.channels] {
                        w.u(v as u64);
                    }
                    w.f32s(&t.data);
                }
                None => w.u(0),
            }
        }
        w.f64s(&d.particles.iter().flat_map(|p| [p.x, p.y, p.drop, p.dust, p.radius, p.h, p.class as f64, p.table as f64, p.count]).collect::<Vec<f64>>());
        for c in &d.cones {
            match c {
                Some(c) => {
                    w.u(1);
                    w.f(c.max);
                    w.f(c.share);
                    w.f64s(&c.bins);
                }
                None => w.u(0),
            }
        }
    }

    // What put_disks wrote; Some(None) for a model without disks.
    fn disks_of(r: &mut Reader) -> Option<Option<KeptDisks>> {
        if r.u()? == 0 {
            return Some(None);
        }
        let read_table = |r: &mut Reader| -> Option<Option<DiskTable>> {
            if r.u()? == 0 {
                return Some(None);
            }
            let [tau_max, sd, z, a, b] = [r.f()?, r.f()?, r.f()?, r.f()?, r.f()?];
            let [surface, start, nodes, channels] = [r.n()?, r.n()?, r.n()?, r.n()?];
            Some(Some(DiskTable { tau_max, sd, z, surface, start, a, b, nodes, channels, data: r.f32s()? }))
        };
        let table = read_table(r)?;
        let inner = read_table(r)?;
        let particles = r
            .f64s()?
            .chunks(9)
            .map(|c| DiskParticle { x: c[0], y: c[1], drop: c[2], dust: c[3], radius: c[4], h: c[5], class: c[6] as usize, table: c[7] as usize, count: c[8] })
            .collect();
        let mut cones: [Option<Cone>; 3] = [None, None, None];
        for c in cones.iter_mut() {
            if r.u()? != 0 {
                let max = r.f()?;
                let share = r.f()?;
                *c = Some(Cone { max, share, bins: r.f64s()? });
            }
        }
        Some(Some(KeptDisks { table, inner, particles, cones }))
    }

    // A name of `list` as the static string the model holds.
    fn known(name: &str, list: &[&'static str]) -> Result<&'static str, Error> {
        list.iter().copied().find(|&n| n == name).ok_or_else(|| Error::new(format!("contamination job: unknown name {name}")))
    }

    // Returns the value of an Option, or Ok(None) from the enclosing function when the bytes ended early.
    macro_rules! get {
        ($e:expr) => {
            match $e {
                Some(v) => v,
                None => return Ok(None),
            }
        };
    }

    fn model_of(r: &mut Reader, images: &TextureImages) -> Result<Option<Model>, Error> {
        let discs = get!(r.f32s());
        let disc_count = get!(r.n());
        let disc_mm = get!(r.f64s());
        let disc_element = get!(r.bytes());
        let disc_drop = get!(r.bytes());
        let segs = get!(r.f32s());
        let seg_count = get!(r.n());
        let seg_angle = get!(r.f64s());
        let seg_turn = get!(r.f64s());
        let seg_spread = get!(r.f64s());
        let mut ridges = vec![];
        for _ in 0..get!(r.n()) {
            let mut v = [0.0; 9];
            for x in v.iter_mut() {
                *x = get!(r.f());
            }
            let [u0, v0, u1, v1, hw, thickness_nm, len, dir, turn] = v;
            let element = get!(r.n());
            let smudge = get!(r.n());
            ridges.push(Ridge { u0, v0, u1, v1, hw, thickness_nm, element, len, dir, turn, smudge });
        }
        let mut dust_bins: [Option<DustBins>; 2] = [None, None];
        for b in dust_bins.iter_mut() {
            if get!(r.u()) != 0 {
                let lo = get!(r.f());
                let span = get!(r.f());
                *b = Some(DustBins { lo, span, bin: get!(r.i16s()) });
            }
        }
        let mut smudges = vec![];
        for _ in 0..get!(r.n()) {
            let element = get!(r.n());
            let mut v = [0.0; 11];
            for x in v.iter_mut() {
                *x = get!(r.f());
            }
            let [cx, cy, radius, thickness_nm, rms_nm, index, wipe, wipe_radius, tail_exponent, streak_width_um, streak_length_um] = v;
            let image = get!(image(r, images)?);
            smudges.push(Smudge {
                element,
                cx,
                cy,
                radius,
                thickness_nm,
                rms_nm,
                index,
                wipe,
                wipe_radius,
                tail_exponent,
                streak_width_um,
                streak_length_um,
                image,
            });
        }
        let mut hazes = vec![];
        for _ in 0..get!(r.n()) {
            let element = get!(r.n());
            let rms_nm = get!(r.f());
            let index = get!(r.f());
            let correlation_um = get!(r.f());
            let image = get!(image(r, images)?);
            hazes.push(Haze { element, rms_nm, index, correlation_um, image });
        }
        let mut textures = vec![];
        for _ in 0..get!(r.n()) {
            let element = get!(r.n());
            let kind = known(&get!(r.text()), &["dust", "scratches"])?;
            let image = get!(image(r, images)?).ok_or_else(|| Error::new("contamination job: a texture without its image"))?;
            textures.push(Textured { element, kind, image });
        }
        let grid = get!(r.n());
        let mut elements = [ElementGeometry { pupil_radius_mm: 0.0, distance_mm: 0.0, clear_radius_mm: 0.0, shift: 0.0 }; 2];
        for e in elements.iter_mut() {
            let pupil_radius_mm = get!(r.f());
            let distance_mm = get!(r.f());
            let clear_radius_mm = get!(r.f());
            let shift = get!(r.f());
            *e = ElementGeometry { pupil_radius_mm, distance_mm, clear_radius_mm, shift };
        }
        let efl = get!(r.f());
        let iris_scale = get!(r.f());
        let geometry = Geometry { elements, efl, iris_scale };
        let disc_cells = get!(cells(r));
        let seg_cells = get!(cells(r));
        let composed = if get!(r.u()) != 0 {
            let width = get!(r.u()) as u32;
            let height = get!(r.u()) as u32;
            Some(GrayImage::new(width, height, get!(r.f32s()))?)
        } else {
            None
        };
        Ok(Some(Model {
            discs,
            disc_count,
            disc_mm,
            disc_element,
            disc_drop,
            segs,
            seg_count,
            seg_angle,
            seg_turn,
            seg_spread,
            ridges,
            dust_bins,
            smudges,
            hazes,
            textures,
            grid,
            geometry,
            disc_cells,
            seg_cells,
            composed,
        }))
    }

    fn tables_of(r: &mut Reader) -> Result<Option<(Fractions, HaloKernel)>, Error> {
        let iris_area_uv = get!(r.f());
        let dust = [get!(r.f()), get!(r.f())];
        let mut lists: [Vec<Vec<f64>>; 2] = [vec![], vec![]];
        for list in lists.iter_mut() {
            for _ in 0..get!(r.n()) {
                list.push(get!(r.f64s()));
            }
        }
        let [smudge, haze] = lists;
        let mut scratches = vec![];
        for _ in 0..get!(r.n()) {
            let index = get!(r.n());
            let element = get!(r.n());
            scratches.push(ScratchFraction { index, element });
        }
        let dust_share = [get!(r.f()), get!(r.f())];
        let drops = [get!(r.f()), get!(r.f())];
        let specks = [get!(r.f()), get!(r.f())];
        let scratch = get!(r.f64s());
        let ridge = get!(r.f64s());
        let texture = get!(r.f64s()).chunks(2).map(|c| [c[0], c[1]]).collect();
        let shares = Shares {
            dust: dust_share,
            drops,
            specks,
            scratch,
            ridge,
            texture,
            smudge: get!(r.f64s()),
            haze: get!(r.f64s()),
            pane: get!(r.f()),
            inner: get!(r.f()),
        };
        let count = get!(r.n());
        let scale_mm = get!(r.f());
        let u_max = get!(r.f());
        let extent_mm = get!(r.f());
        let bin_rows = [get!(r.opt_f32s()), get!(r.opt_f32s())];
        let mut lamp_rows = vec![];
        for _ in 0..get!(r.n()) {
            let name = known(&get!(r.text()), &SPECTRUM_PRESETS)?;
            lamp_rows.push((name, [get!(r.opt_f32s()), get!(r.opt_f32s())]));
        }
        Ok(Some((Fractions { iris_area_uv, dust, smudge, haze, scratches, shares }, HaloKernel { count, scale_mm, u_max, extent_mm, bin_rows, lamp_rows })))
    }

    // What put_kept wrote, with the screen built again from the model; Ok(None) when the bytes end early.
    pub fn kept(r: &mut Reader, images: &TextureImages) -> Result<Option<Kept>, Error> {
        if get!(r.u()) == 0 {
            return Ok(Some(Kept { model: None, screen: None, fractions: None, kernel: None, disks: None, own: HashMap::new(), delivered: HashMap::new() }));
        }
        let m = get!(model_of(r, images)?);
        let (fractions, kernel) = get!(tables_of(r)?);
        let disks = get!(disks_of(r));
        let size = IRIS_SIZE;
        let screen = if 2.0 / size as f64 <= SCREEN_MARGIN { Some(screen_section(&m, &fractions.shares, size)) } else { None };
        Ok(Some(Kept { model: Some(m), screen, fractions: Some(fractions), kernel: Some(kernel), disks, own: HashMap::new(), delivered: HashMap::new() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lensed_core::rig::default_rig_value;

    // The default rig with the contamination components named on, on the elements named.
    fn rig_with(components: &[&str], sides: &[&str]) -> Rig {
        let mut raw = default_rig_value();
        raw["contamination"]["enabled"] = serde_json::json!(true);
        for side in ["front", "rear"] {
            for c in ["dust", "scratches", "smudge", "haze"] {
                raw["contamination"][side][c]["enabled"] = serde_json::json!(sides.contains(&side) && components.contains(&c));
            }
        }
        Rig::from_value(&raw).and_then(|r| r.normalize()).expect("rig")
    }

    // The light a source on the axis keeps in the image and the light its patterns scatter add up to the light the screen lets through, for each component alone on one element, and with several structures the light scattered twice is all that is missing.
    // The specular share is |<t>|^2 and the scattered share <|t|^2> - |<t>|^2 (Goodman, Statistical Optics, section 8.2), each component's scatter weighted by the other components' specular share.
    #[test]
    fn specular_and_scattered_light_add_up_to_the_transmitted_light() {
        let cases: [(&[&str], &[&str]); 7] = [
            (&["dust"], &["front"]),
            (&["dust"], &["rear"]),
            (&["scratches"], &["front"]),
            (&["haze"], &["rear"]),
            (&["smudge"], &["front"]),
            (&["dust"], &["front", "rear"]),
            (&["dust", "scratches", "smudge", "haze"], &["front", "rear"]),
        ];
        for (components, sides) in cases {
            let rig = rig_with(components, sides);
            let model = model(&rig, &TextureImages::default()).unwrap().expect("model");
            let lambdas = [AUTO_FOCUS_LAMBDA_NM];
            let fr = scatter_fractions(&rig, &model, &lambdas);
            let sh = &fr.shares;
            let own = source_fractions(&rig, &model, &lambdas, &source_samples(&rig, &model), [Some([0.0, 0.0]), Some([0.0, 0.0])], &fr);
            let mut scattered = 0.0;
            for e in 0..2 {
                scattered += own.dust[e].iter().sum::<f64>() * sh.others(&model, sh.dust_open(e).powi(2));
            }
            for (i, f) in own.scratches.iter().enumerate() {
                scattered += f[0] * sh.others(&model, sh.scratch_specular(&model, i));
            }
            for (i, f) in own.ridges.iter().enumerate() {
                scattered += f[0] * sh.others(&model, sh.ridge[i]);
            }
            for (k, bins) in own.smudge.iter().enumerate() {
                scattered += bins.iter().map(|(_, f)| f[0]).sum::<f64>() * sh.others(&model, sh.smudge[k]);
            }
            for (k, f) in fr.haze.iter().enumerate() {
                scattered += f[0] * sh.others(&model, sh.haze[k]);
            }
            let specular = sh.specular(&model);
            let transmitted = sh.transmitted(&model);
            let total = specular + scattered;
            println!(
                "{components:?} {sides:?}: specular {specular:.6}, scattered {scattered:.6}, transmitted {transmitted:.6}, mask gain {:.6}",
                sh.mask_gain(&model)
            );
            assert!(specular < transmitted, "{components:?}: the screen scatters some light");
            if sides.len() == 1 && components[0] != "smudge" && components[0] != "scratches" {
                // One structure on one element and the axial footprint: the sum is exact.
                assert!((total - transmitted).abs() <= 1e-9, "{components:?} {sides:?}: {total} against {transmitted}");
            } else if sides.len() == 1 {
                // Scratch pieces, and a smudge's fine structure and ridge pieces, are separate structures: the light scattered twice, at most the square of the scattered share, is missing.
                // A smudge's own fractions are sampled on a coarser grid than the axial ones (1e-4).
                let twice = (transmitted - specular).powi(2);
                assert!(total <= transmitted + 1e-4 && total >= transmitted - twice - 1e-4, "{components:?} {sides:?}: {total} against {transmitted}");
            } else {
                // Light scattered by both elements is left out: the sum lies between the specular share and the transmitted share.
                assert!(total <= transmitted + 1e-9 && total > specular, "{components:?} {sides:?}: {total} against {transmitted}");
            }
        }
    }

    // The iris mask carries the specular light: its uniform gain times the mean intensity transmission of the dust, the scratches, and the ridges is their specular share.
    #[test]
    fn the_mask_gain_leaves_the_specular_light_in_the_mask() {
        let rig = rig_with(&["dust", "scratches", "smudge"], &["front", "rear"]);
        let model = model(&rig, &TextureImages::default()).unwrap().expect("model");
        let sh = scatter_fractions(&rig, &model, &[]).shares;
        let mut fine = 1.0;
        for s in sh.smudge.iter().chain(&sh.haze) {
            fine *= s;
        }
        let got = sh.mask_gain(&model) * sh.transmitted(&model) * fine;
        assert!((got - sh.specular(&model)).abs() <= 1e-12, "{got} against {}", sh.specular(&model));
        assert!(sh.mask_gain(&model) < 1.0);
    }

    // The value of a kernel row at radius r mm by linear interpolation between texels, as kernels/contamination.wgsl haloAt reads it, in the green channel.
    fn row_at(kernel: &HaloKernel, row: &[f32], r: f64) -> f64 {
        if r >= kernel.extent_mm {
            return 0.0;
        }
        let t = ((r / kernel.scale_mm).ln_1p() / kernel.u_max) * (kernel.count - 1) as f64;
        let i = ((t.floor()) as usize).min(kernel.count - 2);
        let f = t - i as f64;
        row[i * 4 + 1] as f64 * (1.0 - f) + row[(i + 1) * 4 + 1] as f64 * f
    }

    // A dust halo is blurred by its source's image and the pixel filter: its energy is kept, its peak falls, and it agrees with a 2D convolution of the sharp row with the Gaussian of the combined deviation.
    #[test]
    fn a_dust_halo_is_blurred_by_its_source_and_keeps_its_energy() {
        let rig = rig_with(&["dust"], &["front"]);
        let model = model(&rig, &TextureImages::default()).unwrap().expect("model");
        let lambdas = [AUTO_FOCUS_LAMBDA_NM];
        let fr = scatter_fractions(&rig, &model, &lambdas);
        let own = source_fractions(&rig, &model, &lambdas, &source_samples(&rig, &model), [Some([0.0, 0.0]), None], &fr);
        let kernel = dust_halo_kernel(&rig, &model, &lambdas, 1920, 1280, &fr).unwrap();
        let pixel_filter = DUST_SCATTER_SIGMA_PIXELS * ((rig.sensor.width / 1920.0) * (rig.sensor.height / 1280.0)).sqrt();
        // The image of a source 0.1 degrees in radius, as source_sigma has it.
        let source = (model.geometry.efl * (0.1f64).to_radians().tan()) / 2.0;
        let halo = |sigma: f64| Halo { x: 0.0, y: 0.0, element: 0, weights: own.dust[0].clone(), spectrum: None, color: [1.0; 3], sigma, fixed: None };
        let sharp = dust_halo_rows(&kernel, &[halo(0.0)], 0.0);
        let blurred = dust_halo_rows(&kernel, &[halo(source)], pixel_filter);
        let energy = |row: &[f32], big_r: f64| -> f64 {
            let n = 20000;
            (0..n)
                .map(|i| {
                    let t = (i as f64 + 0.5) / n as f64;
                    let r = big_r * t * t;
                    2.0 * PI * r * row_at(&kernel, row, r) * (2.0 * big_r * t / n as f64)
                })
                .sum()
        };
        let whole = energy(&sharp, 0.999 * kernel.extent_mm);
        let kept = energy(&blurred, 0.999 * kernel.extent_mm);
        println!(
            "energy {whole:.6e} sharp, {kept:.6e} blurred; peak {:.6e} sharp, {:.6e} blurred",
            row_at(&kernel, &sharp, 0.0),
            row_at(&kernel, &blurred, 0.0)
        );
        assert!((kept - whole).abs() <= 1e-4 * whole, "the blur keeps the energy: {kept} against {whole}");
        assert!(row_at(&kernel, &blurred, 0.0) < 0.5 * row_at(&kernel, &sharp, 0.0), "the blurred peak is lower");
        let s = hypot2(pixel_filter, source);
        for x in [0.0, s, 3.0 * s] {
            let (nr, na) = (400, 256);
            let mut want = 0.0;
            for i in 0..nr {
                let q = (6.0 * s * (i as f64 + 0.5)) / nr as f64;
                let g = (-(q * q) / (2.0 * s * s)).exp() / (2.0 * PI * s * s);
                for j in 0..na {
                    let a = (2.0 * PI * (j as f64 + 0.5)) / na as f64;
                    want += g * row_at(&kernel, &sharp, hypot2(x - q * a.cos(), q * a.sin())) * q * ((6.0 * s) / nr as f64) * ((2.0 * PI) / na as f64);
                }
            }
            let got = row_at(&kernel, &blurred, x);
            assert!((got - want).abs() <= 5e-3 * want, "at {x} mm: {got} against the 2D convolution {want}");
        }
    }
}
