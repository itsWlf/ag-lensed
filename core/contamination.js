// Lens contamination: dust, scratches, smudges, and haze on the front and rear elements, as screens on the pupil.
// Pure module, no DOM, no fetch.
//
// Pupil screen.
// Each element carries a complex transmission t(u, v) = A exp(i phi) over stop UV, the pupil coordinates of docs/ARCHITECTURE.md.
// Contamination on the front element is mapped to stop UV through the entrance pupil radius, the footprint of the axial beam there, and on the rear element through the radius of the axial image cone at the rear vertex.
// The screen the iris, starburst, and ghosts see is the axial footprint's.
// Scratches and smudges are placed over each element's whole clear aperture, and each source's scatter from them comes from its own footprint (sourceFractions):
// on the front element the beam of a source at field tangent t crosses the front vertex plane centered at t (zEP - zF), with zEP the entrance pupil and zF the front vertex;
// on the rear element the cone toward image point x crosses the rear vertex plane centered at x (zR - zXP) / (zS - zXP), with zXP the exit pupil, zR the rear vertex, and zS the sensor (Smith, Modern Optical Engineering, chapter 6, pupils and vignetting).
// A source therefore lights the scratches and the part of a smudge its footprint covers, which changes as it moves, and stopping down shrinks the footprint so neighboring sources light different dirt.
// Dust and haze keep the axial footprint for every source.
// Hullin et al. 2011, section 6, place dust and scratch textures on the aperture before the FFT of the starburst, and Ritschel et al. 2009 ("Temporal glare", Computer Graphics Forum 28(2)) model scatter in the lens and the eye with pupil plane textures and particles.
// The screen of the whole lens is the product of the element screens.
//
// Components.
// Dust: opaque discs whose sizes follow the cleanliness level law of IEST-STD-CC1246E (from MIL-STD-1246C): log10 N(x) = 0.926 (log10^2 L - log10^2 x), with N the number of particles per 0.1 m^2 of size x micrometers or larger and L the level.
// Scratches: line segments of a width with amplitude transmission 1 - strength inside them.
// Smudge: an oil film over a patch with the profile m = (1 - (rho / R)^2)^2, a smooth thickness that gives a low frequency phase, and a fine streak structure with Gaussian correlation that scatters light.
// Haze: a fine structure of the same kind over the whole element, isotropic.
// A fine structure with rms thickness h of index n gives the rms phase p = 2 pi (n - 1) h / lambda, and in the small roughness limit it scatters the fraction TIS = 1 - exp(-p^2) out of the specular beam (Bennett and Porteus 1961, "Relation between surface roughness and specular reflectance at normal incidence", JOSA 51, 123, in transmission with (n - 1) h as the optical path difference).
// The scattered light leaves the image and the screen amplitude is exp(-p^2 / 2).
// A Gaussian correlated phase screen with correlation lengths l1 and l2 has the angular power spectrum exp(-pi^2 (l1^2 f1^2 + l2^2 f2^2)) (Goodman, Statistical Optics, 2nd ed., section 8.5), so its scatter lands on the sensor as a Gaussian with standard deviation L lambda / (sqrt(2) pi l) along each axis, with L the distance that maps angle to sensor offset.
// A streak structure along the wipe direction therefore scatters across it, so a smudge smears light perpendicular to the wipe.
//
// Specular and scattered light.
// A structure of mean amplitude <t> and mean intensity transmission <|t|^2> keeps |<t>|^2 in the image and scatters <|t|^2> - |<t>|^2 (Goodman, Statistical Optics, section 8.2; screenShares).
// The iris mask takes the local intensity transmission times a uniform gain, so the direct path and the ghosts carry the specular light only (maskGain).
// The starburst texture takes the procedural dust, scratches, and ridges as their uniform mean amplitude (starburstScreenAt), and the patterns below draw what they scatter at every angle.
// Dust and scratch diffraction is drawn by Babinet's principle (Born and Wolf, Principles of Optics, 7th ed., section 8.3.2).
// An opaque disc of radius a diffracts into the Airy pattern (pi a^2 / lambda^2) [2 J1(x) / x]^2 per steradian with x = 2 pi a theta / lambda.
// Opaque specks that leave the fraction u of the beam uncovered keep u^2 and scatter u (1 - u); u is the mean over the axial iris of the screen the iris mask draws.
// A scratch of width w, length l, and strength s diffracts into s^2 (w l)^2 sinc^2(w f1) sinc^2(l f2), a streak perpendicular to the scratch; one covering c of the beam scatters s^2 c (1 - c).
// Each component's scatter is weighted by the specular share of the other components and loses the glare's share (glareShare), as the specular light does.
//
// Mapping to the sensor.
// For the front element the scattered angle is an object space angle and lands at efl tan(theta) from the source's image.
// For the rear element it is an image space angle and lands at D tan(theta), with D the distance from the rear vertex to the sensor.
// Patterns of both elements need the direct path chief ray to reach the sensor, are centered on its hit, and carry its throughput, as the starburst.
//
// User textures.
// A component's texture replaces its procedural pattern: an image over stop UV [-1, 1] on both axes, column 0 at u = -1 and row 0 at v = 1, read as stored values over the maximum code value.
// For dust and scratches it is the intensity transmission, for a smudge the profile m, and for haze its coverage.
// Diffraction is drawn as patterns only for procedural dust and scratches, whose particle sizes are known; a texture's scatter is in the starburst texture only.

import { AUTO_FOCUS_LAMBDA_NM } from './rig.js';
import { paraxialTrace } from './sensor.js';
import { spectralRGBWeights, wavelengthSamples } from './color.js';
import { irisEdgeRadius, irisScaleOf, chiefRayImage, deliveredShare } from './starburst.js';
import { emitterEnergy, besselI0e } from './glare.js';
import { SPECTRUM_PRESETS, spectrumUnitPower, emitterLayerScale, emitterLayerColor } from './spectra.js';
import { mediumIndices, surfaceSagZ, intersectSurface, surfaceNormal, refract } from './trace.js';

// Slope of the IEST-STD-CC1246E size law.
export const CC1246_SLOPE = 0.926;

// Area in mm^2 over which IEST-STD-CC1246E counts particles, 0.1 m^2.
export const CC1246_AREA_MM2 = 1e5;

// Largest number of dust particles per element; when more are expected, the smallest are dropped by raising the smallest size.
export const MAX_PARTICLES = 16384;

// Largest number of water drops per element.
export const MAX_DROPS = 4096;

// Refractive index of water at 20 degrees Celsius in the visible (Hale and Querry 1973, Applied Optics 12, 555).
export const WATER_INDEX = 1.333;

// Uniform bins over the deviation angle of a drop's cone, and the samples over the cap's normal tilt from which it is gathered.
export const DROP_CONE_TEXELS = 256;
export const DROP_CONE_SAMPLES = 65536;

// Field tangent nodes of the disk table, from the axis to the sensor corner, and samples per side of its grid over the front element's clear aperture.
export const DISK_FIELD_NODES = 64;
export const DISK_PUPIL_NODES = 64;

// Particles of the front element drawn one by one, the largest first, and cells per side of the grid into which the others are gathered.
export const DISK_KEPT = 256;
export const DISK_CELLS = 24;

// Columns of the grid of plate cells that light the drops in the engine while the plate is the primary image.
export const PLATE_LIGHT_COLS = 32;

// Cells per side of the lookup grid over stop UV [-1, 1].
export const SCREEN_GRID = 32;

// Margin in stop UV units by which particles and scratches are entered into neighboring cells, which bounds the evaluation texel.
export const SCREEN_MARGIN = 0.02;

// Size in texels per side of the composed texture screen the GPU samples.
export const TEXTURE_SCREEN_SIZE = 512;

// Radial texels of the dust diffraction kernel.
export const HALO_KERNEL_SIZE = 512;

// Logarithmic particle radius bins of the dust diffraction kernel.
export const HALO_RADIUS_BINS = 48;

// Radii per bin, spread evenly in the logarithm across the bin, over which each bin's Airy pattern is averaged so the rings of single radii wash out as they do for a continuous size distribution.
export const HALO_BIN_SAMPLES = 8;

// A halo row is blurred out to the texel whose spacing to the next one reaches this fraction of the blur's standard deviation (blurHaloRow).
export const HALO_BLUR_SPACING = 0.25;

// Half width of the halo blur's integration window in standard deviations.
export const HALO_BLUR_REACH = 6;

// Half extent of a Gaussian scatter pattern in standard deviations.
export const SCATTER_REACH = 4;

// Half extent of a scratch streak in zeros of its sinc^2 profile.
export const SCRATCH_ZEROS = 16;

// Samples per side of the grid over the iris used for scattered fractions.
const FRACTION_GRID = 256;

// Samples along a scratch used for the length inside the iris.
const SCRATCH_SAMPLES = 64;

// Largest turn in radians of one straight piece of a curved scratch, and most pieces per scratch.
export const ARC_PIECE_TURN = Math.PI / 36;
export const ARC_MAX_PIECES = 16;

// Bins of the streak direction of a curved wipe over [0, pi), by which a source's smudge scatter is split (sourceFractions).
export const WIPE_BINS = 12;

// Equal weight quantiles of the standard normal at probabilities 1/8, 3/8, 5/8, and 7/8: the widths a scratch streak is averaged over, exp(spread * z) times its own (scatterDensity).
export const WIDTH_NODES = [-1.1503493803760079, -0.31863936396437514, 0.31863936396437514, 1.1503493803760079];

// Standard deviations of the natural log of a smudge ridge's thickness and width around the smudge's ridgeThicknessNm and ridgeWidthUm, and the range of its length as a fraction of the smudge radius.
export const RIDGE_THICKNESS_SPREAD = 0.75;
export const RIDGE_WIDTH_SPREAD = 0.4;
export const RIDGE_LENGTH_RANGE = [0.3, 1.2];

// Offsets of the seeds of the second random streams (scratch piece widths, smudge ridges), so adding them keeps the first streams, and so the positions, as they were.
const WIDTH_SEED = 0x5bd1e995;
const RIDGE_SEED = 0x27d4eb2f;

// Samples per side of the coarser grid over the iris used for each source's own smudge fractions (sourceFractions): a source's footprint is evaluated once per frame per source, so it is coarser than FRACTION_GRID.
export const SOURCE_FRACTION_GRID = 64;

// Size in texels per side of the iris mask the screen is drawn into (IRIS_SIZE in engine/lensed-pack uniforms.rs).
export const IRIS_MASK_SIZE = 512;

export const ELEMENTS = ['front', 'rear'];
export const COMPONENTS = ['dust', 'scratches', 'smudge', 'haze', 'drops'];

// Kinds of scatter pattern, matching kernels/contamination.wgsl.
export const SCATTER_GAUSSIAN = 0;
export const SCATTER_SCRATCH = 1;
export const SCATTER_KCORR = 2;

// Natural log of the gamma function for x > 0, Lanczos approximation with g = 7 and nine coefficients (Press et al., Numerical Recipes, 3rd ed., section 6.1), relative error below 1e-13.
const LANCZOS = [0.99999999999980993, 676.5203681218851, -1259.1392167224028, 771.32342877765313, -176.61502916214059, 12.507343278686905, -0.13857109526572012, 9.9843695780195716e-6, 1.5056327351493116e-7];
export function lnGamma(x) {
  if (x < 0.5) return Math.log(Math.PI / Math.sin(Math.PI * x)) - lnGamma(1 - x);
  const z = x - 1;
  let a = LANCZOS[0];
  const t = z + 7.5;
  for (let i = 1; i < 9; i++) a += LANCZOS[i] / (z + i);
  return 0.5 * Math.log(2 * Math.PI) + (z + 0.5) * Math.log(t) - t + Math.log(a);
}

// Normalization of the two factors of a K-correlation pattern of exponent C (scatterDensity): Gamma(C / 2) / (sqrt(pi) Gamma((C - 1) / 2)) along its axis, and (C - 1) / (2 pi) over that across it.
export function kcorrShape(c) {
  const along = Math.exp(lnGamma(c / 2) - lnGamma((c - 1) / 2)) / Math.sqrt(Math.PI);
  return [along, (c - 1) / (2 * Math.PI * along)];
}

// The angular spread, as a standard deviation, of directions spread evenly over a range of `range` radians: range / sqrt(12).
export function spreadOf(range) {
  return range / Math.sqrt(12);
}

// A standard normal number from two numbers of a uniform generator (Box and Muller 1958, Ann. Math. Stat. 29, 610).
function gaussian(rand) {
  const a = 1 - rand();
  const b = rand();
  return Math.sqrt(-2 * Math.log(a)) * Math.cos(2 * Math.PI * b);
}

// Mulberry32 pseudo random generator: returns a function giving numbers in [0, 1) from a 32 bit seed.
export function mulberry32(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// Number of particles of size sizeUm or larger per 0.1 m^2 at cleanliness level `level` (IEST-STD-CC1246E).
export function cc1246Count(level, sizeUm) {
  const a = Math.log10(level);
  const b = Math.log10(sizeUm);
  return 10 ** (CC1246_SLOPE * (a * a - b * b));
}

// Size in micrometers at which cc1246Count(level, size) equals `count`.
export function cc1246Size(level, count) {
  const a = Math.log10(level);
  return 10 ** Math.sqrt(Math.max(0, a * a - Math.log10(count) / CC1246_SLOPE));
}

// Returns the sizes in micrometers of the dust on an area of areaMm2, drawn from `rand`.
// The count is the expected count, rounded with a random draw, at most MAX_PARTICLES.
export function dustSizes(level, minSizeUm, areaMm2, rand) {
  let min = minSizeUm;
  let expected = (cc1246Count(level, min) * areaMm2) / CC1246_AREA_MM2;
  if (expected > MAX_PARTICLES) {
    min = cc1246Size(level, (MAX_PARTICLES * CC1246_AREA_MM2) / areaMm2);
    expected = MAX_PARTICLES;
  }
  const n = Math.min(MAX_PARTICLES, Math.floor(expected + rand()));
  const top = cc1246Count(level, min);
  const out = new Float64Array(n);
  for (let i = 0; i < n; i++) out[i] = cc1246Size(level, (1 - rand()) * top);
  return out;
}

// Bessel function of the first kind of order 1.
// Polynomial approximations 9.4.4 and 9.4.6 of Abramowitz and Stegun, Handbook of Mathematical Functions, absolute error below 1.3e-8 times x and 4e-8 over sqrt(x).
export function besselJ1(x) {
  const ax = Math.abs(x);
  if (ax <= 3) {
    const t = (x / 3) * (x / 3);
    return x * (0.5 + t * (-0.56249985 + t * (0.21093573 + t * (-0.03954289 + t * (0.00443319 + t * (-0.00031761 + t * 0.00001109))))));
  }
  const t = 3 / ax;
  const f = 0.79788456 + t * (0.00000156 + t * (0.01659667 + t * (0.00017105 + t * (-0.00249511 + t * (0.00113653 - t * 0.00020033)))));
  const th = ax - 2.35619449 + t * (0.12499612 + t * (0.0000565 + t * (-0.00637879 + t * (0.00074348 + t * (0.00079824 - t * 0.00029166)))));
  const v = (f * Math.cos(th)) / Math.sqrt(ax);
  return x < 0 ? -v : v;
}

// Airy pattern of an opaque disc of radius a mm, per steradian, normalized to 1: (pi a^2 / lambda^2) [2 J1(x) / x]^2 with x = 2 pi a theta / lambda.
export function airy(theta, aMm, lambdaMm) {
  const x = (2 * Math.PI * aMm * theta) / lambdaMm;
  const j = x < 1e-8 ? 1 : (2 * besselJ1(x)) / x;
  return ((Math.PI * aMm * aMm) / (lambdaMm * lambdaMm)) * j * j;
}

// Pupil radius, angle to sensor distance, clear radius, and footprint shift of each element of a normalized rig.
// Returns {front: {pupilRadiusMm, distanceMm, clearRadiusMm, shiftPerTanMm}, rear: {pupilRadiusMm, distanceMm, clearRadiusMm, shiftPerImageMm}, efl, irisScale}.
// shiftPerTanMm is zEP - zF: the front footprint of a source at field tangent t is centered at t shiftPerTanMm.
// shiftPerImageMm is (zR - zXP) / (zS - zXP): the rear footprint toward image point x is centered at x shiftPerImageMm.
export function elementGeometry(rig) {
  const para = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  // The rear element is the last lens surface; the plates of sensor.stack (surfaces marked plate) are not lens elements.
  const surfaces = rig.lens.surfaces.filter((s) => s.plate === undefined);
  const first = surfaces[0];
  const last = surfaces[surfaces.length - 1];
  const efl = Math.abs(para.efl);
  const rearDistance = rig.sensor.z - last.vertexZ;
  // The axial cone converging from the full exit pupil to the sensor has the radius rearDistance * exitPupilRadius / (sensor.z - exitPupilZ) at the rear vertex.
  const rearFootprint = Math.abs((rearDistance * para.exitPupilRadius) / (rig.sensor.z - para.exitPupilZ));
  return {
    front: { pupilRadiusMm: para.entrancePupilRadius, distanceMm: efl, clearRadiusMm: first.semiDiameter, shiftPerTanMm: para.entrancePupilZ - first.vertexZ },
    rear: { pupilRadiusMm: rearFootprint, distanceMm: rearDistance, clearRadiusMm: last.semiDiameter, shiftPerImageMm: (last.vertexZ - para.exitPupilZ) / (rig.sensor.z - para.exitPupilZ) },
    efl,
    irisScale: irisScaleOf(rig),
  };
}

// Radius in stop UV of an element's clear aperture, over which its scratches and smudges are placed: at least the axial footprint.
export function clearRadiusUv(element) {
  return Math.max(1, element.clearRadiusMm / element.pupilRadiusMm);
}

// True when any contamination component of the rig is enabled.
// contamination.enabled false switches every component off at once (the Contamination section's switch) and leaves each one's own switch as it is.
export function contaminationActive(rig) {
  const c = rig.contamination;
  if (!c || c.enabled === false) return false;
  return ELEMENTS.some((e) => c[e] && COMPONENTS.some((k) => c[e][k] && c[e][k].enabled)) || !!(c.pane && ((c.pane.dust && c.pane.dust.enabled) || (c.pane.drops && c.pane.drops.enabled))) || !!(c.inner && c.inner.dust && c.inner.dust.enabled);
}

// Texture paths the enabled components of a rig name, without repeats.
function contaminationTexturePaths(rig) {
  const out = new Set();
  const c = rig.contamination;
  if (c) {
    for (const e of ELEMENTS) for (const k of COMPONENTS) if (c[e][k].enabled && c[e][k].texture) out.add(c[e][k].texture);
  }
  if (rig.sensor && rig.sensor.dust && rig.sensor.dust.enabled && rig.sensor.dust.texture) out.add(rig.sensor.dust.texture);
  return [...out];
}

// Key of everything the contamination model depends on: the contamination section, the iris, the pupils, the sensor distance, and the versions of attached images.
function contaminationKey(rig) {
  if (!contaminationActive(rig)) return '';
  const g = elementGeometry(rig);
  const images = rig.contamination.images || {};
  const versions = contaminationTexturePaths(rig).map((p) => [p, images[p] ? images[p].version || 1 : 0]);
  return JSON.stringify([rig.contamination, rig.iris, g, versions]);
}

// Bilinear sample of a gray image {width, height, data} over stop UV [-1, 1], with texel centers at (i + 0.5) / size and clamp to edge.
function sampleImage(img, u, v) {
  const w = img.width;
  const h = img.height;
  const x = ((u + 1) / 2) * w - 0.5;
  const y = ((1 - v) / 2) * h - 0.5;
  const x0 = Math.floor(x);
  const y0 = Math.floor(y);
  const fx = x - x0;
  const fy = y - y0;
  const cx = (i) => Math.min(w - 1, Math.max(0, i));
  const cy = (j) => Math.min(h - 1, Math.max(0, j));
  const at = (i, j) => img.data[cy(j) * w + cx(i)];
  const a = at(x0, y0) * (1 - fx) + at(x0 + 1, y0) * fx;
  const b = at(x0, y0 + 1) * (1 - fx) + at(x0 + 1, y0 + 1) * fx;
  return a * (1 - fy) + b * fy;
}

// Inserts item i into every cell of the grid that the box [u0, u1] x [v0, v1] touches.
function insertBox(lists, grid, i, u0, v0, u1, v1) {
  const cell = (t) => Math.min(grid - 1, Math.max(0, Math.floor(((t + 1) / 2) * grid)));
  if (u1 < -1 || u0 > 1 || v1 < -1 || v0 > 1) return;
  for (let y = cell(v0); y <= cell(v1); y++) for (let x = cell(u0); x <= cell(u1); x++) lists[y * grid + x].push(i);
}

// Flattens per cell lists into {start: Uint32Array(cells + 1), index: Uint32Array}.
function flatten(lists) {
  const start = new Uint32Array(lists.length + 1);
  let n = 0;
  for (let c = 0; c < lists.length; c++) {
    start[c] = n;
    n += lists[c].length;
  }
  start[lists.length] = n;
  const index = new Uint32Array(Math.max(1, n));
  let o = 0;
  for (const l of lists) for (const i of l) index[o++] = i;
  return { start, index };
}

// Profile of a smudge patch at (u, v): (1 - (rho / R)^2)^2 inside radius R, 0 outside.
function smudgeProfile(s, u, v) {
  const q = ((u - s.cx) * (u - s.cx) + (v - s.cy) * (v - s.cy)) / (s.radius * s.radius);
  return q >= 1 ? 0 : (1 - q) * (1 - q);
}

// Builds the contamination model of a normalized rig.
// `images` maps texture paths to gray images {width, height, data: Float32Array in [0, 1]}; a missing image leaves its component procedural until it arrives.
// Result: {discs: Float32Array (u, v, r, element) per disc, discElement, discMm, segs: Float32Array (u0, v0, u1, v1, halfWidth, strength, element, lengthUv) per scratch,
// smudges: [{element, cx, cy, radius, thicknessNm, rmsNm, index, axis, ...}], hazes: [{element, rmsNm, index, correlationUm}], textures: [{element, kind, image}],
// discCells, segCells, grid, geometry, composed}.
export function contaminationModel(rig, images = (rig.contamination && rig.contamination.images) || {}) {
  const geo = elementGeometry(rig);
  const c = rig.contamination;
  const discs = [];
  const segs = [];
  const ridges = [];
  const smudges = [];
  const hazes = [];
  const textures = [];
  ELEMENTS.forEach((name, e) => {
    const el = c[name];
    const R = geo[name].pupilRadiusMm;
    const clear = clearRadiusUv(geo[name]);
    const image = (k) => (el[k].texture ? images[el[k].texture] || null : null);
    const d = el.dust;
    if (d.enabled) {
      if (d.texture) {
        if (image('dust')) textures.push({ element: e, kind: 'dust', image: image('dust') });
      } else {
        const rand = mulberry32(d.seed);
        const sizes = dustSizes(d.level, d.minSizeUm, 4 * R * R, rand);
        for (let i = 0; i < sizes.length; i++) {
          const u = 2 * rand() - 1;
          const v = 2 * rand() - 1;
          discs.push([u, v, sizes[i] / 2000 / R, e, sizes[i] / 2000, 0]);
        }
      }
    }
    const s = el.scratches;
    if (s.enabled) {
      if (s.texture) {
        if (image('scratches')) textures.push({ element: e, kind: 'scratches', image: image('scratches') });
      } else {
        const rand = mulberry32(s.seed);
        // Each straight piece draws its own width from a second stream; widthVariation is the standard deviation of its natural log.
        const wrand = mulberry32((s.seed ^ WIDTH_SEED) >>> 0);
        const pieceHw = () => (s.widthUm * Math.exp(s.widthVariation * gaussian(wrand))) / 2000 / R;
        for (let i = 0; i < s.count; i++) {
          const rr = clear * Math.sqrt(rand());
          const ang = 2 * Math.PI * rand();
          const cu = rr * Math.cos(ang);
          const cv = rr * Math.sin(ang);
          const dir = ((s.angle + s.angleSpread * (2 * rand() - 1)) * Math.PI) / 180;
          const half = s.lengthMm / 2 / R;
          if (!(s.arcRadiusMm > 0)) {
            segs.push([cu - half * Math.cos(dir), cv - half * Math.sin(dir), cu + half * Math.cos(dir), cv + half * Math.sin(dir), pieceHw(), s.strength, e, 2 * half, dir, 0, s.widthVariation]);
            continue;
          }
          // A curved scratch: an arc through (cu, cv) along dir, of radius arcRadiusMm times 0.5 to 1.5, bending to either side, as straight pieces of at most ARC_PIECE_TURN.
          const radius = (s.arcRadiusMm * (0.5 + rand())) / R;
          const side = rand() < 0.5 ? -1 : 1;
          const turn = Math.min(Math.PI, (2 * half) / radius);
          const pieces = Math.min(ARC_MAX_PIECES, Math.max(1, Math.ceil(turn / ARC_PIECE_TURN)));
          const t = [Math.cos(dir), Math.sin(dir)];
          const n = [-Math.sin(dir), Math.cos(dir)];
          const at = (phi) => [
            cu + radius * (side * n[0] * (1 - Math.cos(phi)) + t[0] * Math.sin(phi)),
            cv + radius * (side * n[1] * (1 - Math.cos(phi)) + t[1] * Math.sin(phi)),
          ];
          for (let k = 0; k < pieces; k++) {
            const [u0, v0] = at(-turn / 2 + (k * turn) / pieces);
            const [u1, v1] = at(-turn / 2 + ((k + 1) * turn) / pieces);
            segs.push([u0, v0, u1, v1, pieceHw(), s.strength, e, Math.hypot(u1 - u0, v1 - v0), Math.atan2(v1 - v0, u1 - u0), turn / pieces, s.widthVariation]);
          }
        }
      }
    }
    const m = el.smudge;
    if (m.enabled) {
      const rand = mulberry32(m.seed);
      const rr = clear * Math.sqrt(rand());
      const ang = 2 * Math.PI * rand();
      const tex = m.texture ? image('smudge') : null;
      if (!m.texture || tex) {
        const sm = {
          element: e, cx: rr * Math.cos(ang), cy: rr * Math.sin(ang), radius: m.radiusMm / R, thicknessNm: m.thicknessNm, rmsNm: m.rmsNm,
          index: m.index, wipe: (m.wipeAngle * Math.PI) / 180, wipeRadius: m.wipeRadiusMm / R, tailExponent: m.tailExponent, streakWidthUm: m.streakWidthUm, streakLengthUm: m.streakLengthUm, image: tex,
        };
        smudges.push(sm);
        if (m.ridgeCount > 0 && m.ridgeThicknessNm > 0) smudgeRidges(sm, m, R, smudges.length - 1, ridges);
      }
    }
    const z = el.haze;
    if (z.enabled) {
      const tex = z.texture ? image('haze') : null;
      if (!z.texture || tex) hazes.push({ element: e, rmsNm: z.rmsNm, index: z.index, correlationUm: z.correlationUm, image: tex });
    }
    // Water drops: circles over the element's clear aperture until they cover `coverage` of it, radii log uniform between radiusMinMm and radiusMaxMm, at most MAX_DROPS.
    const w = el.drops;
    if (w && w.enabled && w.coverage > 0) {
      const rand = mulberry32(w.seed);
      const clearMm = geo[name].clearRadiusMm;
      const target = w.coverage * Math.PI * clearMm * clearMm;
      const ratio = w.radiusMaxMm / w.radiusMinMm;
      let covered = 0;
      for (let count = 0; covered < target && count < MAX_DROPS; count++) {
        const radius = w.radiusMinMm * ratio ** rand();
        const rr = clearMm * Math.sqrt(rand());
        const ang = 2 * Math.PI * rand();
        discs.push([(rr * Math.cos(ang)) / R, (rr * Math.sin(ang)) / R, radius / R, e, radius, 1]);
        covered += Math.PI * radius * radius;
      }
    }
  });
  const grid = SCREEN_GRID;
  const discLists = Array.from({ length: grid * grid }, () => []);
  const segLists = Array.from({ length: grid * grid }, () => []);
  const discData = new Float32Array(Math.max(1, discs.length) * 4);
  discs.forEach(([u, v, r, e], i) => {
    discData.set([u, v, r, e], i * 4);
    const k = r + SCREEN_MARGIN;
    insertBox(discLists, grid, i, u - k, v - k, u + k, v + k);
  });
  const segData = new Float32Array(Math.max(1, segs.length) * 8);
  segs.forEach(([u0, v0, u1, v1, hw, st, e, len], i) => {
    segData.set([u0, v0, u1, v1, hw, st, e, len], i * 8);
    const k = hw + SCREEN_MARGIN;
    insertBox(segLists, grid, i, Math.min(u0, u1) - k, Math.min(v0, v1) - k, Math.max(u0, u1) + k, Math.max(v0, v1) + k);
  });
  // The radius bins of the dust halo kernel (dustHaloKernel): per element, HALO_RADIUS_BINS logarithmic bins between its smallest and largest speck radius, and each speck's bin (-1 on the other element).
  const dustBins = [0, 1].map((e) => {
    let lo = Infinity;
    let hi = 0;
    for (const d of discs) {
      if (d[3] !== e) continue;
      lo = Math.min(lo, d[4]);
      hi = Math.max(hi, d[4]);
    }
    if (!(hi > 0)) return null;
    const span = Math.log(hi / lo) || 1;
    const bin = new Int16Array(discs.length).fill(-1);
    discs.forEach((d, i) => {
      if (d[3] === e) bin[i] = Math.min(HALO_RADIUS_BINS - 1, Math.floor((Math.log(d[4] / lo) / span) * HALO_RADIUS_BINS));
    });
    return { lo, span, bin };
  });
  const model = {
    discs: discData, discCount: discs.length, discMm: Float64Array.from(discs, (d) => d[4]), discElement: Uint8Array.from(discs, (d) => d[3]), discDrop: Uint8Array.from(discs, (d) => d[5]), dustBins,
    segs: segData, segCount: segs.length, segAngle: Float64Array.from(segs, (s) => s[8]), segTurn: Float64Array.from(segs, (s) => s[9]), segSpread: Float64Array.from(segs, (s) => s[10] || 0),
    ridges,
    smudges, hazes, textures, grid, geometry: geo,
    discCells: flatten(discLists), segCells: flatten(segLists),
  };
  model.composed = composeTextures(model, AUTO_FOCUS_LAMBDA_NM);
  return model;
}

// The dominant wipe ridges of smudge `sm` (model units, stop UV of an element of pupil radius R mm), appended to `out`.
// A ridge is a thicker oil streak along the wipe: an arc about the wipe center (a straight line for a straight wipe) through a point drawn uniformly over the smudge disc.
// Its thickness is ridgeThicknessNm times a lognormal factor (RIDGE_THICKNESS_SPREAD) times the smudge profile at that point, its width ridgeWidthUm times a lognormal factor (RIDGE_WIDTH_SPREAD), and its length RIDGE_LENGTH_RANGE of the smudge radius.
// Each is cut into straight pieces of at most ARC_PIECE_TURN of turn, at most ARC_MAX_PIECES, as a curved scratch is: {u0, v0, u1, v1, hw, thicknessNm, element, len, dir, turn, smudge}.
function smudgeRidges(sm, m, R, smudge, out) {
  const rand = mulberry32((m.seed ^ RIDGE_SEED) >>> 0);
  const wx = sm.cx - sm.wipeRadius * Math.sin(sm.wipe);
  const wy = sm.cy + sm.wipeRadius * Math.cos(sm.wipe);
  for (let i = 0; i < m.ridgeCount; i++) {
    const rho = sm.radius * Math.sqrt(rand());
    const phi = 2 * Math.PI * rand();
    const px = sm.cx + rho * Math.cos(phi);
    const py = sm.cy + rho * Math.sin(phi);
    const profile = sm.image ? Math.min(1, Math.max(0, sampleImage(sm.image, px, py))) : smudgeProfile(sm, px, py);
    const thicknessNm = m.ridgeThicknessNm * Math.exp(RIDGE_THICKNESS_SPREAD * gaussian(rand)) * profile;
    const hw = (m.ridgeWidthUm * Math.exp(RIDGE_WIDTH_SPREAD * gaussian(rand))) / 2000 / R;
    const length = sm.radius * (RIDGE_LENGTH_RANGE[0] + (RIDGE_LENGTH_RANGE[1] - RIDGE_LENGTH_RANGE[0]) * rand());
    if (!(thicknessNm > 0)) continue;
    const piece = (u0, v0, u1, v1, turn) => out.push({
      u0, v0, u1, v1, hw, thicknessNm, element: sm.element, len: Math.hypot(u1 - u0, v1 - v0), dir: Math.atan2(v1 - v0, u1 - u0), turn, smudge,
    });
    if (!(sm.wipeRadius > 0)) {
      const c = Math.cos(sm.wipe) * (length / 2);
      const s = Math.sin(sm.wipe) * (length / 2);
      piece(px - c, py - s, px + c, py + s, 0);
      continue;
    }
    const radius = Math.hypot(px - wx, py - wy);
    if (!(radius > 0)) continue;
    const a0 = Math.atan2(py - wy, px - wx);
    const turn = Math.min(Math.PI, length / radius);
    const pieces = Math.min(ARC_MAX_PIECES, Math.max(1, Math.ceil(turn / ARC_PIECE_TURN)));
    for (let k = 0; k < pieces; k++) {
      const b0 = a0 - turn / 2 + (k * turn) / pieces;
      const b1 = a0 - turn / 2 + ((k + 1) * turn) / pieces;
      piece(wx + radius * Math.cos(b0), wy + radius * Math.sin(b0), wx + radius * Math.cos(b1), wy + radius * Math.sin(b1), turn / pieces);
    }
  }
}

// Scattered fraction of a ridge piece over the length `len` (stop UV) of it inside the beam, per wavelength: a phase strip of phase p scatters 4 sin^2(p / 2) of the light through it, so its fraction is that times its area 2 hw len over the iris area.
function ridgeFraction(r, index, len, area, lambdas) {
  return lambdas.map((lambda) => {
    const p = filmPhase(index, r.thicknessNm, lambda);
    const s = Math.sin(p / 2);
    // A phase strip covering c of the beam scatters 4 c (1 - c) sin^2(p / 2).
    const c = area > 0 ? (2 * r.hw * len) / area : 0;
    return 4 * s * s * c * (1 - c);
  });
}

// Length in stop UV of the straight piece (u0, v0)-(u1, v1) inside the iris centered at (cu, cv), from SCRATCH_SAMPLES samples along it.
function lengthInside(iris, scale, u0, v0, u1, v1, cu, cv) {
  let inside = 0;
  for (let k = 0; k < SCRATCH_SAMPLES; k++) {
    const t = (k + 0.5) / SCRATCH_SAMPLES;
    if (insideIris(iris, scale, u0 + t * (u1 - u0) - cu, v0 + t * (v1 - v0) - cv)) inside++;
  }
  return (Math.hypot(u1 - u0, v1 - v0) * inside) / SCRATCH_SAMPLES;
}

// Phase per unit profile of a film of index n and thickness h nm at wavelength lambda nm: 2 pi (n - 1) h / lambda.
function filmPhase(index, thicknessNm, lambdaNm) {
  return (2 * Math.PI * (index - 1) * thicknessNm) / lambdaNm;
}

// Coverage of the texel of side `texel` at distance d from a disc of radius r, conserving the disc area below the texel scale.
function discCoverage(d, r, texel) {
  const re = Math.max(r, 0.5 * texel);
  const k = (r / re) * (r / re);
  return k * Math.min(1, Math.max(0, (re - d) / texel + 0.5));
}

// Distance from (u, v) to the segment from (u0, v0) to (u1, v1).
function segmentDistance(u, v, u0, v0, u1, v1) {
  const dx = u1 - u0;
  const dy = v1 - v0;
  const l2 = dx * dx + dy * dy;
  const t = l2 > 0 ? Math.min(1, Math.max(0, ((u - u0) * dx + (v - v0) * dy) / l2)) : 0;
  return Math.hypot(u - u0 - t * dx, v - v0 - t * dy);
}

// Coverage of the texel at distance d from a line of half width hw, conserving the line width below the texel scale.
function lineCoverage(d, hw, texel) {
  const he = Math.max(hw, 0.5 * texel);
  return (hw / he) * Math.min(1, Math.max(0, (he - d) / texel + 0.5));
}

function cellIndex(model, u, v) {
  if (u < -1 || u > 1 || v < -1 || v > 1) return -1;
  const g = model.grid;
  const x = Math.min(g - 1, Math.floor(((u + 1) / 2) * g));
  const y = Math.min(g - 1, Math.floor(((v + 1) / 2) * g));
  return y * g + x;
}

// Procedural part of the screen at (u, v), evaluated with texel size `texel` at wavelength lambdaNm.
// Returns {amp, trans, phase}: the amplitude, the intensity transmission, and the phase in radians.
// Textures are not included; screenAt adds them.
// transmissionAt mirrors the trans part in kernels/contamination.wgsl.
function proceduralAt(model, u, v, texel, lambdaNm) {
  let amp = 1;
  let trans = 1;
  let phase = 0;
  const cell = cellIndex(model, u, v);
  if (cell >= 0) {
    const dc = model.discCells;
    for (let k = dc.start[cell]; k < dc.start[cell + 1]; k++) {
      const o = dc.index[k] * 4;
      const cov = discCoverage(Math.hypot(u - model.discs[o], v - model.discs[o + 1]), model.discs[o + 2], texel);
      amp *= 1 - cov;
      trans *= 1 - cov;
    }
    const sc = model.segCells;
    for (let k = sc.start[cell]; k < sc.start[cell + 1]; k++) {
      const o = sc.index[k] * 8;
      const s = model.segs;
      const cov = lineCoverage(segmentDistance(u, v, s[o], s[o + 1], s[o + 2], s[o + 3]), s[o + 4], texel);
      const st = s[o + 5];
      amp *= 1 - st * cov;
      trans *= 1 - cov * st * (2 - st);
    }
  }
  for (const s of model.smudges) {
    if (s.image) continue;
    const m = smudgeProfile(s, u, v);
    if (m <= 0) continue;
    const p = filmPhase(s.index, s.rmsNm * m, lambdaNm);
    amp *= Math.exp(-0.5 * p * p);
    trans *= Math.exp(-p * p);
    phase += filmPhase(s.index, s.thicknessNm * m, lambdaNm);
  }
  for (const z of model.hazes) {
    if (z.image) continue;
    const p = filmPhase(z.index, z.rmsNm, lambdaNm);
    amp *= Math.exp(-0.5 * p * p);
    trans *= Math.exp(-p * p);
  }
  return { amp, trans, phase };
}

// Texture part of the screen at (u, v) and wavelength lambdaNm: {amp, trans, phase}.
function texturedAt(model, u, v, lambdaNm) {
  let amp = 1;
  let trans = 1;
  let phase = 0;
  for (const t of model.textures) {
    const T = Math.min(1, Math.max(0, sampleImage(t.image, u, v)));
    amp *= Math.sqrt(T);
    trans *= T;
  }
  for (const s of model.smudges) {
    if (!s.image) continue;
    const m = Math.min(1, Math.max(0, sampleImage(s.image, u, v)));
    const p = filmPhase(s.index, s.rmsNm * m, lambdaNm);
    amp *= Math.exp(-0.5 * p * p);
    trans *= Math.exp(-p * p);
    phase += filmPhase(s.index, s.thicknessNm * m, lambdaNm);
  }
  for (const z of model.hazes) {
    if (!z.image) continue;
    const m = Math.min(1, Math.max(0, sampleImage(z.image, u, v)));
    const p = filmPhase(z.index, z.rmsNm * m, lambdaNm);
    amp *= Math.exp(-0.5 * p * p);
    trans *= Math.exp(-p * p);
  }
  return { amp, trans, phase };
}

// Composes the intensity transmission of every texture at wavelength lambdaNm into one gray image of TEXTURE_SCREEN_SIZE texels per side, or null when there are no textures.
// The GPU samples this image for the iris mask (kernels/contamination.wgsl).
function composeTextures(model, lambdaNm) {
  if (!model.textures.length && !model.smudges.some((s) => s.image) && !model.hazes.some((z) => z.image)) return null;
  const n = TEXTURE_SCREEN_SIZE;
  const data = new Float32Array(n * n);
  for (let y = 0; y < n; y++) {
    const v = 1 - ((y + 0.5) / n) * 2;
    for (let x = 0; x < n; x++) {
      const u = ((x + 0.5) / n) * 2 - 1;
      data[y * n + x] = texturedAt(model, u, v, lambdaNm).trans;
    }
  }
  return { width: n, height: n, data };
}

// Local complex screen at (u, v): {amp, phase}, with the textures sampled directly at lambdaNm.
function screenAt(model, u, v, texel, lambdaNm) {
  const p = proceduralAt(model, u, v, texel, lambdaNm);
  const t = texturedAt(model, u, v, lambdaNm);
  return { amp: p.amp * t.amp, phase: p.phase + t.phase };
}

// Intensity transmission at (u, v) for the iris mask at the auto focus wavelength, with the composed texture sampled bilinearly.
// kernels/contamination.wgsl fsIrisScreen computes the same value per iris texel.
export function transmissionAt(model, u, v, texel) {
  const p = proceduralAt(model, u, v, texel, AUTO_FOCUS_LAMBDA_NM);
  const t = model.composed ? sampleImage(model.composed, u, v) : 1;
  return p.trans * t;
}

// The specular screen at (u, v) for the starburst raster: {amp, phase}.
// The procedural dust, scratches, and ridges enter as their uniform mean amplitude `uniform` (specularAmplitude), since the halos and streaks draw what they scatter; smudges, hazes, and textures enter as screenAt has them.
export function starburstScreenAt(model, uniform, u, v, lambdaNm) {
  let amp = uniform;
  let phase = 0;
  for (const s of model.smudges) {
    if (s.image) continue;
    const m = smudgeProfile(s, u, v);
    if (m <= 0) continue;
    const p = filmPhase(s.index, s.rmsNm * m, lambdaNm);
    amp *= Math.exp(-0.5 * p * p);
    phase += filmPhase(s.index, s.thicknessNm * m, lambdaNm);
  }
  for (const z of model.hazes) {
    if (z.image) continue;
    const p = filmPhase(z.index, z.rmsNm, lambdaNm);
    amp *= Math.exp(-0.5 * p * p);
  }
  const t = texturedAt(model, u, v, lambdaNm);
  return { amp: amp * t.amp, phase: phase + t.phase };
}

// Multiplies a raster of the iris (as from core/starburst.js rasterIris, size by size over stop UV [-halfWidth, halfWidth]) by the specular screen at lambdaNm (starburstScreenAt), with the shares of the screen `shares` (screenShares).
// `re` holds the mask on entry and the real part on exit; `im` receives the imaginary part.
export function applyStarburstScreen(model, shares, re, im, size, halfWidth, lambdaNm) {
  const texel = (2 * halfWidth) / size;
  const uniform = specularAmplitude(model, shares);
  for (let y = 0; y < size; y++) {
    const v = halfWidth - (y + 0.5) * texel;
    for (let x = 0; x < size; x++) {
      const i = y * size + x;
      if (re[i] === 0) continue;
      const u = (x + 0.5) * texel - halfWidth;
      const s = starburstScreenAt(model, uniform, u, v, lambdaNm);
      const a = re[i] * s.amp;
      re[i] = a * Math.cos(s.phase);
      im[i] = a * Math.sin(s.phase);
    }
  }
}

// Cached models by key, most recently used last.
const MODEL_CACHE = new Map();
const MODEL_CACHE_SIZE = 4;

// Returns the contamination model of a normalized rig, cached by contaminationKey, or null when no component is enabled.
export function cachedModel(rig) {
  const key = contaminationKey(rig);
  if (!key) return null;
  let m = MODEL_CACHE.get(key);
  if (m) {
    MODEL_CACHE.delete(key);
    MODEL_CACHE.set(key, m);
    return m;
  }
  m = contaminationModel(rig);
  m.key = key;
  MODEL_CACHE.set(key, m);
  while (MODEL_CACHE.size > MODEL_CACHE_SIZE) MODEL_CACHE.delete(MODEL_CACHE.keys().next().value);
  return m;
}

// True when (u, v) lies inside the iris opening of scale `scale` and the stop rim.
function insideIris(iris, scale, u, v) {
  const r = Math.hypot(u, v);
  return r <= 1 && r <= irisEdgeRadius(iris, scale, Math.atan2(v, u));
}

// Scattered fractions of the open iris for each element and component of a normalized rig, per wavelength.
// Returns {irisAreaUv, dust: [front, rear] obscured area fractions, smudge: [{element, F: [per wavelength]}], haze: [...], scratches: [{index, F}], ridges: [{index, element, F: [per wavelength]}]}.
export function scatterFractions(rig, model, lambdas) {
  const scale = model.geometry.irisScale;
  const iris = rig.iris;
  const n = FRACTION_GRID;
  const step = (2 * scale) / n;
  const samples = [];
  for (let y = 0; y < n; y++) {
    const v = -scale + (y + 0.5) * step;
    for (let x = 0; x < n; x++) {
      const u = -scale + (x + 0.5) * step;
      if (insideIris(iris, scale, u, v)) samples.push([u, v]);
    }
  }
  const area = samples.length * step * step;
  const fraction = (index, rmsNm, profile) => lambdas.map((lambda) => {
    if (!samples.length) return 0;
    let sum = 0;
    for (const [u, v] of samples) {
      const m = profile(u, v);
      if (m <= 0) continue;
      const p = filmPhase(index, rmsNm * m, lambda);
      sum += 1 - Math.exp(-p * p);
    }
    return sum / samples.length;
  });
  const smudge = model.smudges.map((s) => ({
    element: s.element,
    F: fraction(s.index, s.rmsNm, s.image ? (u, v) => Math.min(1, Math.max(0, sampleImage(s.image, u, v))) : (u, v) => smudgeProfile(s, u, v)),
  }));
  const haze = model.hazes.map((z) => ({
    element: z.element,
    F: fraction(z.index, z.rmsNm, z.image ? (u, v) => Math.min(1, Math.max(0, sampleImage(z.image, u, v))) : () => 1),
  }));
  const dust = [0, 0];
  for (let i = 0; i < model.discCount; i++) {
    const o = i * 4;
    const u = model.discs[o];
    const v = model.discs[o + 1];
    const r = model.discs[o + 2];
    if (area > 0 && insideIris(iris, scale, u, v)) dust[model.discElement[i]] += (Math.PI * r * r) / area;
  }
  const scratches = [];
  for (let i = 0; i < model.segCount; i++) {
    const o = i * 8;
    const s = model.segs;
    let inside = 0;
    for (let k = 0; k < SCRATCH_SAMPLES; k++) {
      const t = (k + 0.5) / SCRATCH_SAMPLES;
      if (insideIris(iris, scale, s[o] + t * (s[o + 2] - s[o]), s[o + 1] + t * (s[o + 3] - s[o + 1]))) inside++;
    }
    const len = (s[o + 7] * inside) / SCRATCH_SAMPLES;
    const F = area > 0 ? (s[o + 5] * s[o + 5] * 2 * s[o + 4] * len) / area : 0;
    scratches.push({ index: i, element: s[o + 6], F });
  }
  const ridges = model.ridges.map((r, i) => ({
    index: i, element: r.element, F: ridgeFraction(r, model.smudges[r.smudge].index, lengthInside(iris, scale, r.u0, r.v0, r.u1, r.v1, 0, 0), area, lambdas),
  }));
  const shares = screenShares(rig, model, samples, area);
  shares.pane = paneParticles(rig, model.geometry.efl).depth;
  const inner = innerParticles(rig);
  shares.inner = inner ? inner.depth : 0;
  return { irisAreaUv: area, dust, smudge, haze, scratches, ridges, shares };
}

// What each component of the screen leaves in the image and lets through, over the axial iris at the auto focus wavelength, from the iris samples and area of scatterFractions and its dust fractions.
// Returns {dust: [front, rear] optical depths, -ln of the mean over the axial iris of the dust's intensity transmission at the iris mask's texel, scratch: covered fraction per scratch piece, ridge: specular share per ridge piece, texture: [mean sqrt(T), mean T] per dust or scratch texture, smudge and haze: the mean of exp(-p^2) per smudge and per haze}.
// A structure of mean amplitude <t> and mean intensity transmission <|t|^2> keeps |<t>|^2 in the image and scatters <|t|^2> - |<t>|^2 (Goodman, Statistical Optics, section 8.2).
function screenShares(rig, model, samples, area) {
  const scale = model.geometry.irisScale;
  // The dust's mean intensity transmission per element, at the iris mask's texel, as fsIrisScreen draws it.
  const texel = 2 / IRIS_MASK_SIZE;
  // Per element: all discs, the drops alone, and the specks alone.
  const open = [[0, 0], [0, 0], [0, 0]];
  for (const [u, v] of samples) {
    const t = [[1, 1], [1, 1], [1, 1]];
    const cell = cellIndex(model, u, v);
    if (cell >= 0) {
      const dc = model.discCells;
      for (let k = dc.start[cell]; k < dc.start[cell + 1]; k++) {
        const i = dc.index[k];
        const o = i * 4;
        const e = model.discElement[i];
        const x = 1 - discCoverage(Math.hypot(u - model.discs[o], v - model.discs[o + 1]), model.discs[o + 2], texel);
        t[0][e] *= x;
        t[model.discDrop[i] ? 1 : 2][e] *= x;
      }
    }
    for (let j = 0; j < 3; j++) {
      open[j][0] += t[j][0];
      open[j][1] += t[j][1];
    }
  }
  const [dust, drops, specks] = open.map((oo) => oo.map((o) => (!samples.length || !(o > 0) ? 0 : -Math.log(o / samples.length))));
  const covered = (hw, len) => (area > 0 ? (2 * hw * len) / area : 0);
  const scratch = [];
  for (let i = 0; i < model.segCount; i++) {
    const o = i * 8;
    const s = model.segs;
    scratch.push(covered(s[o + 4], lengthInside(rig.iris, scale, s[o], s[o + 1], s[o + 2], s[o + 3], 0, 0)));
  }
  const ridge = model.ridges.map((r) => {
    const c = covered(r.hw, lengthInside(rig.iris, scale, r.u0, r.v0, r.u1, r.v1, 0, 0));
    const s = Math.sin(filmPhase(model.smudges[r.smudge].index, r.thicknessNm, AUTO_FOCUS_LAMBDA_NM) / 2);
    return 1 - 4 * c * (1 - c) * s * s;
  });
  const n = Math.max(1, samples.length);
  const texture = model.textures.map((t) => {
    if (!samples.length) return [1, 1];
    let a = 0;
    let T = 0;
    for (const [u, v] of samples) {
      const x = Math.min(1, Math.max(0, sampleImage(t.image, u, v)));
      a += Math.sqrt(x);
      T += x;
    }
    return [a / n, T / n];
  });
  const kept = (index, rmsNm, profile) => {
    if (!samples.length) return 1;
    let sum = 0;
    for (const [u, v] of samples) {
      const m = profile(u, v);
      const p = m > 0 ? filmPhase(index, rmsNm * m, AUTO_FOCUS_LAMBDA_NM) : 0;
      sum += Math.exp(-p * p);
    }
    return sum / n;
  };
  const clamped = (img) => (u, v) => Math.min(1, Math.max(0, sampleImage(img, u, v)));
  const smudge = model.smudges.map((s) => kept(s.index, s.rmsNm, s.image ? clamped(s.image) : (u, v) => smudgeProfile(s, u, v)));
  const haze = model.hazes.map((z) => kept(z.index, z.rmsNm, z.image ? clamped(z.image) : () => 1));
  return { dust, drops, specks, scratch, ridge, texture, smudge, haze };
}

// The fraction of the axial beam the dust of element e leaves uncovered.
function dustOpen(shares, e) {
  return Math.exp(-shares.dust[e]);
}

// The fraction of the beam the particles of the pane and the inner surface leave uncovered (shares.pane and shares.inner, their optical depths).
export function paneOpen(shares) {
  return Math.exp(-(shares.pane || 0) - (shares.inner || 0));
}

// The parts of the axial beam the discs of element e cover that the drops and the specks take, [drops, specks]: the covered fraction 1 - u shared between them by the fraction each covers alone, so a speck on a drop is counted once.
export function coveredSplit(shares, e) {
  const cd = 1 - Math.exp(-(shares.drops ? shares.drops[e] : 0));
  const cs = 1 - Math.exp(-(shares.specks ? shares.specks[e] : 0));
  if (!(cd + cs > 0)) return [0, 0];
  const covered = 1 - dustOpen(shares, e);
  return [(covered * cd) / (cd + cs), (covered * cs) / (cd + cs)];
}

function scratchSpecular(model, shares, i) {
  return (1 - model.segs[i * 8 + 5] * shares.scratch[i]) ** 2;
}

function scratchTransmitted(model, shares, i) {
  const st = model.segs[i * 8 + 5];
  return 1 - shares.scratch[i] * st * (2 - st);
}

// The uniform amplitude the starburst screen takes in place of the procedural dust, scratches, and ridges: the magnitude of their mean amplitude.
export function specularAmplitude(model, shares) {
  let a = dustOpen(shares, 0) * dustOpen(shares, 1) * Math.sqrt(paneOpen(shares));
  for (let i = 0; i < shares.scratch.length; i++) a *= Math.sqrt(scratchSpecular(model, shares, i));
  for (const s of shares.ridge) a *= Math.sqrt(s);
  return a;
}

// The uniform gain of the iris mask: for the dust, the scratches, and the textures their specular share over their mean intensity transmission, and the ridges' specular share.
// kernels/contamination.wgsl multiplies the mask by it (maskGain).
export function maskGain(model, shares) {
  let g = dustOpen(shares, 0) * dustOpen(shares, 1) * paneOpen(shares);
  for (let i = 0; i < shares.scratch.length; i++) {
    const t = scratchTransmitted(model, shares, i);
    if (t > 0) g *= scratchSpecular(model, shares, i) / t;
  }
  for (const s of shares.ridge) g *= s;
  for (const [a, T] of shares.texture) if (T > 0) g *= (a * a) / T;
  return g;
}

// The specular share of the whole screen, the product of every component's.
export function specularShare(model, shares) {
  let p = specularAmplitude(model, shares) ** 2;
  for (const [a] of shares.texture) p *= a * a;
  for (const s of [...shares.smudge, ...shares.haze]) p *= s;
  return p;
}

// The share of the light the screen lets through, specular and scattered: the product of the mean intensity transmissions; phase structures pass all of it.
export function transmittedShare(model, shares) {
  let t = dustOpen(shares, 0) * dustOpen(shares, 1) * paneOpen(shares);
  for (let i = 0; i < shares.scratch.length; i++) t *= scratchTransmitted(model, shares, i);
  for (const [, T] of shares.texture) t *= T;
  return t;
}

// The share of the light the glare takes, glare.gain (fraction + veil) while the glare is enabled, in [0, 1] (glare_share in engine/lensed-core energy.rs).
export function glareShare(rig) {
  const g = rig.glare;
  if (!g || !g.enabled) return 0;
  return Math.min(1, Math.max(0, g.gain) * (Math.max(0, g.fraction) + Math.max(0, g.veil)));
}

// Center in stop UV of a source's footprint on element e (0 front, 1 rear), or null when the source cannot reach it.
// The front footprint follows the source's field tangent; the rear one follows its image point `image` ({x, y} mm on the sensor, from chiefRayImage), and is null without one.
export function footprintCenter(geo, emitter, e, image) {
  if (e === 0) {
    const d = emitter.dir;
    if (!(d[2] < 0)) return null;
    const k = geo.front.shiftPerTanMm / geo.front.pupilRadiusMm;
    return [(d[0] / -d[2]) * k, (d[1] / -d[2]) * k];
  }
  if (!image) return null;
  const k = geo.rear.shiftPerImageMm / geo.rear.pupilRadiusMm;
  return [image.x * k, image.y * k];
}

// The iris samples of SOURCE_FRACTION_GRID over stop UV, relative to a footprint's center: [[u, v], ...].
function sourceSamples(rig, model) {
  if (model.sourceSamples) return model.sourceSamples;
  const scale = model.geometry.irisScale;
  const n = SOURCE_FRACTION_GRID;
  const step = (2 * scale) / n;
  const samples = [];
  for (let y = 0; y < n; y++) {
    const v = -scale + (y + 0.5) * step;
    for (let x = 0; x < n; x++) {
      const u = -scale + (x + 0.5) * step;
      if (insideIris(rig.iris, scale, u, v)) samples.push([u, v]);
    }
  }
  model.sourceSamples = samples;
  return samples;
}

// Direction in radians, in [0, pi), across a smudge's streaks at (u, v): across the wipe direction for a straight wipe, and along the radius from the wipe center for a curved one.
// A curved wipe's center lies wipeRadius from the smudge center, across the wipe angle, so at the smudge center the streaks run along the wipe angle.
export function smudgeAcross(sm, u, v) {
  let a;
  if (sm.wipeRadius > 0) {
    const wx = sm.cx - sm.wipeRadius * Math.sin(sm.wipe);
    const wy = sm.cy + sm.wipeRadius * Math.cos(sm.wipe);
    a = Math.atan2(v - wy, u - wx);
  } else {
    a = sm.wipe + Math.PI / 2;
  }
  a %= Math.PI;
  return a < 0 ? a + Math.PI : a;
}

// A source's own scattered fractions of its scratches and smudges, with its footprints centered at centers[e] (footprintCenter) on each element.
// Returns {smudge: [{element, F: [per wavelength], bins: [{across, F}]}], scratches: [{index, element, F: [per wavelength]}], ridges: [{index, element, F}], dust: [front, rear] per radius bin weights} in the order of fractions.smudge, fractions.scratches, and fractions.ridges.
// A smudge's fraction is the mean of 1 - exp(-p^2) over the footprint's SOURCE_FRACTION_GRID samples, as scatterFractions takes it over the axial iris; a scratch's is s^2 2 hw L / A over the length L inside the footprint, with A the iris area of `fractions`.
// A smudge's fraction is also split by the direction across its streaks (smudgeAcross) into WIPE_BINS bins over [0, pi): bins lists the bins with light, each with the bin's middle direction; a straight wipe has one bin, across the wipe.
// An element with no footprint (null center) gets 0 for its components.
export function sourceFractions(rig, model, lambdas, centers, fractions) {
  const scale = model.geometry.irisScale;
  const iris = rig.iris;
  const samples = sourceSamples(rig, model);
  const zeros = () => lambdas.map(() => 0);
  const smudge = model.smudges.map((sm) => {
    const c = centers[sm.element];
    if (!c || !samples.length) return { element: sm.element, F: zeros(), bins: [] };
    const profile = sm.image ? (u, v) => Math.min(1, Math.max(0, sampleImage(sm.image, u, v))) : (u, v) => smudgeProfile(sm, u, v);
    const curved = sm.wipeRadius > 0;
    const binF = Array.from({ length: curved ? WIPE_BINS : 1 }, zeros);
    for (const [u, v] of samples) {
      const x = u + c[0];
      const y = v + c[1];
      const m = profile(x, y);
      if (m <= 0) continue;
      const b = curved ? Math.min(WIPE_BINS - 1, Math.floor((smudgeAcross(sm, x, y) / Math.PI) * WIPE_BINS)) : 0;
      for (let w = 0; w < lambdas.length; w++) {
        const p = filmPhase(sm.index, sm.rmsNm * m, lambdas[w]);
        binF[b][w] += 1 - Math.exp(-p * p);
      }
    }
    const bins = [];
    binF.forEach((f, b) => {
      if (!f.some((v) => v > 0)) return;
      const across = curved ? ((b + 0.5) * Math.PI) / WIPE_BINS : smudgeAcross(sm, sm.cx, sm.cy);
      bins.push({ across, F: f.map((v) => v / samples.length) });
    });
    const F = zeros();
    for (const bin of bins) bin.F.forEach((v, w) => { F[w] += v; });
    return { element: sm.element, F, bins };
  });
  const scratches = [];
  const area = fractions.irisAreaUv;
  for (let i = 0; i < model.segCount; i++) {
    const o = i * 8;
    const sg = model.segs;
    const e = sg[o + 6];
    const c = centers[e];
    let inside = 0;
    if (c) {
      for (let k = 0; k < SCRATCH_SAMPLES; k++) {
        const t = (k + 0.5) / SCRATCH_SAMPLES;
        if (insideIris(iris, scale, sg[o] + t * (sg[o + 2] - sg[o]) - c[0], sg[o + 1] + t * (sg[o + 3] - sg[o + 1]) - c[1])) inside++;
      }
    }
    const len = (sg[o + 7] * inside) / SCRATCH_SAMPLES;
    // A scratch covering c of the beam with amplitude 1 - s scatters s^2 c (1 - c).
    const cov = area > 0 ? (2 * sg[o + 4] * len) / area : 0;
    const F = sg[o + 5] * sg[o + 5] * cov * (1 - cov);
    scratches.push({ index: i, element: e, F: lambdas.map(() => F) });
  }
  const ridges = model.ridges.map((r, i) => {
    const c = centers[r.element];
    const len = c ? lengthInside(iris, scale, r.u0, r.v0, r.u1, r.v1, c[0], c[1]) : 0;
    return { index: i, element: r.element, F: ridgeFraction(r, model.smudges[r.smudge].index, len, area, lambdas) };
  });
  // The dust specks inside the footprint, as fractions of the iris area per radius bin of the halo kernel (dustBins).
  const dust = [0, 1].map((e) => {
    const c = centers[e];
    const w = new Float64Array(HALO_RADIUS_BINS);
    const bins = model.dustBins ? model.dustBins[e] : null;
    if (!c || !bins || !(area > 0)) return w;
    for (let i = 0; i < model.discCount; i++) {
      if (model.discElement[i] !== e) continue;
      const o = i * 4;
      if (!insideIris(iris, scale, model.discs[o] - c[0], model.discs[o + 1] - c[1])) continue;
      w[bins.bin[i]] += (Math.PI * model.discs[o + 2] * model.discs[o + 2]) / area;
    }
    // The screen is the axial footprint's for every source, so the specks scatter u (1 - u) of the beam, u the fraction they leave uncovered (dustOpen), shared among the bins by the area of the specks inside the footprint.
    let f = 0;
    for (const v of w) f += v;
    if (f > 0) {
      const u = dustOpen(fractions.shares, e);
      for (let b = 0; b < w.length; b++) w[b] *= (u * (1 - u)) / f;
    }
    return w;
  });
  return { smudge, scratches, ridges, dust };
}

// Builds the RGB radial kernel of dust diffraction for both elements of a normalized rig, for a layer of cols by rows pixels.
// Texel i of row e holds, per channel, the fraction of the emitter's energy per mm^2 at sensor radius r_i = scaleMm * (exp(i * uMax / (count - 1)) - 1).
// Particle radii are gathered in HALO_RADIUS_BINS logarithmic bins, each drawn as the mean Airy pattern of HALO_BIN_SAMPLES radii spread across the bin.
// Result: {data: Float32Array(count * 2 * 4), count, scaleMm, uMax, extentMm, fraction: [front, rear], binRows, lampRows}.
// binRows[e] holds the unit rows of element e for a flat spectrum, and lampRows[name][e] those of a lamp spectrum (core/spectra.js), each wavelength's Airy pattern weighted by spectrumUnitPower times its CIE weights.
export function dustHaloKernel(rig, model, lambdas, cols, rows, fractions = scatterFractions(rig, model, lambdas), count = HALO_KERNEL_SIZE) {
  const geo = model.geometry;
  const weights = spectralRGBWeights(lambdas);
  const lamps = SPECTRUM_PRESETS.filter((n) => n !== 'smooth');
  const lampWeights = lamps.map((n) => {
    const unit = spectrumUnitPower(n, lambdas);
    return weights.map((c, w) => c.map((v) => v * unit[w]));
  });
  const lampRows = Object.fromEntries(lamps.map((n) => [n, [null, null]]));
  const pixel = Math.sqrt((rig.sensor.width / cols) * (rig.sensor.height / rows));
  const scaleMm = 0.5 * pixel;
  const extentMm = Math.hypot(rig.sensor.width, rig.sensor.height);
  const uMax = Math.log1p(extentMm / scaleMm);
  const data = new Float32Array(count * 2 * 4);
  const binRows = [null, null];
  const scale = geo.irisScale;
  const area = fractions.irisAreaUv;
  ELEMENTS.forEach((name, e) => {
    const L = geo[name].distanceMm;
    const bins = model.dustBins && model.dustBins[e];
    if (!bins || !(area > 0)) return;
    const { lo, span } = bins;
    // Area weighted radius bins of the particles inside the axial iris, as fractions of the iris area.
    const binW = new Float64Array(HALO_RADIUS_BINS);
    for (let i = 0; i < model.discCount; i++) {
      if (model.discElement[i] !== e) continue;
      const o = i * 4;
      if (!insideIris(rig.iris, scale, model.discs[o], model.discs[o + 1])) continue;
      binW[bins.bin[i]] += (Math.PI * model.discs[o + 2] * model.discs[o + 2]) / area;
    }
    // One row per radius bin at unit weight, so a source's own kernel is a weighted sum of them (dustHaloRows).
    const unit = new Float32Array(HALO_RADIUS_BINS * count * 4);
    const lampUnit = lamps.map(() => new Float32Array(HALO_RADIUS_BINS * count * 4));
    for (let i = 0; i < count; i++) {
      const r = scaleMm * Math.expm1((i * uMax) / (count - 1));
      const theta = Math.atan(r / L);
      // The density per steradian becomes a density per mm^2 on the sensor with the paraxial factor 1 / L^2.
      for (let b = 0; b < HALO_RADIUS_BINS; b++) {
        const o = (b * count + i) * 4;
        for (let w = 0; w < lambdas.length; w++) {
          const lambdaMm = lambdas[w] * 1e-6;
          let q = 0;
          for (let j = 0; j < HALO_BIN_SAMPLES; j++) q += airy(theta, lo * Math.exp(((b + (j + 0.5) / HALO_BIN_SAMPLES) / HALO_RADIUS_BINS) * span), lambdaMm);
          const p = (q / HALO_BIN_SAMPLES) * (1 / (L * L));
          for (let ch = 0; ch < 3; ch++) unit[o + ch] += weights[w][ch] * p;
          lampWeights.forEach((lw, j) => {
            for (let ch = 0; ch < 3; ch++) lampUnit[j][o + ch] += lw[w][ch] * p;
          });
        }
        if (binW[b] > 0) for (let ch = 0; ch < 3; ch++) data[(e * count + i) * 4 + ch] += binW[b] * unit[o + ch];
      }
    }
    binRows[e] = unit;
    lamps.forEach((n, j) => {
      lampRows[n][e] = lampUnit[j];
    });
  });
  return { data, count, scaleMm, uMax, extentMm, fraction: fractions.dust.slice(), binRows, lampRows };
}

// Returns {r, dr}: the radii of a halo kernel's texels and their trapezoid half spans.
function haloTexels(kernel) {
  const n = kernel.count;
  const r = new Float64Array(n);
  for (let i = 0; i < n; i++) r[i] = kernel.scaleMm * Math.expm1((i * kernel.uMax) / (n - 1));
  const dr = new Float64Array(n);
  for (let j = 0; j < n; j++) dr[j] = 0.5 * (r[Math.min(n - 1, j + 1)] - r[Math.max(0, j - 1)]);
  return { r, dr };
}

// The weights of a 2D Gaussian blur of standard deviation sigma mm on the texels of a halo kernel: one list of [j, w] per texel.
// Texel i takes sum_j w_ij f_j, the trapezoid rule over rho of the radial form rho f(rho) / sigma^2 exp(-(r_i - rho)^2 / (2 sigma^2)) I0e(r_i rho / sigma^2), within HALO_BLUR_REACH sigma of r_i.
// Only the texels whose spacing to the next one is below HALO_BLUR_SPACING sigma get weights; farther out the row is kept as it is.
function haloBlurWeights(r, dr, sigma) {
  const n = r.length;
  const s2 = sigma * sigma;
  const reach = HALO_BLUR_REACH * sigma;
  const rows = [];
  for (let i = 0; i < n - 1; i++) {
    if (r[i + 1] - r[i] >= HALO_BLUR_SPACING * sigma) break;
    const row = [];
    for (let j = 0; j < n; j++) {
      const d = r[i] - r[j];
      if (d > reach) continue;
      if (-d > reach) break;
      row.push([j, (dr[j] * r[j] * Math.exp(-(d * d) / (2 * s2)) * besselI0e((r[i] * r[j]) / s2)) / s2]);
    }
    rows.push(row);
  }
  return rows;
}

// Blurs the halo row at texel offset `start` of `data` (count texels of 4 channels) with haloBlurWeights and scales each channel back to the energy it had, the trapezoid sum of 2 pi r times the row.
function blurHaloRow(data, start, r, dr, weights) {
  const n = r.length;
  const f = Float64Array.from(data.subarray(start * 4, (start + n) * 4));
  const g = Float64Array.from(f);
  weights.forEach((w, i) => {
    for (let ch = 0; ch < 4; ch++) {
      let v = 0;
      for (const [j, wj] of w) v += wj * f[j * 4 + ch];
      g[i * 4 + ch] = v;
    }
  });
  for (let ch = 0; ch < 4; ch++) {
    let ef = 0;
    let eg = 0;
    for (let j = 0; j < n; j++) {
      ef += dr[j] * r[j] * f[j * 4 + ch];
      eg += dr[j] * r[j] * g[j * 4 + ch];
    }
    const k = eg > 0 ? ef / eg : 0;
    for (let i = 0; i < n; i++) data[(start + i) * 4 + ch] = g[i * 4 + ch] * k;
  }
}

// Per halo kernel rows: halo k's row is the sum over radius bins of its weights (the dust specks inside its source's footprint, sourceFractions) times the kernel's unit row of that bin, of its source's spectrum (halo.spectrum, a lamp spectrum or smooth).
// Each row is then blurred by its source's image (halo.sigma, mm) and the pixel filter sigmaPx mm, of combined standard deviation hypot(sigmaPx, sigma) (blurHaloRow), as the scatter patterns are; a row whose combined deviation is 0 is kept.
// Returns a kernel like dustHaloKernel's whose row k belongs to halos[k], for dustHaloAt and the halo texture.
export function dustHaloRows(kernel, halos, sigmaPx) {
  const n = kernel.count;
  const data = new Float32Array(Math.max(1, halos.length) * n * 4);
  const { r, dr } = haloTexels(kernel);
  const blurs = new Map();
  halos.forEach((h, k) => {
    // A halo with a row of its own (rearRows) takes it in place of the radius bins.
    if (h.fixed) data.set(h.fixed, k * n * 4);
    const unit = h.fixed ? null : h.spectrum && h.spectrum !== 'smooth' ? kernel.lampRows[h.spectrum][h.element] : kernel.binRows[h.element];
    if (!unit && !h.fixed) return;
    for (let b = 0; unit && b < HALO_RADIUS_BINS; b++) {
      const w = h.weights[b];
      if (!(w > 0)) continue;
      for (let i = 0; i < n * 4; i++) data[k * n * 4 + i] += w * unit[b * n * 4 + i];
    }
    const sigma = Math.hypot(sigmaPx || 0, h.sigma || 0);
    if (!(sigma > 0)) return;
    if (!blurs.has(sigma)) blurs.set(sigma, haloBlurWeights(r, dr, sigma));
    blurHaloRow(data, k * n, r, dr, blurs.get(sigma));
  });
  return { ...kernel, data };
}

// Returns the kernel value of row e at radius r mm by linear interpolation between texels, as kernels/contamination.wgsl reads it: [r, g, b].
export function dustHaloAt(kernel, e, r) {
  if (!(r < kernel.extentMm)) return [0, 0, 0];
  const t = (Math.log1p(r / kernel.scaleMm) / kernel.uMax) * (kernel.count - 1);
  const i = Math.min(kernel.count - 2, Math.floor(t));
  const f = t - i;
  const o = (e * kernel.count + i) * 4;
  const d = kernel.data;
  return [0, 1, 2].map((c) => d[o + c] * (1 - f) + d[o + 4 + c] * f);
}

// Energy and center of an emitter's patterns, on either element: the energy its direct path delivers (deliveredShare), centered on its chief ray hit.
// Small angle scatter follows the source's own path through the rest of the lens, so the scatter of either element is a share of the light the direct path carries.
// The energy of a lamp emitter is taken at its luminance in every channel (emitterLayerScale), since its patterns carry the color of its spectrum per wavelength.
// Returns {x, y, energy: [r, g, b], sigma} or null.
function patternSource(rig, emitter, efl, delivered, lambdas = [AUTO_FOCUS_LAMBDA_NM]) {
  const energy = emitterEnergy(rig, emitter, efl, emitterLayerScale(emitter));
  if (!energy) return null;
  const sigma = sourceSigma(emitter, efl);
  const hit = chiefRayImage(rig, emitter, AUTO_FOCUS_LAMBDA_NM);
  if (!hit) return null;
  const share = deliveredShare(rig, emitter, delivered);
  if (!(share > 0)) return null;
  const color = emitterEnergy(rig, emitter, efl, emitterLayerColor(emitter, lambdas)) || [0, 0, 0];
  return { x: hit.x, y: hit.y, energy: energy.map((v) => v * share), color: color.map((v) => v * share), sigma };
}

// Standard deviation in mm along any axis of the image of an emitter's disc: a uniform disc of image radius efl tan(angularRadius) has rms radius / 2 per axis.
export function sourceSigma(emitter, efl) {
  const a = emitter.angularRadius > 0 ? Math.min(emitter.angularRadius, 0.49 * Math.PI) : 0;
  return (efl * Math.tan(a)) / 2;
}

// Returns the per emitter patterns of the contamination of a normalized rig.
// Result: {halos: [{x, y, element, color, sigma}], scatter: [{x, y, axis: [ax, ay], widthA, widthB, kind, component, color, extentA, extentB}], fractions: Float32Array (component * waveCount + w), waveCount, glareScatter: count of scatter entries for the glare layer (they come first)}.
// widthA and widthB are in mm per nm of wavelength: the Gaussian standard deviations along the axis and across it, or for a scratch the sinc scale L lambda / w along the axis and the Gaussian width across it.
// wedge is a scratch piece's angular spread in radians, half the turn of its piece of a curved scratch (0 for a straight one): its streak widens across by wedge times the distance along it, so the streaks of neighboring pieces join into the continuous fan a curved scratch diffracts.
// A smudge pattern of kind SCATTER_KCORR has the K-correlation spectrum with exponent `exponent`, its widths the scales L lambda / (2 pi l) per nm.
// sigma is the standard deviation in mm of the source's image (sourceSigma), added in quadrature to the pixel filter.
// A scratch streak's spread is the standard deviation of the natural log of the widths along its piece (scatterDensity averages over them).
// Halos carry the radius bin weights of the dust in their source's footprint (weights) for their kernel row, and their source's spectrum.
// A lamp emitter's scatter takes its spectrum per wavelength: its component rows are the fractions times spectrumUnitPower, so the kernel's flat spectrum CIE weights sum them to the lamp's color, and its color is its luminance (patternSource).
// Every pattern carries contamination.gain and is drawn into the contamination layer whether or not the starburst and the glare are on.
// A component's scatter is weighted by the specular share of the other components (specularShare over its own), and loses the glare's share (glareShare) as the specular light does.
// Haze has one component for every source; each source's smudge and scratch patterns get components of their own, from its footprints (sourceFractions), after the haze components in source order, and a pattern whose fraction is 0 at every wavelength is left out.
// The gain of the contamination layer, contamination.gain (1 when a rig leaves it out).
export function contaminationGain(rig) {
  const g = rig.contamination && rig.contamination.gain;
  return typeof g === 'number' ? g : 1;
}

export function contaminationSources(rig, model, emitters, lambdas, fractions = scatterFractions(rig, model, lambdas), rows = [null, null]) {
  const geo = model.geometry;
  const efl = geo.efl;
  const sh = fractions.shares;
  const gain = contaminationGain(rig) * (1 - glareShare(rig));
  const specular = specularShare(model, sh);
  const weight = (own) => (own > 0 ? (gain * specular) / own : 0);
  const delivered = new Map();
  const components = [];
  const scatterDefs = [];
  const nm = 1e-6;
  {
    fractions.smudge.forEach((f, k) => {
      const s = model.smudges[k];
      const L = geo[ELEMENTS[s.element]].distanceMm;
      const across = s.wipe + Math.PI / 2;
      // A Gaussian correlation of length l scatters a Gaussian of standard deviation L lambda / (sqrt 2 pi l); a K-correlation spectrum has the scale L lambda / (2 pi l).
      const kcorr = s.tailExponent > 1;
      const d = kcorr ? 2 * Math.PI : Math.SQRT2 * Math.PI;
      scatterDefs.push({
        element: s.element, kind: kcorr ? SCATTER_KCORR : SCATTER_GAUSSIAN, exponent: kcorr ? s.tailExponent : 0, shape: kcorr ? kcorrShape(s.tailExponent) : null, component: -1, source: ['smudge', k], bins: true, axis: [Math.cos(across), Math.sin(across)],
        widthA: (L * nm) / (d * s.streakWidthUm * 1e-3), widthB: (L * nm) / (d * s.streakLengthUm * 1e-3), gain: weight(sh.smudge[k]),
      });
    });
    fractions.haze.forEach((f, k) => {
      const z = model.hazes[k];
      const L = geo[ELEMENTS[z.element]].distanceMm;
      const w = (L * nm) / (Math.SQRT2 * Math.PI * z.correlationUm * 1e-3);
      components.push(f.F);
      scatterDefs.push({ element: z.element, kind: SCATTER_GAUSSIAN, component: components.length - 1, axis: [1, 0], widthA: w, widthB: w, gain: weight(sh.haze[k]) });
    });
    // A smudge ridge piece diffracts as a scratch piece does, a streak perpendicular to it, from the part of it inside the source's beam.
    model.ridges.forEach((r, i) => {
      const L = geo[ELEMENTS[r.element]].distanceMm;
      const R = geo[ELEMENTS[r.element]].pupilRadiusMm;
      const across = r.dir + Math.PI / 2;
      scatterDefs.push({
        element: r.element, kind: SCATTER_SCRATCH, component: -1, source: ['ridges', i], wedge: spreadOf(r.turn), spread: 0, axis: [Math.cos(across), Math.sin(across)],
        widthA: (L * nm) / (2 * r.hw * R), widthB: (L * nm) / (r.len * R * Math.sqrt(2 * Math.PI)), gain: weight(sh.ridge[i]),
      });
    });
  }
  const glareScatterDefs = scatterDefs.length;
  {
    for (const f of fractions.scratches) {
      const e = f.element;
      const L = geo[ELEMENTS[e]].distanceMm;
      const R = geo[ELEMENTS[e]].pupilRadiusMm;
      const o = f.index * 8;
      const wMm = 2 * model.segs[o + 4] * R;
      const lMm = model.segs[o + 7] * R;
      const across = model.segAngle[f.index] + Math.PI / 2;
      scatterDefs.push({
        element: e, kind: SCATTER_SCRATCH, component: -1, source: ['scratches', f.index], wedge: spreadOf(model.segTurn[f.index]), spread: model.segSpread[f.index], axis: [Math.cos(across), Math.sin(across)],
        widthA: (L * nm) / wMm, widthB: (L * nm) / (lMm * Math.sqrt(2 * Math.PI)), gain: weight(scratchSpecular(model, sh, f.index)),
      });
    }
  }
  const halos = [];
  const scatter = [];
  const glareScatter = [];
  const perSource = scatterDefs.some((d) => d.component < 0);
  // Component rows of the shared components (haze without per source patterns) weighted by a lamp spectrum, by `${component}|${spectrum}`.
  const lampComponents = new Map();
  const units = new Map();
  const unitOf = (name) => {
    if (!units.has(name)) units.set(name, spectrumUnitPower(name, lambdas));
    return units.get(name);
  };
  for (const em of emitters) {
    const spectrum = em.spectrum && em.spectrum !== 'smooth' ? em.spectrum : 'smooth';
    const unit = spectrum === 'smooth' ? null : unitOf(spectrum);
    // A component row for this source: the fractions as they are for the smooth spectrum, times the lamp's unit power for a lamp.
    const pushComponent = (F) => {
      components.push(unit ? Array.from(F, (v, w) => v * unit[w]) : F);
      return components.length - 1;
    };
    const sharedComponent = (c) => {
      if (!unit || c < 0) return c;
      const key = `${c}|${spectrum}`;
      if (!lampComponents.has(key)) lampComponents.set(key, pushComponent(components[c]));
      return lampComponents.get(key);
    };
    const source = patternSource(rig, em, efl, delivered, lambdas);
    const sourceOf = () => source;
    // This source's own scratch and smudge fractions, from its footprints on the two elements.
    let own = null;
    const ownFractions = () => {
      if (!own) {
        const rear = sourceOf(1);
        own = sourceFractions(rig, model, lambdas, [footprintCenter(geo, em, 0, null), rear ? footprintCenter(geo, em, 1, rear) : null], fractions);
      }
      return own;
    };
    // Each source's dust halo comes from the specks inside its own footprint (sourceFractions dust), as a kernel row of its own (dustHaloRows).
    {
      for (let e = 0; e < 2; e++) {
        if (!(fractions.dust[e] > 0)) continue;
        const p = sourceOf(e);
        if (!p) continue;
        const weights = ownFractions().dust[e];
        if (!weights.some((w) => w > 0)) continue;
        const w = weight(dustOpen(sh, e) ** 2);
        halos.push({ x: p.x, y: p.y, element: e, weights, spectrum, color: p.energy.map((v) => v * w), sigma: p.sigma });
      }
      // The rear element's drops send the light they cover into their cone, and its dust the share `diffuse` of the light it blocks into a Lambertian lobe, both centered on the source's image (rearRows), at the axial covered fractions.
      const p = sourceOf(1);
      if (p) {
        const w = weight(dustOpen(sh, 1) ** 2);
        const split = coveredSplit(sh, 1);
        const shares = [split[0], split[1] * rig.contamination.rear.dust.diffuse];
        rows.forEach((row, j) => {
          if (row && shares[j] > 0) halos.push({ x: p.x, y: p.y, element: 1, weights: [], spectrum: 'smooth', fixed: row, color: p.color.map((v) => v * w * shares[j]), sigma: p.sigma });
        });
      }
    }
    scatterDefs.forEach((d, k) => {
      const p = sourceOf(d.element);
      if (!p) return;
      const place = (component, axis, wedge = d.wedge || 0) => {
        const entry = {
          x: p.x, y: p.y, axis, widthA: d.widthA, widthB: d.widthB, wedge, exponent: d.exponent || 0, shape: d.shape || null, sigma: p.sigma, spread: d.spread || 0,
          kind: d.kind, component, color: p.energy.map((v) => v * d.gain),
        };
        (k < glareScatterDefs ? glareScatter : scatter).push(entry);
      };
      if (!perSource || d.component >= 0) {
        place(sharedComponent(d.component), d.axis);
        return;
      }
      const own = ownFractions()[d.source[0]][d.source[1]];
      if (d.bins) {
        // One pattern per direction bin of the smudge's streaks, each across its own bin's direction.
        for (const bin of own.bins) {
          const c = pushComponent(bin.F);
          // A bin's streaks run over its whole width of directions, so it spreads over it rather than drawing one line.
          place(c, [Math.cos(bin.across), Math.sin(bin.across)], model.smudges[d.source[1]].wipeRadius > 0 ? spreadOf(Math.PI / WIPE_BINS) : 0);
        }
        return;
      }
      if (!own.F.some((v) => v > 0)) return;
      place(pushComponent(own.F), d.axis);
    });
  }
  const waveCount = lambdas.length;
  const table = new Float32Array(Math.max(1, components.length) * waveCount);
  components.forEach((F, k) => table.set(F, k * waveCount));
  return { halos, scatter: [...glareScatter, ...scatter], glareScatter: glareScatter.length, fractions: table, waveCount };
}

// Distance in mm along a scratch streak beyond which it stays below minValue (contamination.minValue) in the displayed layer at exposureGain (2^render.exposure), or Infinity when minValue is 0.
// Past its first zeros the streak is at most its fringe envelope k pi / (2 sqrt 2) / (2 pi^2 a^2) (streakProfile, with k the widest width's scale at the longest wavelength) times the peak 1 / (sqrt(2 pi) sb) of its profile across, the brightest channel of its color, and peakFraction, the largest of its component fractions, which bounds every wavelength's weighted sum; the reach is where that bound equals minValue.
export function streakReach(s, peakFraction, lambdaMaxNm, sigmaPx, minValue, exposureGain) {
  if (!(minValue > 0)) return Infinity;
  const sp = Math.hypot(sigmaPx, s.sigma || 0);
  const widest = s.spread > 0 ? Math.exp(-s.spread * WIDTH_NODES[0]) : 1;
  const k = s.widthA * lambdaMaxNm * widest;
  const sb = Math.hypot(s.widthB * lambdaMaxNm, sp);
  const peak = Math.max(...s.color) * peakFraction * exposureGain;
  const bound = (peak * k * (Math.PI / (2 * Math.SQRT2))) / (2 * Math.PI * Math.PI * Math.sqrt(2 * Math.PI) * sb);
  return Math.sqrt(Math.max(0, bound) / minValue);
}

// Half extents in mm of a scatter pattern along its axis and across it, at the longest wavelength, for a pixel filter of sigmaPx mm, on a sensor of sensor.width by sensor.height mm.
// A K-correlation pattern reaches where its enclosed energy is that of a Gaussian at SCATTER_REACH standard deviations, and no further than the sensor corner farthest from its center, since light beyond it leaves the frame.
// A scratch streak reaches SCRATCH_ZEROS zeros of its widest width's profile, or `reach` (streakReach) when that is shorter.
export function scatterExtent(s, lambdaMaxNm, sigmaPx, sensor, reach = Infinity) {
  const sp = Math.hypot(sigmaPx, s.sigma || 0);
  if (s.kind === SCATTER_SCRATCH) {
    const widest = s.spread > 0 ? Math.exp(-s.spread * WIDTH_NODES[0]) : 1;
    const along = Math.min(SCRATCH_ZEROS * s.widthA * lambdaMaxNm * widest, reach) + 2 * sp;
    return [along, SCATTER_REACH * Math.hypot(s.widthB * lambdaMaxNm, sp, (s.wedge || 0) * along)];
  }
  const sa = Math.hypot(s.widthA * lambdaMaxNm, sp);
  const sb = Math.hypot(s.widthB * lambdaMaxNm, sp);
  const wedge = s.wedge || 0;
  if (s.kind === SCATTER_KCORR) {
    const q = Math.sqrt(Math.expm1((SCATTER_REACH * SCATTER_REACH) / (s.exponent - 1)));
    const frame = Math.hypot(Math.abs(s.x) + sensor.width / 2, Math.abs(s.y) + sensor.height / 2);
    return [Math.min(q * sa, frame), Math.min(q * Math.hypot(sb, wedge * q * sa), frame)];
  }
  return [SCATTER_REACH * sa, SCATTER_REACH * Math.hypot(sb, wedge * SCATTER_REACH * sa)];
}

function sinc(x) {
  if (Math.abs(x) < 1e-8) return 1;
  const p = Math.PI * x;
  return Math.sin(p) / p;
}

// sinc^2(x) blurred by a Gaussian of standard deviation r in units of x.
// The fringes of sinc^2 = (1 - cos 2 pi x) / (2 pi^2 x^2) lose the contrast exp(-2 pi^2 r^2), so it is blended by that toward its mean over a fringe, 1 / (2 pi^2 x^2) capped at 1, which pi / (2 sqrt 2) normalizes to unit area.
export function streakProfile(x, r) {
  const q = sinc(x);
  const keep = Math.exp(-2 * Math.PI * Math.PI * r * r);
  const mean = Math.min(1, 1 / (2 * Math.PI * Math.PI * x * x)) * (Math.PI / (2 * Math.SQRT2));
  return keep * q * q + (1 - keep) * mean;
}

// Drawn density of a scatter pattern at offset (a, b) mm along its axis and across it, at wavelength lambdaNm, as a fraction of its energy per mm^2 before the component fraction.
// sigmaPx is the pixel filter in mm; with the source's own sigma it is added in quadrature to every width and blurs a scratch streak's fringes (streakProfile), and a scratch's width spread averages its streak over WIDTH_NODES widths.
// A K-correlation pattern is the elliptical density (C - 1) / (2 pi sa sb) (1 + a^2 / sa^2 + b^2 / sb^2)^(-(C + 1) / 2), which integrates to 1 for C > 1.
// kernels/contamination.wgsl fsScatter mirrors it.
export function scatterDensity(s, a, b, lambdaNm, sigmaPx) {
  const sp = Math.hypot(sigmaPx, s.sigma || 0);
  if (s.kind === SCATTER_SCRATCH) {
    const k = s.widthA * lambdaNm;
    const sb = Math.hypot(s.widthB * lambdaNm, sp, (s.wedge || 0) * a);
    // The streak averaged over the widths along the piece, exp(spread * z) times its own at the WIDTH_NODES quantiles; each width's streak integrates to 1.
    let along = 0;
    const nodes = s.spread > 0 ? WIDTH_NODES : [0];
    for (const z of nodes) {
      const kz = k * Math.exp(-(s.spread || 0) * z);
      if (Math.abs(a) <= SCRATCH_ZEROS * kz) along += streakProfile(a / kz, sp / kz) / kz;
    }
    along /= nodes.length;
    return along * (Math.exp((-0.5 * b * b) / (sb * sb)) / (Math.sqrt(2 * Math.PI) * sb));
  }
  const sa = Math.hypot(s.widthA * lambdaNm, sp);
  const sb = Math.hypot(s.widthB * lambdaNm, sp);
  const wedge = s.wedge || 0;
  if (s.kind === SCATTER_KCORR) {
    // The elliptical density factors into its marginal along the axis and the conditional across it, a scaled Student t of scale sb sqrt(1 + a^2 / sa^2); the wedge widens that scale in quadrature.
    const c = s.exponent;
    const [along, across] = s.shape || kcorrShape(c);
    const ua2 = (a * a) / (sa * sa);
    const sc = Math.hypot(sb * Math.sqrt(1 + ua2), wedge * a);
    const ub2 = (b * b) / (sc * sc);
    return (along / sa) * (1 + ua2) ** (-c / 2) * (across / sc) * (1 + ub2) ** (-(c + 1) / 2);
  }
  const sw = Math.hypot(sb, wedge * a);
  return (Math.exp((-0.5 * a * a) / (sa * sa)) / (Math.sqrt(2 * Math.PI) * sa)) * (Math.exp((-0.5 * b * b) / (sw * sw)) / (Math.sqrt(2 * Math.PI) * sw));
}

// RGB value a scatter pattern draws at sensor point (x, y) mm: color times the sum over wavelengths of the CIE weight times the component fraction times scatterDensity.
export function scatterValueAt(s, sources, lambdas, x, y, sigmaPx) {
  const weights = spectralRGBWeights(lambdas);
  const dx = x - s.x;
  const dy = y - s.y;
  const a = dx * s.axis[0] + dy * s.axis[1];
  const b = -dx * s.axis[1] + dy * s.axis[0];
  const out = [0, 0, 0];
  for (let w = 0; w < lambdas.length; w++) {
    const p = sources.fractions[s.component * sources.waveCount + w] * scatterDensity(s, a, b, lambdas[w], sigmaPx);
    for (let c = 0; c < 3; c++) out[c] += weights[w][c] * p;
  }
  return out.map((v, c) => v * s.color[c]);
}

// ---- defocused disks of water drops and dust (engine/lensed-pack/src/stages/disks.rs) ----
// A particle on the front element sends the light it takes from a source on into many directions; as an object at the lens it is out of focus, and the light of the directions whose rays from it pass the iris and every rim lands on the sensor as a disk of the iris shape.
// The pixel at sensor point x takes the direction of field tangent x / efl; a particle at front element point P lights it when the ray from P in that direction passes the iris and every rim (diskTable, traced through the lens).
// The layer is the sum over particles of their area times their pass, times the sum over sources of their irradiance on the element times the angular function: a water drop's cone about the incident direction (dropCone) or the Lambertian lobe of the share `diffuse` of the light dust blocks (Lambert 1760).

// Unpolarized Fresnel transmission from index n1 into n2 at the cosine of incidence cosI, 0 past the critical angle (Born and Wolf, section 1.5.3).
export function fresnelTransmission(n1, n2, cosI) {
  const si = (n1 / n2) * Math.sqrt(Math.max(0, 1 - cosI * cosI));
  if (si >= 1) return 0;
  const ct = Math.sqrt(1 - si * si);
  const rs = ((n1 * cosI - n2 * ct) / (n1 * cosI + n2 * ct)) ** 2;
  const rp = ((n1 * ct - n2 * cosI) / (n1 * ct + n2 * cosI)) ** 2;
  return 1 - 0.5 * (rs + rp);
}

// The cone of a spherical cap drop of contact angle contactDeg on glass of index nGlass at normal incidence: {max, share, bins}, the light per steradian of deviation from the incident direction per unit of the light on its contact circle, in DROP_CONE_TEXELS uniform bins out to max radians, and its integral.
// On the front element (exit false) the light enters the cap from air and leaves through the flat contact face into the glass, its direction there given as the air direction that refracts into it, sin(delta) = n sin(beta - beta').
// On the rear element (exit true) the light leaves the glass through the flat contact face and the cap into air, sin(beta + delta) = n sin(beta); past the critical angle it stays in the drop.
// beta is the tilt of the cap's normal where a ray crosses it, so a ray at radius R sin(beta) carries 2 sin(beta) cos(beta) d(beta) / sin^2(contact) of the light on the contact circle, times the Fresnel transmissions of both faces.
export function dropCone(contactDeg, nGlass, exit) {
  const c = (contactDeg * Math.PI) / 180;
  const nw = WATER_INDEX;
  const n = DROP_CONE_SAMPLES;
  const db = c / n;
  const rays = [];
  for (let i = 0; i < n; i++) {
    const b = (i + 0.5) * db;
    const weight = (2 * Math.sin(b) * Math.cos(b) * db) / (Math.sin(c) * Math.sin(c));
    if (!exit) {
      const psi = b - Math.asin(Math.sin(b) / nw);
      const s = nw * Math.sin(psi);
      if (s < 1) rays.push([Math.asin(s), weight * fresnelTransmission(1, nw, Math.cos(b)) * fresnelTransmission(nw, nGlass, Math.cos(psi))]);
    } else {
      const s = nw * Math.sin(b);
      if (s < 1) rays.push([Math.asin(s) - b, weight * fresnelTransmission(nGlass, nw, 1) * fresnelTransmission(nw, 1, Math.cos(b))]);
    }
  }
  const max = rays.reduce((m, r) => Math.max(m, r[0]), 0);
  const k = DROP_CONE_TEXELS;
  const bins = new Float64Array(k);
  let share = 0;
  if (max > 0) {
    for (const [d, e] of rays) {
      bins[Math.min(k - 1, Math.floor((d / max) * k))] += e;
      share += e;
    }
    for (let j = 0; j < k; j++) bins[j] /= 2 * Math.PI * (Math.cos((j / k) * max) - Math.cos(((j + 1) / k) * max));
  }
  return { max, share, bins };
}

// The cone's value per steradian at deviation delta radians, linear between bin centers and 0 past max.
export function coneAt(cone, delta) {
  if (!(cone.max > 0) || delta >= cone.max || delta < 0) return 0;
  const k = cone.bins.length;
  const t = (delta / cone.max) * k - 0.5;
  if (t <= 0) return cone.bins[0];
  const i = Math.min(k - 1, Math.floor(t));
  const j = Math.min(k - 1, i + 1);
  const f = t - i;
  return cone.bins[i] * (1 - f) + cone.bins[j] * f;
}

// The cone at deviation delta with its edge at max blurred by a box of angular width w: the cone's value, held at its last bin past the edge, times clamp((max - delta) / w + 0.5, 0, 1).
export function coneEdgeAt(cone, delta, w) {
  if (!(cone.max > 0)) return 0;
  const k = w > 0 ? Math.min(1, Math.max(0, (cone.max - delta) / w + 0.5)) : delta < cone.max ? 1 : 0;
  if (k <= 0) return 0;
  return coneAt(cone, Math.min(delta, cone.max * (1 - 0.5 / cone.bins.length))) * k;
}

const DISK_MISS = [4, 4, -1];

// Traces the ray from point (px, py) of the plane at z relative to the vertex of surface `surface` (0 when left out) in the direction of field tangent (t, 0) through the surfaces from `start` on without clipping: its stop UV and its margin, the least of 1 - r / semiDiameter over every surface but the stop (at least -1), or DISK_MISS.
export function diskRay(lens, n, px, py, t, z = 0, surface = 0, start = 0) {
  const m = Math.hypot(t, 1);
  let d = [t / m, 0, 1 / m];
  const z0 = lens.surfaces[surface].vertexZ + z;
  let pos = [px - d[0], py - d[1], z0 - d[2]];
  let stop = null;
  let margin = 1;
  for (let k = start; k < lens.surfaces.length; k++) {
    const s = lens.surfaces[k];
    const tt = intersectSurface(s, pos, d, true);
    if (!(tt >= 0)) return DISK_MISS;
    pos = [pos[0] + tt * d[0], pos[1] + tt * d[1], pos[2] + tt * d[2]];
    if (s.type === 'stop') {
      if (!stop) stop = [pos[0] / s.semiDiameter, pos[1] / s.semiDiameter];
      if (n[k] === n[k + 1]) continue;
    } else {
      margin = Math.min(margin, 1 - Math.hypot(pos[0], pos[1]) / s.semiDiameter);
    }
    const o = refract(d, surfaceNormal(s, pos), n[k], n[k + 1]);
    if (!o) return DISK_MISS;
    const l = Math.hypot(o[0], o[1], o[2]);
    d = [o[0] / l, o[1] / l, o[2] / l];
  }
  return stop ? [stop[0], stop[1], Math.max(-1, margin)] : DISK_MISS;
}

// The color channels of the disk table.
export const DISK_CHANNELS = 3;

// The wavelength of each color channel at which the disk table is traced: the mean of the rig's wavelength samples (render.wavelengths) weighted by the positive part of each channel's Rec. 709 weight (spectralRGBWeights).
export function diskWavelengths(rig) {
  const lambdas = wavelengthSamples(Math.max(1, rig.render.wavelengths));
  const w = spectralRGBWeights(lambdas, 'rec709');
  return [0, 1, 2].map((c) => {
    let num = 0;
    let den = 0;
    lambdas.forEach((l, i) => {
      const k = Math.max(0, w[i][c]);
      num += l * k;
      den += k;
    });
    return den > 0 ? num / den : AUTO_FOCUS_LAMBDA_NM;
  });
}

// The sag of lens surface `surface` (the first when left out) relative to its vertex at (x, y), 0 where it has none.
export function sagAt(rig, x, y, surface = 0) {
  const s = rig.lens.surfaces[surface];
  const z = surfaceSagZ(s, x, y) - s.vertexZ;
  return Number.isFinite(z) ? z : 0;
}

// Points per side of the grid over a surface's clear aperture on which diskPlane takes the least and the largest sag.
export const DISK_SAG_NODES = 33;

// The plane of the pass table of lens surface `surface` (the first when left out) and the half width of its grid: [z, half], z the least sag of the surface over its clear aperture or 0, half = sd + (largest sag - z) tauMax, which every ray of a particle on the surface crosses within.
export function diskPlane(rig, tauMax, surface = 0) {
  const sd = rig.lens.surfaces[surface].semiDiameter;
  const k = DISK_SAG_NODES;
  let lo = 0;
  let hi = 0;
  for (let j = 0; j < k; j++) {
    for (let i = 0; i < k; i++) {
      const x = sd * ((2 * i) / (k - 1) - 1);
      const y = sd * ((2 * j) / (k - 1) - 1);
      if (Math.hypot(x, y) <= sd) {
        const z = sagAt(rig, x, y, surface);
        lo = Math.min(lo, z);
        hi = Math.max(hi, z);
      }
    }
  }
  return [lo, sd + (hi - lo) * tauMax];
}

// Fills the nodes of a pass table whose ray was not traced (DISK_MISS), layer by layer: `data` holds layers of nodes by nodes points of (u, v, margin, 0).
// A missed node next to traced ones takes the stop UV its neighbors continue to, the mean over the four grid directions of 2 a - b for the two traced nodes a and b in a row (of a alone when no direction has two), and the margin -1; the nodes filled in one pass count as traced in the next, until none is left.
// The table is read between its nodes, so a missed node's value reaches the particles beside it: with the stop UV continued, the change of stop UV over the element stays that of the traced rays up to the last of them.
export function fillDiskTable(data, nodes) {
  const n = nodes;
  const layers = data.length / (n * n * 4);
  const steps = [[-1, 0], [1, 0], [0, -1], [0, 1]];
  for (let l = 0; l < layers; l++) {
    const o0 = l * n * n * 4;
    const traced = new Uint8Array(n * n);
    let left = 0;
    for (let i = 0; i < n * n; i++) {
      traced[i] = data[o0 + i * 4] === DISK_MISS[0] && data[o0 + i * 4 + 1] === DISK_MISS[1] && data[o0 + i * 4 + 2] === DISK_MISS[2] ? 0 : 1;
      if (!traced[i]) left++;
    }
    if (left === n * n) continue;
    while (left > 0) {
      const add = [];
      for (let y = 0; y < n; y++) {
        for (let x = 0; x < n; x++) {
          if (traced[y * n + x]) continue;
          let lu = 0;
          let lv = 0;
          let nl = 0;
          let cu = 0;
          let cv = 0;
          let nc = 0;
          for (const [dx, dy] of steps) {
            const x1 = x + dx;
            const y1 = y + dy;
            if (x1 < 0 || x1 >= n || y1 < 0 || y1 >= n || !traced[y1 * n + x1]) continue;
            const a = o0 + (y1 * n + x1) * 4;
            const x2 = x + 2 * dx;
            const y2 = y + 2 * dy;
            if (x2 >= 0 && x2 < n && y2 >= 0 && y2 < n && traced[y2 * n + x2]) {
              const b = o0 + (y2 * n + x2) * 4;
              lu += 2 * data[a] - data[b];
              lv += 2 * data[a + 1] - data[b + 1];
              nl++;
            } else {
              cu += data[a];
              cv += data[a + 1];
              nc++;
            }
          }
          if (nl) add.push(y * n + x, lu / nl, lv / nl);
          else if (nc) add.push(y * n + x, cu / nc, cv / nc);
        }
      }
      if (!add.length) break;
      for (let k = 0; k < add.length; k += 3) {
        const o = o0 + add[k] * 4;
        data[o] = add[k + 1];
        data[o + 1] = add[k + 2];
        data[o + 2] = -1;
        traced[add[k]] = 1;
        left--;
      }
    }
  }
  return data;
}

// A pass table {tauMax, sd, z, surface, start, a, b, nodes, channels, data} traced per channel (diskWavelengths) over a DISK_PUPIL_NODES grid of the plane at z of surface `surface` and DISK_FIELD_NODES field tangents, through the surfaces from `start` on, its missed nodes filled (fillDiskTable).
function traceTable(rig, surface, start, z, sd, tauMax, a, b) {
  const lens = rig.lens;
  const k = DISK_PUPIL_NODES;
  const nf = DISK_FIELD_NODES;
  const data = new Float32Array(DISK_CHANNELS * nf * k * k * 4);
  diskWavelengths(rig).forEach((lambda, c) => {
    const n = mediumIndices(lens, lambda);
    for (let i = 0; i < nf; i++) {
      const t = (tauMax * i) / (nf - 1);
      for (let y = 0; y < k; y++) {
        const py = sd * (((y + 0.5) / k) * 2 - 1);
        for (let x = 0; x < k; x++) {
          const r = diskRay(lens, n, sd * (((x + 0.5) / k) * 2 - 1), py, t, z, surface, start);
          data.set([r[0], r[1], r[2]], (((c * nf + i) * k + y) * k + x) * 4);
        }
      }
    }
  });
  fillDiskTable(data, k);
  return { tauMax, sd, z, surface, start, a, b, nodes: k, channels: DISK_CHANNELS, data };
}

// The pass table of the front element: per color channel (traced at diskWavelengths), per field tangent node t_i = tauMax i / (DISK_FIELD_NODES - 1) along +x out to the sensor corner, and per point of a DISK_PUPIL_NODES grid over [-sd, sd]^2 of the plane at z in front of the first surface's vertex (diskPlane), (u, v, margin, 0) of diskRay; a = 0 and b = efl map a direction tangent to the sensor (a lens focused at infinity).
// A particle at height h in front of the plane (behind it when h is negative) sends the ray of field tangent (t, 0) through the plane at its own point plus h (t, 0), so the table also serves a pane in front of the lens.
export function diskTable(rig, efl) {
  const tauMax = Math.hypot(rig.sensor.width, rig.sensor.height) / 2 / efl;
  const [z, sd] = diskPlane(rig, tauMax);
  return traceTable(rig, 0, 0, z, sd, tauMax, 0, efl);
}

// The first surface the light of dust on lens surface j crosses: the dust lies on the surface's air side, so j + 1 when air follows it and j when air comes before it; null for the first surface, a surface at or after the stop, or one with glass on both sides.
export function innerStart(rig, j) {
  const lens = rig.lens;
  const stop = lens.surfaces.findIndex((x) => x.type === 'stop');
  if (stop < 0 || j < 1 || j >= stop) return null;
  const n = mediumIndices(lens, AUTO_FOCUS_LAMBDA_NM);
  const air = (k) => Math.abs(n[k] - 1) < 1e-9;
  if (air(j + 1)) return j + 1;
  if (air(j)) return j;
  return null;
}

// Height of the parallel ray of rayMatrix as a share of the surface's semi diameter.
export const DISK_MAP_HEIGHT = 1e-3;

// The paraxial mapping of the surfaces from `start` on, from the plane at z of surface `surface` to the sensor: [a, b] with landing height a y + b tau, from two rays near the axis, one parallel at height DISK_MAP_HEIGHT times the surface's semi diameter and one from the axis at tangent DISK_STOP_ANGLE; null when one misses.
export function rayMatrix(rig, surface, start, z) {
  const lens = rig.lens;
  const n = mediumIndices(lens, AUTO_FOCUS_LAMBDA_NM);
  const z0 = lens.surfaces[surface].vertexZ + z;
  const land = (y, t) => {
    let pos = [y, 0, z0];
    const l0 = Math.hypot(t, 1);
    let d = [t / l0, 0, 1 / l0];
    for (let k = start; k < lens.surfaces.length; k++) {
      const s = lens.surfaces[k];
      const tt = intersectSurface(s, pos, d, true);
      if (!(tt >= 0)) return null;
      pos = [pos[0] + tt * d[0], pos[1] + tt * d[1], pos[2] + tt * d[2]];
      if (s.type === 'stop' && n[k] === n[k + 1]) continue;
      const o = refract(d, surfaceNormal(s, pos), n[k], n[k + 1]);
      if (!o) return null;
      const l = Math.hypot(o[0], o[1], o[2]);
      d = [o[0] / l, o[1] / l, o[2] / l];
    }
    if (!(d[2] > 0)) return null;
    return pos[0] + ((rig.sensor.z - pos[2]) / d[2]) * d[0];
  };
  const y = DISK_MAP_HEIGHT * lens.surfaces[surface].semiDiameter;
  const ay = land(y, 0);
  const bt = land(0, DISK_STOP_ANGLE);
  return ay === null || bt === null ? null : [ay / y, bt / DISK_STOP_ANGLE];
}

// The pass table of dust on inner lens surface j, or null when the surface carries none (innerStart) or its rays do not reach the sensor; its largest field tangent is that of the sensor corner from the surface's rim, (half diagonal + |a| sd) / b.
export function innerTable(rig, j) {
  const start = innerStart(rig, j);
  if (start === null) return null;
  const [z0] = diskPlane(rig, 0, j);
  const m = rayMatrix(rig, j, start, z0);
  if (!m || !(Math.abs(m[1]) > 0)) return null;
  const [a, b] = m;
  const sdJ = rig.lens.surfaces[j].semiDiameter;
  const tauMax = (Math.hypot(rig.sensor.width, rig.sensor.height) / 2 + Math.abs(a) * sdJ) / Math.abs(b);
  const [z, sd] = diskPlane(rig, tauMax, j);
  return traceTable(rig, j, start, z, sd, tauMax, a, b);
}

// The irradiance on lens surface j over that on the first surface for a source on the axis: (h0 / hj)^2 for a parallel ray entering at height h0 = DISK_MAP_HEIGHT times the first semi diameter; null when it misses.
function innerIrradiance(rig, j) {
  const lens = rig.lens;
  const n = mediumIndices(lens, AUTO_FOCUS_LAMBDA_NM);
  const h0 = DISK_MAP_HEIGHT * lens.surfaces[0].semiDiameter;
  let pos = [h0, 0, lens.surfaces[0].vertexZ - 1];
  let d = [0, 0, 1];
  for (let k = 0; k <= j; k++) {
    const s = lens.surfaces[k];
    const t = intersectSurface(s, pos, d, true);
    if (!(t >= 0)) return null;
    pos = [pos[0] + t * d[0], pos[1] + t * d[1], pos[2] + t * d[2]];
    if (k === j) break;
    if (s.type === 'stop' && n[k] === n[k + 1]) continue;
    const o = refract(d, surfaceNormal(s, pos), n[k], n[k + 1]);
    if (!o) return null;
    const l = Math.hypot(o[0], o[1], o[2]);
    d = [o[0] / l, o[1] / l, o[2] / l];
  }
  return Math.abs(pos[0]) > 0 ? (h0 / pos[0]) ** 2 : null;
}

// The dust on the inner surface (contamination.inner): {list, depth}, the specks with diffuse light as the disk pass draws them (table 1) at height plane z - sag in front of their table's plane, with weights area times diffuse times innerIrradiance, and the optical depth of every speck over the square [-sd, sd]^2 they are placed on; null when the dust is off or the surface carries none.
export function innerParticles(rig) {
  const inner = rig.contamination.inner;
  if (!inner || !inner.dust.enabled) return null;
  const j = inner.surface;
  if (j >= rig.lens.surfaces.length || innerStart(rig, j) === null) return null;
  const d = inner.dust;
  const sd = rig.lens.surfaces[j].semiDiameter;
  const [z] = diskPlane(rig, 0, j);
  const gain = innerIrradiance(rig, j);
  if (gain === null) return null;
  const rand = mulberry32(d.seed);
  const square = 4 * sd * sd;
  const list = [];
  let covered = 0;
  for (const size of dustSizes(d.level, d.minSizeUm, square, rand)) {
    const x = sd * (2 * rand() - 1);
    const y = sd * (2 * rand() - 1);
    const radius = size / 2000;
    const area = Math.PI * radius * radius;
    covered += area;
    if (d.diffuse > 0) list.push({ x, y, drop: 0, dust: area * d.diffuse * gain, radius, h: z - sagAt(rig, x, y, j), cls: 0, table: 1 });
  }
  return { list, depth: covered / square };
}

// The field nodes of a table per channel.
export function fieldNodes(table) {
  return table.data.length / (table.nodes * table.nodes * 4 * Math.max(1, table.channels || 1));
}

// The table's (u, v, margin) at front element point (px, py) in the frame where the field points along +x, at layer `layer` (channel times the field nodes plus the field node), bilinear in the point as the sampler of fsDisks reads it.
export function diskTablePoint(table, px, py, layer) {
  const k = table.nodes;
  const fx = Math.min(k - 1, Math.max(0, (px / table.sd + 1) * 0.5 * k - 0.5));
  const fy = Math.min(k - 1, Math.max(0, (py / table.sd + 1) * 0.5 * k - 0.5));
  const x0 = Math.min(k - 2, Math.floor(fx));
  const y0 = Math.min(k - 2, Math.floor(fy));
  const ax = fx - x0;
  const ay = fy - y0;
  const d = table.data;
  const o00 = ((layer * k + y0) * k + x0) * 4;
  const o01 = o00 + k * 4;
  const out = [0, 0, 0];
  for (let c = 0; c < 3; c++) out[c] = (d[o00 + c] * (1 - ax) + d[o00 + 4 + c] * ax) * (1 - ay) + (d[o01 + c] * (1 - ax) + d[o01 + 4 + c] * ax) * ay;
  return out;
}

// The lower field node about field tangent t and the weight of the upper one: [i0, w].
function fieldNode(table, t) {
  const nf = fieldNodes(table);
  const ft = Math.min(nf - 1, Math.max(0, (t / table.tauMax) * (nf - 1)));
  const i0 = Math.min(nf - 2, Math.floor(ft));
  return [i0, ft - i0];
}

// The table's (u, v, margin) of channel c (green by default) at front element point (px, py) in the frame where the field points along +x, at the two field nodes about field tangent t, bilinear in the point, as the sampler of fsDisks reads it.
export function diskTableAt(table, px, py, t, c = 1) {
  const i0 = Math.min(c, (table.channels || 1) - 1) * fieldNodes(table) + fieldNode(table, t)[0];
  return [diskTablePoint(table, px, py, i0), diskTablePoint(table, px, py, i0 + 1)];
}

// Cone classes of the disk pass: the front element's drops and the pane's.
export const DISK_CONE_CLASSES = 2;

// The particles of one surface for the disk pass, {x, y, drop, dust, radius, h, cls, count}: point, radius, and height h in front of the table's plane in mm, the weights, and the cone class; the `kept` of largest weight one by one, and the others gathered per cell of a DISK_CELLS grid over [-extent, extent]^2 at their weighted centroid with the weighted mean of h, the weighted root mean square of their radii, and in count the number gathered (1 when absent).
// Every particle of `all` carries the same cone class; particles without weight are left out.
export function diskParticles(all, extent, kept = DISK_KEPT) {
  const list = all.filter((p) => p.drop + p.dust > 0).sort((a, b) => b.drop + b.dust - (a.drop + a.dust));
  if (list.length <= kept) return list;
  const cls = list[0].cls || 0;
  const table = list[0].table || 0;
  const rest = list.splice(kept);
  const g = DISK_CELLS;
  const cells = Array.from({ length: g * g }, () => [0, 0, 0, 0, 0, 0, 0, 0]);
  for (const p of rest) {
    const cx = Math.min(g - 1, Math.max(0, Math.floor((p.x / extent + 1) * 0.5 * g)));
    const cy = Math.min(g - 1, Math.max(0, Math.floor((p.y / extent + 1) * 0.5 * g)));
    const c = cells[cy * g + cx];
    const w = p.drop + p.dust;
    c[0] += w * p.x;
    c[1] += w * p.y;
    c[2] += w;
    c[3] += p.drop;
    c[4] += p.dust;
    c[5] += w * p.radius * p.radius;
    c[6] += w * (p.h || 0);
    c[7] += 1;
  }
  for (const c of cells) if (c[2] > 0) list.push({ x: c[0] / c[2], y: c[1] / c[2], drop: c[3], dust: c[4], radius: Math.sqrt(c[5] / c[2]), h: c[6] / c[2], cls, table, count: c[7] });
  return list;
}

// The particles of the pane in front of the lens (contamination.pane) of a normalized rig with focal length efl: {drops, dust, extent, depth}.
// Drops over a disc of radius extent until they cover `coverage` of it (at most MAX_DROPS, radii log uniform), dust over the square [-extent, extent]^2 at its cleanliness level (dustSizes), every one at height distanceMm + the table plane's z in front of that plane (diskPlane), in cone class 1; specks without diffuse light are left out of dust.
// extent is the table grid's half width plus that height times the largest field tangent, beyond which no ray of a particle reaches the grid; depth is the particles' summed area over the area they are placed on.
export function paneParticles(rig, efl) {
  const p = rig.contamination.pane;
  const tauMax = Math.hypot(rig.sensor.width, rig.sensor.height) / 2 / efl;
  const [z, half] = diskPlane(rig, tauMax);
  const h = (p ? p.distanceMm : 0) + z;
  const extent = half + h * tauMax;
  const out = { drops: [], dust: [], extent, depth: 0 };
  if (!p) return out;
  const w = p.drops;
  if (w.enabled && w.coverage > 0) {
    const rand = mulberry32(w.seed);
    const target = w.coverage * Math.PI * extent * extent;
    const ratio = w.radiusMaxMm / w.radiusMinMm;
    let covered = 0;
    while (covered < target && out.drops.length < MAX_DROPS) {
      const radius = w.radiusMinMm * ratio ** rand();
      const rr = extent * Math.sqrt(rand());
      const ang = 2 * Math.PI * rand();
      const area = Math.PI * radius * radius;
      out.drops.push({ x: rr * Math.cos(ang), y: rr * Math.sin(ang), drop: area, dust: 0, radius, h, cls: 1 });
      covered += area;
    }
    out.depth += covered / (Math.PI * extent * extent);
  }
  const d = p.dust;
  if (d.enabled) {
    const rand = mulberry32(d.seed);
    const square = 4 * extent * extent;
    let covered = 0;
    for (const size of dustSizes(d.level, d.minSizeUm, square, rand)) {
      const x = extent * (2 * rand() - 1);
      const y = extent * (2 * rand() - 1);
      const radius = size / 2000;
      const area = Math.PI * radius * radius;
      covered += area;
      if (d.diffuse > 0) out.dust.push({ x, y, drop: 0, dust: area * d.diffuse, radius, h, cls: 1 });
    }
    out.depth += covered / square;
  }
  return out;
}

// The sum over sources {x, y, edge, color} of their drop cones at sensor point (x, y) mm, each at the deviation atan(|x - center| / efl) with its edge blurred over its edge width.
export function dropsLightAt(cone, sources, efl, x, y) {
  const out = [0, 0, 0];
  for (const s of sources) {
    const a = coneEdgeAt(cone, Math.atan(Math.hypot(x - s.x, y - s.y) / efl), s.edge / efl);
    for (let c = 0; c < 3; c++) out[c] += s.color[c] * a;
  }
  return out;
}

// The gradient over stop UV of the iris pass value edge - rho at stop point (u, v) and the curvature taken for the edge: [du, dv, curvature].
// On a blade of the polygon edge the gradient of p - rho is minus the blade's normal over cos(rel), with p = scale cos(pi / blades) / cos(rel) and rel the angle from the blade's middle; the edge with roundness k, r = (1 - k) p + k scale, mixes it with minus the radial direction, the gradient of the round part.
// Taken at every point from the blade the point's angle falls on, it equals the gradient on the edge and stays bounded inside, where the gradient of the polar form grows without limit toward the center.
// For a round iris and where the stop rim bounds the edge it is minus the radial direction.
// The edge is taken as the arc about the stop center through it, of curvature 1 / r: exact for a round iris, and for a polygon it keeps the area a particle as large as the opening sees, where the nearest blade alone would not.
export function irisEdgeNormal(iris, scale, u, v) {
  const rho = Math.hypot(u, v);
  const phi = Math.atan2(v, u);
  const kappa = 1 / Math.min(1, irisEdgeRadius(iris, scale, phi));
  if (rho <= 1e-9) return [0, 0, kappa];
  const radial = [-u / rho, -v / rho];
  if (iris.blades < 3 || irisEdgeRadius(iris, scale, phi) >= 1) return [radial[0], radial[1], kappa];
  const n = iris.blades;
  const sector = (2 * Math.PI) / n;
  const a = phi - iris.rotation;
  const rel = a - sector * Math.floor(a / sector) - 0.5 * sector;
  const mid = phi - rel;
  const round = Math.min(1, Math.max(0, iris.roundness));
  const blade = [-Math.cos(mid) / Math.cos(rel), -Math.sin(mid) / Math.cos(rel)];
  return [(1 - round) * blade[0] + round * radial[0], (1 - round) * blade[1] + round * radial[1], kappa];
}

// The share of a uniform disc of radius 1 on the inside of a line at signed distance x from its center.
export function discShare(x) {
  if (x >= 1) return 1;
  if (x <= -1) return 0;
  return 0.5 + (Math.asin(x) + x * Math.sqrt(1 - x * x)) / Math.PI;
}

// Edges whose radius of curvature exceeds the particle's radius by this factor are taken as straight across it.
export const STRAIGHT_EDGE = 50;

// The share of a disc of radius b inside a circle of radius bigR whose center lies at distance d from the disc's center: the area of the two circles' lens over the disc's area.
export function circleShare(bigR, b, d) {
  if (d >= bigR + b) return 0;
  if (d <= Math.abs(bigR - b)) return bigR >= b ? 1 : (bigR * bigR) / (b * b);
  const ca = Math.min(1, Math.max(-1, (d * d + bigR * bigR - b * b) / (2 * d * bigR)));
  const cb = Math.min(1, Math.max(-1, (d * d + b * b - bigR * bigR) / (2 * d * b)));
  const k = Math.max(0, (-d + bigR + b) * (d + bigR - b) * (d - bigR + b) * (d + bigR + b));
  return Math.min(1, Math.max(0, (bigR * bigR * Math.acos(ca) + b * b * Math.acos(cb) - 0.5 * Math.sqrt(k)) / (Math.PI * b * b)));
}

// The pass of an edge for a particle disc of radius `radius` mm.
// `value` is the signed distance to the edge (inside when positive) in the edge's own units, `grad` its change per mm over the element, `kappa` the edge's curvature in those units, and `w` the change of the value across one pixel.
// The pixel's box is folded into the disc as one disc of the same second moment; the edge is a circle of radius 1 / (kappa grad) mm about the particle, so the pass is the share of the disc inside it.
export function edgePass(value, grad, kappa, radius, w) {
  if (!(grad > 0)) {
    const r = w / Math.sqrt(3);
    if (r > 0) return discShare(value / r);
    return value >= 0 ? 1 : 0;
  }
  const d = value / grad;
  const wp = w / grad;
  const b = Math.sqrt(radius * radius + (wp * wp) / 3);
  if (!(b > 0)) return d >= 0 ? 1 : 0;
  const bigR = kappa > 0 ? 1 / (kappa * grad) : Infinity;
  if (b * STRAIGHT_EDGE < bigR) return discShare(d / b);
  return circleShare(bigR, b, bigR - d);
}

// Angle in radians of the ray from the stop's center with which diskStop measures the B element.
export const DISK_STOP_ANGLE = 1e-4;

// The semi diameter of a normalized rig's stop and the B element of the paraxial ray matrix from the stop to the sensor, in mm: the height on the sensor per radian of a ray leaving the stop's center, traced at a small angle through the surfaces after the stop at the auto focus wavelength.
// [0, 0] without a stop or when the ray does not reach the sensor.
export function diskStop(rig) {
  const lens = rig.lens;
  const k0 = lens.surfaces.findIndex((x) => x.type === 'stop');
  if (k0 < 0) return [0, 0];
  const n = mediumIndices(lens, AUTO_FOCUS_LAMBDA_NM);
  let pos = [0, 0, lens.surfaces[k0].vertexZ];
  const l0 = Math.hypot(DISK_STOP_ANGLE, 1);
  let d = [DISK_STOP_ANGLE / l0, 0, 1 / l0];
  for (let k = k0 + 1; k < lens.surfaces.length; k++) {
    const s = lens.surfaces[k];
    const t = intersectSurface(s, pos, d, true);
    if (!(t >= 0)) return [0, 0];
    pos = [pos[0] + t * d[0], pos[1] + t * d[1], pos[2] + t * d[2]];
    const o = refract(d, surfaceNormal(s, pos), n[k], n[k + 1]);
    if (!o) return [0, 0];
    const l = Math.hypot(o[0], o[1], o[2]);
    d = [o[0] / l, o[1] / l, o[2] / l];
  }
  if (!(d[2] > 0)) return [0, 0];
  const x = pos[0] + ((rig.sensor.z - pos[2]) / d[2]) * d[0];
  return [lens.surfaces[k0].semiDiameter, Math.abs(x / DISK_STOP_ANGLE)];
}

// The width across the iris edge, in stop UV, of the diffraction at the edge.
// The light of a particle leaves the lens nearly parallel, so the iris casts its shadow on the sensor in the near field: a knife edge lit by a wave that the optics after the stop carry to the sensor with magnification M rises over about sqrt(M lambda B) mm there, B the element of the ray matrix from the stop to the sensor (Born and Wolf, section 8.7, for free space B is the distance; Collins 1970, J. Opt. Soc. Am. 60, 1168, through a paraxial system).
// M is the change of sensor position per mm over the stop, pixel / (ws stop), with ws the change of stop UV across one pixel, so the width in stop UV is sqrt(lambda B ws / (pixel stop)).
export function irisDiffraction(stop, lambdaNm, ws, pixelMm) {
  if (!(stop && stop[0] > 0 && stop[1] > 0 && ws > 0 && pixelMm > 0)) return 0;
  return Math.sqrt((lambdaNm * 1e-6 * stop[1] * ws) / (pixelMm * stop[0]));
}

// Wavelengths taken across a channel's band for the speckle of a speck's diffuse light.
export const SPECKLE_BAND_SAMPLES = 4;

// A 32 bit hash of a 32 bit integer (the PCG output function of O'Neill 2014, "PCG: a family of simple fast space-efficient statistically good algorithms for random number generation", as a hash).
export function pcgHash(v) {
  const s = (Math.imul(v >>> 0, 747796405) + 2891336453) >>> 0;
  const w = Math.imul(((s >>> ((s >>> 28) + 4)) ^ s) >>> 0, 277803737) >>> 0;
  return ((w >>> 22) ^ w) >>> 0;
}

// The complex amplitude [re, im] of lattice node (ix, iy) of the speckle field of seed `seed`: circular Gaussian with mean square 1, from two hashes of the node.
export function speckleNode(ix, iy, seed) {
  const h1 = pcgHash(((ix | 0) + pcgHash(((iy | 0) + pcgHash(seed >>> 0)) >>> 0)) >>> 0);
  const h2 = pcgHash(h1);
  const mag = Math.sqrt(-Math.log(((h1 >>> 8) + 0.5) / 16777216));
  const phase = (2 * Math.PI * (h2 >>> 8)) / 16777216;
  return [mag * Math.cos(phase), mag * Math.sin(phase)];
}

// The intensity at (kx, ky), in grains, of the speckle field of seed `seed`, with mean 1 and the negative exponential statistics of fully developed speckle (Goodman 1976, "Some fundamental properties of speckle", J. Opt. Soc. Am. 66, 1145).
// The amplitude is linear between the four lattice nodes about the point, and the intensity is its square over the sum of the squared weights, which keeps the mean at 1 between the nodes.
export function speckleAt(kx, ky, seed) {
  const ix = Math.floor(kx);
  const iy = Math.floor(ky);
  const fx = kx - ix;
  const fy = ky - iy;
  const s = pcgHash(seed >>> 0);
  let re = 0;
  let im = 0;
  let norm = 0;
  // The four nodes as speckleNode gives them, without its array.
  for (let k = 0; k < 4; k++) {
    const w = (k & 1 ? fx : 1 - fx) * (k >> 1 ? fy : 1 - fy);
    const h1 = pcgHash((((ix + (k & 1)) | 0) + pcgHash((((iy + (k >> 1)) | 0) + s) >>> 0)) >>> 0);
    const h2 = pcgHash(h1);
    const mag = w * Math.sqrt(-Math.log(((h1 >>> 8) + 0.5) / 16777216));
    const phase = (2 * Math.PI * (h2 >>> 8)) / 16777216;
    re += mag * Math.cos(phase);
    im += mag * Math.sin(phase);
    norm += w * w;
  }
  return (re * re + im * im) / norm;
}

// The speckle of a speck's diffuse light in channel ch, less its mean: contrast (mean over the band of speckleAt - 1).
// A speck of radius `radius` mm lit by a point source sends on a speckle field whose grain is lambda / (2 radius) radians (Goodman 1976), taken to scale with the wavelength about the source's direction as the far field of a thin screen does.
// (qx, qy) is the direction tangent from the source's image to the pixel, w the angular width of the box the source and the pixel blur the field over, `lambdas` the channels' wavelengths in nm.
// The lattice cell is the grain joined with w, sqrt(grain^2 + w^2), and the contrast is grain over cell at the channel's wavelength, the contrast of that many independent grains summed.
// The band of a channel is the spacing of the channels' wavelengths, sampled at SPECKLE_BAND_SAMPLES wavelengths, so the grains draw out along the direction from the source as they leave it.
export function speckleTerm(radius, seed, qx, qy, w, lambdas, ch) {
  if (!(radius > 0)) return 0;
  const band = Math.abs(lambdas[0] - lambdas[lambdas.length - 1]) / Math.max(1, lambdas.length - 1);
  const n = SPECKLE_BAND_SAMPLES;
  let sum = 0;
  for (let j = 0; j < n; j++) {
    const lambda = lambdas[ch] + band * ((j + 0.5) / n - 0.5);
    const cell = Math.sqrt(((lambda * 1e-6) / (2 * radius)) ** 2 + w * w);
    sum += speckleAt(qx / cell, qy / cell, seed);
  }
  const grain = (lambdas[ch] * 1e-6) / (2 * radius);
  return (grain / Math.sqrt(grain * grain + w * w)) * (sum / n - 1);
}

// The summed weights per color channel of the particles whose rays toward sensor point (x, y) pass the iris and every rim, as fsDisks computes them: {drops: [r, g, b] per cone class, dust: [r, g, b], inner: [r, g, b] of the inner surface's dust with its angular factor, dustSpeckle and innerSpeckle: [r, g, b] of the dust weights times the speckle of every point source's light (speckleTerm times the source's color, summed)}.
// f.sources lists the sources {x, y, edge, color} and f.points how many of them, first in the list, are point sources whose light carries speckle (all of them when absent); without sources or wavelengths the speckle is left out.
// frame: {tables (or table), particles, iris, scale, efl, pixelMm, stop, lambdas} (stop and lambdas of diskStop and diskWavelengths, for the iris edge's diffraction; without them it is left out); each particle takes the direction tangent tau = (x - a P) / b of its table toward the pixel (x / efl on the front table), is turned into the frame where tau points along +x and moved by h (|tau|, 0) to where its ray crosses the table's plane, its stop UV read from each channel's table and turned back.
// A particle is a disc of its radius on the element, and its pass is the share of the disc whose rays pass: the iris edge and the rim margin, each taken as a circle of its curvature across the disc, cut the disc (edgePass).
// The disc's extent across an edge comes from the change of stop UV and margin over the element (one table cell toward the center, on the green channel, linear between the two field nodes about the pixel), and the pixel's own extent from their change across one pixel along the field (the two field nodes about the pixel); the iris edge adds its diffraction (irisDiffraction).
export function diskGlowAt(f, x, y) {
  const tables = f.tables || [f.table];
  const out = { drops: Array.from({ length: DISK_CONE_CLASSES }, () => [0, 0, 0]), dust: [0, 0, 0], inner: [0, 0, 0], dustSpeckle: [0, 0, 0], innerSpeckle: [0, 0, 0] };
  const points = f.sources && f.lambdas ? Math.min(f.sources.length, f.points === undefined ? f.sources.length : f.points) : 0;
  // For the skip below: the iris's largest edge radius and the largest length of its pass value's gradient over stop UV (1 / cos(pi / blades) on a blade).
  const edgeMax = Math.min(1, f.scale);
  const gradMax = f.iris.blades >= 3 ? 1 / Math.cos(Math.PI / f.iris.blades) : 1;
  for (let index = 0; index < f.particles.length; index++) {
    const p = f.particles[index];
    const tb = tables[Math.min(tables.length - 1, p.table || 0)];
    const ta = tb.a || 0;
    const tbb = tb.b === undefined ? f.efl : tb.b;
    // The direction tangent from the particle toward the pixel, (x - a P) / b, and the frame where it points along +x.
    const tx = (x - ta * p.x) / tbb;
    const ty = (y - ta * p.y) / tbb;
    const t = Math.sqrt(tx * tx + ty * ty);
    const c = t > 0 ? tx / t : 1;
    const s = t > 0 ? ty / t : 0;
    const nf = fieldNodes(tb);
    const channels = Math.max(1, tb.channels || 1);
    const [i0, w] = fieldNode(tb, t);
    const perPixel = f.pixelMm / (Math.abs(tbb) * (tb.tauMax / (nf - 1)));
    const h = (2 * tb.sd) / tb.nodes;
    const green = Math.floor(channels / 2) * nf + i0;
    // The particle's point turned into that frame, moved to where its ray crosses the table's plane.
    const px = c * p.x + s * p.y + (p.h || 0) * t;
    const py = -s * p.x + c * p.y;
    const cls = Math.min(DISK_CONE_CLASSES - 1, p.cls || 0);
    // The change of (u, v, margin) per mm over the element, in the turned frame.
    const hx = px > 0 ? -h : h;
    const hy = py > 0 ? -h : h;
    // The green channel's table, linear between the two field nodes about the pixel, so the change is continuous across the field.
    const greenAt = (x, y) => {
      const a = diskTablePoint(tb, x, y, green);
      const b = diskTablePoint(tb, x, y, green + 1);
      return [a[0] * (1 - w) + b[0] * w, a[1] * (1 - w) + b[1] * w, a[2] * (1 - w) + b[2] * w];
    };
    const g0 = greenAt(px, py);
    const gx = greenAt(px + hx, py);
    const gy = greenAt(px, py + hy);
    const dux = (gx[0] - g0[0]) / hx;
    const dvx = (gx[1] - g0[1]) / hx;
    const dmx = (gx[2] - g0[2]) / hx;
    const duy = (gy[0] - g0[0]) / hy;
    const dvy = (gy[1] - g0[1]) / hy;
    const dmy = (gy[2] - g0[2]) / hy;
    const gm = Math.sqrt(dmx * dmx + dmy * dmy);
    const jn = Math.sqrt(dux * dux + dvx * dvx + duy * duy + dvy * dvy);
    // The inner surface's dust carries its own Lambertian lobe and the solid angle per mm^2 of its direction, (1 + t^2)^-2 / (pi b^2).
    const lobe = p.table ? 1 / (Math.PI * tbb * tbb * (1 + t * t) ** 2) : 1;
    for (let ch = 0; ch < 3; ch++) {
      const layer = Math.min(ch, channels - 1) * nf + i0;
      const a = diskTablePoint(tb, px, py, layer);
      const b = diskTablePoint(tb, px, py, layer + 1);
      const ur = a[0] * (1 - w) + b[0] * w;
      const vr = a[1] * (1 - w) + b[1] * w;
      const u = c * ur - s * vr;
      const v = s * ur + c * vr;
      const rho = Math.sqrt(u * u + v * v);
      // The pixel's extent across the iris edge and the edge's diffraction, joined as independent widths.
      const du = b[0] - a[0];
      const dv = b[1] - a[1];
      const ws = Math.sqrt(du * du + dv * dv) * perPixel;
      const wd = f.lambdas ? irisDiffraction(f.stop, f.lambdas[ch], ws, f.pixelMm) : 0;
      const width = Math.sqrt(ws * ws + wd * wd);
      // edgePass is 0 at a pass value of -(radius grad + width / sqrt(3)) or less, so a stop point beyond that bound from the largest edge passes nothing and is skipped.
      if (rho - edgeMax > p.radius * gradMax * jn + width / Math.sqrt(3) + 1e-9) continue;
      const m = a[2] * (1 - w) + b[2] * w;
      const wm = Math.abs(b[2] - a[2]) * perPixel;
      // The rim is the circle of margin 0 about margin 1, of radius 1 in margin units.
      const pm = edgePass(m, gm, 1, p.radius, wm);
      if (pm <= 0) continue;
      // The gradient of edge - rho over stop UV, and its change over the element; the edge radius is 1 over the curvature irisEdgeNormal takes.
      const [su, sv, kappa] = irisEdgeNormal(f.iris, f.scale, u, v);
      const edge = 1 / kappa;
      const dsx = su * (c * dux - s * dvx) + sv * (s * dux + c * dvx);
      const dsy = su * (c * duy - s * dvy) + sv * (s * duy + c * dvy);
      const pi = edgePass(edge - rho, Math.sqrt(dsx * dsx + dsy * dsy), kappa, p.radius, width);
      // The speckle of the dust's light: every point source's color times its speckle at the direction tangent from its image to the pixel, (x - center) / b; a cell of gathered specks, whose speckle averages out, carries none.
      let speckle = 0;
      if (p.dust > 0 && pm * pi > 0 && !(p.count > 1)) {
        for (let k = 0; k < points; k++) {
          const src = f.sources[k];
          speckle += src.color[ch] * speckleTerm(p.radius, index, (x - src.x) / tbb, (y - src.y) / tbb, src.edge / Math.abs(tbb), f.lambdas, ch);
        }
      }
      if (p.table) {
        out.inner[ch] += pm * pi * p.dust * lobe;
        out.innerSpeckle[ch] += pm * pi * p.dust * lobe * speckle;
      } else {
        out.drops[cls][ch] += pm * pi * p.drop;
        out.dust[ch] += pm * pi * p.dust;
        out.dustSpeckle[ch] += pm * pi * p.dust * speckle;
      }
    }
  }
  return out;
}

// The disks' value at sensor point (x, y) mm from a disk section (diskSection), channel by channel: the drop weights of each cone class take the light of the sources' cones of that class there, the dust weights the summed irradiance in the Lambertian lobe cos(theta) / pi with the point sources' speckle added, and both the solid angle cos^3(theta) / efl^2 of the pixel's direction per mm^2.
export function diskValueAt(section, iris, x, y) {
  const f = { tables: section.tables || [section.table], particles: section.particles, iris, scale: section.irisScale, efl: section.efl, pixelMm: section.pixelMm, stop: section.stop, lambdas: section.lambdas, sources: section.sources, points: section.points };
  const g = diskGlowAt(f, x, y);
  const cosT = Math.cos(Math.atan(Math.hypot(x, y) / section.efl));
  const omega = (cosT * cosT * cosT) / (section.efl * section.efl);
  const drops = [0, 0, 0];
  section.cones.forEach((cone, k) => {
    if (!cone) return;
    const light = dropsLightAt(cone, section.sources, section.efl, x, y);
    for (let c = 0; c < 3; c++) drops[c] += g.drops[k][c] * light[c];
  });
  return [0, 1, 2].map((c) => omega * (drops[c] + ((g.dust[c] * section.dust[c] + g.dustSpeckle[c]) * cosT) / Math.PI) + g.inner[c] * section.dust[c] + g.innerSpeckle[c]);
}

// The index of the medium before the rear element's last face: the last lens surface, the plates of sensor.stack left out.
function rearGlassIndex(rig) {
  for (let k = rig.lens.surfaces.length - 1; k >= 0; k--) if (rig.lens.surfaces[k].plate === undefined) return k;
  return 0;
}

// The disk tables of a model, or null when no element and no pane has drops or diffuse dust: {table, particles, cones: [front, rear, pane]}.
// The particle weights of each kind are scaled down so that those inside the axial iris cover no more than the part of the beam the screen takes for that kind (coveredSplit), which counts overlapping particles once.
export function keptDisks(rig, model, fractions) {
  const c = rig.contamination;
  const n = mediumIndices(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  const glass = [n[1], n[rearGlassIndex(rig)]];
  const has = (e, drop) => {
    for (let i = 0; i < model.discCount; i++) if (model.discElement[i] === e && model.discDrop[i] === drop) return true;
    return false;
  };
  const els = [c.front, c.rear];
  const geo = model.geometry;
  const pane = paneParticles(rig, geo.efl);
  const cones = [
    has(0, 1) ? dropCone(els[0].drops.contactAngle, glass[0], false) : null,
    has(1, 1) ? dropCone(els[1].drops.contactAngle, glass[1], true) : null,
    pane.drops.length ? dropCone(c.pane.drops.contactAngle, c.pane.index, false) : null,
  ];
  const diffuse = [0, 1].map((e) => (els[e].dust.enabled && has(e, 0) ? els[e].dust.diffuse : 0));
  const front = cones[0] !== null || diffuse[0] > 0;
  const panes = pane.drops.length > 0 || pane.dust.length > 0;
  let inner = innerParticles(rig);
  if (inner && !inner.list.length) inner = null;
  const innerTab = inner ? innerTable(rig, c.inner.surface) : null;
  if (!innerTab) inner = null;
  if (!front && !panes && !inner && !cones[1] && !(diffuse[1] > 0)) return null;
  let table = null;
  let particles = [];
  if (front || panes || inner) {
    table = diskTable(rig, geo.efl);
    const sh = fractions.shares;
    if (front) {
      const R = geo.front.pupilRadiusMm;
      const sd = rig.lens.surfaces[0].semiDiameter;
      const inside = [0, 0];
      const raw = [];
      for (let i = 0; i < model.discCount; i++) {
        if (model.discElement[i] !== 0) continue;
        const o = i * 4;
        const [u, v, r] = [model.discs[o], model.discs[o + 1], model.discs[o + 2]];
        const drop = model.discDrop[i] !== 0;
        if (insideIris(rig.iris, geo.irisScale, u, v)) inside[drop ? 0 : 1] += Math.PI * r * r;
        const area = Math.PI * model.discMm[i] * model.discMm[i];
        const x = u * R;
        const y = v * R;
        // A particle wholly off the first surface's clear aperture sends no ray into the lens; the table's margin cuts the others.
        if (Math.hypot(x, y) > sd + model.discMm[i]) continue;
        raw.push({ x, y, drop: drop ? area : 0, dust: drop ? 0 : area * diffuse[0], radius: model.discMm[i], h: table.z - sagAt(rig, x, y), cls: 0 });
      }
      const k = [coveredSplit(sh, 0)[0], coveredSplit(sh, 0)[1]].map((cov, j) => (inside[j] > 0 ? Math.min(1, (cov * fractions.irisAreaUv) / inside[j]) : 1));
      for (const p of raw) {
        p.drop *= k[0];
        p.dust *= k[1];
      }
      particles = diskParticles(raw, sd, DISK_KEPT);
    }
    if (panes) {
      // The disk section's irradiance carries the pane's open fraction and the specular share of the screen other than the front dust; the pane's particles see the source before the pane and send their light through the whole screen.
      const w = dustOpen(sh, 0) ** 2 / Math.exp(-(sh.pane || 0));
      const scaled = (list) => list.map((p) => ({ ...p, drop: p.drop * w, dust: p.dust * w }));
      // Every drop on the pane draws its own disk; the specks beyond the DISK_KEPT largest are gathered.
      particles = particles.concat(diskParticles(scaled(pane.drops), pane.extent, MAX_DROPS), diskParticles(scaled(pane.dust), pane.extent, DISK_KEPT));
    }
    if (inner) {
      // The inner surface's dust sees the source after the front dust and the pane, and sends its light through the screen behind it.
      const w = dustOpen(sh, 0) ** 2 / Math.exp(-(sh.inner || 0));
      particles = particles.concat(diskParticles(inner.list.map((p) => ({ ...p, dust: p.dust * w })), rig.lens.surfaces[c.inner.surface].semiDiameter, DISK_KEPT));
    }
  }
  return { table, inner: innerTab, particles, cones };
}

// The kernel rows of the rear element's drop cone and dust veil on the sensor at the rear distance D, per unit of energy and mm^2: [cone or null, veil or null].
// A ray turned by delta at the rear element lands D tan(delta) from the source's image, so a lobe f(delta) per steradian lands as f(delta) cos^3(delta) / D^2 per mm^2; the veil is the Lambertian lobe cos(delta) / pi.
export function rearRows(rig, model, kernel, kept) {
  const D = model.geometry.rear.distanceMm;
  const { r } = haloTexels(kernel);
  const row = (f) => {
    const out = new Float32Array(kernel.count * 4);
    r.forEach((ri, i) => {
      const delta = Math.atan(ri / D);
      const c = Math.cos(delta);
      const v = (f(delta) * c * c * c) / (D * D);
      out.set([v, v, v], i * 4);
    });
    return out;
  };
  const cone = kept && kept.cones[1] ? row((delta) => coneAt(kept.cones[1], delta)) : null;
  const dust = rig.contamination.rear.dust;
  let specks = false;
  for (let i = 0; i < model.discCount; i++) if (model.discElement[i] === 1 && model.discDrop[i] === 0) specks = true;
  const veil = dust.enabled && dust.diffuse > 0 && specks ? row((delta) => Math.cos(delta) / Math.PI) : null;
  return [cone, veil];
}

// The disk section of the front element and the pane for a layer of cols by rows pixels, or null without drops or diffuse dust there: {efl, irisScale, pixelMm, table, particles, cones (per class), sources, dust, stop, lambdas}.
// Each source's irradiance on the front element is its entering energy (emitterEnergy at its layer color) over the open area of the entrance pupil, times contamination.gain, the throughput of the axial direct path, the glare's share, and the specular share of the components off the front element's discs.
// The JavaScript reference takes every source as traced; the engine's plate light (PLATE_LIGHT_COLS) is not drawn here.
export function diskSection(rig, model, emitters, lambdas, cols, rows, fractions, kept) {
  if (!kept || !kept.table || !kept.particles.length) return null;
  const geo = model.geometry;
  const efl = geo.efl;
  const sh = fractions.shares;
  const R = geo.front.pupilRadiusMm;
  const open = fractions.irisAreaUv * R * R;
  if (!(open > 0)) return null;
  const axial = deliveredShare(rig, { dir: [0, 0, -1] }, new Map());
  const own = dustOpen(sh, 0) ** 2;
  const k = (contaminationGain(rig) * (1 - glareShare(rig)) * (own > 0 ? specularShare(model, sh) / own : 0) * axial) / open;
  const pixelMm = Math.sqrt((rig.sensor.width / cols) * (rig.sensor.height / rows));
  const sigmaPx = 0.5 * pixelMm;
  // The cone of each class: the front element's drops and the pane's.
  const cones = [kept.cones[0], kept.cones[2]];
  const cone = cones[0] || cones[1];
  const sources = [];
  const dust = [0, 0, 0];
  for (const em of emitters) {
    const e = emitterEnergy(rig, em, efl, emitterLayerColor(em, lambdas));
    if (!e) continue;
    const color = e.map((v) => v * k);
    for (let c = 0; c < 3; c++) dust[c] += color[c];
    const hit = chiefRayImage(rig, em, AUTO_FOCUS_LAMBDA_NM);
    const l = Math.hypot(em.dir[0], em.dir[1], em.dir[2]);
    const d = em.dir.map((v) => v / l);
    const x = hit && Number.isFinite(hit.x) && Number.isFinite(hit.y) ? hit.x : (efl * d[0]) / d[2];
    const y = hit && Number.isFinite(hit.x) && Number.isFinite(hit.y) ? hit.y : (efl * d[1]) / d[2];
    sources.push({ x, y, edge: Math.sqrt(12) * Math.hypot(sigmaPx, sourceSigma(em, efl)), color });
  }
  const diffuse = kept.particles.some((p) => p.dust > 0);
  if (!(cone && sources.length) && !(diffuse && dust.some((v) => v > 0))) return null;
  return { efl, irisScale: geo.irisScale, pixelMm, table: kept.table, tables: kept.inner ? [kept.table, kept.inner] : [kept.table], particles: kept.particles, cones, sources, points: sources.length, dust, stop: diskStop(rig), lambdas: diskWavelengths(rig) };
}
