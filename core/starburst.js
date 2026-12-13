// Starburst: the Fraunhofer diffraction pattern of the iris, after Hullin et al. 2011, section 6.
// Pure module, no DOM, no fetch.
//
// Diffraction model.
// In the Fraunhofer approximation the far field of an aperture is the 2D Fourier transform of its transmission, and the recorded intensity is its squared magnitude (Goodman, Introduction to Fourier Optics, 3rd ed., section 4.3).
// A lens focused at infinity maps the far field angle to the sensor, so a pupil spatial frequency k (cycles per mm) lands at sensor offset lambda * efl * k.
// The pattern therefore grows in proportion to wavelength, which gives the colored fringes along the rays.
// The iris is rasterized from rig.iris with the same polygon, rotation, roundness, and edge antialiasing as kernels/iris.wgsl.
// The raster spans twice the iris diameter, the zero padding at which the sampled power spectrum does not alias (the autocorrelation of the aperture fits in the grid).
// One FFT gives the pattern at the shortest wavelength; longer wavelengths are the same pattern stretched by lambda / lambdaRef, with the intensity divided by the square of that factor so every wavelength carries the same energy.
// Lens contamination multiplies the raster by its specular screen (applyStarburstScreen in core/contamination.js), whose phase is taken at the shortest wavelength.
// The per wavelength patterns are summed with the CIE 1931 weights from core/color.js, so a flat spectrum of 1.0 gives the same pattern energy, 1, in each channel.
//
// Radial falloff.
// The ideal pattern of a sharp polygon decays along the rays as 1 / r^2 and is cut off at the texture edge.
// The texture is multiplied by (1 - rho^2)^falloff, with rho the distance from the center over the half width of the texture.
// This gives the pattern compact support, so its integral is finite and the billboard has no visible edge, and the rays fade out before the edge as they do in photographs.
// Recorded rays fade sooner than the ideal law because of the source's angular size, sensor blur, and blade edge roughness.
// With falloff 0 the pattern is cut at the inscribed circle; with falloff of 2 or more it reaches zero there with zero slope.

import { normalizeRig, AUTO_FOCUS_LAMBDA_NM } from './rig.js';
import { paraxialTrace } from './sensor.js';
import { spectralRGBWeights } from './color.js';
import { spectrumUnitPower } from './spectra.js';
import { traceRay, propagateToZ, mediumIndices, encounterSequence } from './trace.js';
import { FIELD_STEP_DEG, fieldContext, fieldOfDirection, probeFieldGeometry, fitField } from './cutoff.js';
import { cachedModel, applyStarburstScreen, scatterFractions } from './contamination.js';

// Default texture size in texels per side.
export const STARBURST_SIZE = 512;

// Ratio of the raster width to the iris diameter.
export const STARBURST_PADDING = 2;

// In place radix 2 FFT of a complex sequence stored as separate real and imaginary arrays.
// The length must be a power of two.
// Sign convention: X[k] = sum over n of x[n] exp(-2 pi i k n / N), with no normalization.
export function fft(re, im) {
  const n = re.length;
  if (n !== im.length || n < 1 || (n & (n - 1)) !== 0) throw new Error('fft: length must be a power of two');
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1;
    for (; j & bit; bit >>= 1) j ^= bit;
    j ^= bit;
    if (i < j) {
      let t = re[i]; re[i] = re[j]; re[j] = t;
      t = im[i]; im[i] = im[j]; im[j] = t;
    }
  }
  for (let len = 2; len <= n; len <<= 1) {
    const half = len >> 1;
    const ang = (-2 * Math.PI) / len;
    const wr = Math.cos(ang);
    const wi = Math.sin(ang);
    for (let start = 0; start < n; start += len) {
      let cr = 1;
      let ci = 0;
      for (let k = 0; k < half; k++) {
        const a = start + k;
        const b = a + half;
        const tr = re[b] * cr - im[b] * ci;
        const ti = re[b] * ci + im[b] * cr;
        re[b] = re[a] - tr;
        im[b] = im[a] - ti;
        re[a] += tr;
        im[a] += ti;
        const nr = cr * wr - ci * wi;
        ci = cr * wi + ci * wr;
        cr = nr;
      }
    }
  }
}

// In place 2D FFT of an n by n complex array stored row major, rows first and then columns.
export function fft2d(re, im, n) {
  const rr = new Float64Array(n);
  const ri = new Float64Array(n);
  for (let y = 0; y < n; y++) {
    const o = y * n;
    for (let x = 0; x < n; x++) {
      rr[x] = re[o + x];
      ri[x] = im[o + x];
    }
    fft(rr, ri);
    for (let x = 0; x < n; x++) {
      re[o + x] = rr[x];
      im[o + x] = ri[x];
    }
  }
  for (let x = 0; x < n; x++) {
    for (let y = 0; y < n; y++) {
      rr[y] = re[y * n + x];
      ri[y] = im[y * n + x];
    }
    fft(rr, ri);
    for (let y = 0; y < n; y++) {
      re[y * n + x] = rr[y];
      im[y * n + x] = ri[y];
    }
  }
}

// Radius of the iris edge at polar angle phi in stop UV units; mirrors irisEdgeRadius in kernels/iris.wgsl.
export function irisEdgeRadius(iris, scale, phi) {
  if (iris.blades < 3) return scale;
  const n = iris.blades;
  const sector = (2 * Math.PI) / n;
  const a = phi - iris.rotation;
  const rel = a - sector * Math.floor(a / sector) - 0.5 * sector;
  const polygon = (scale * Math.cos(Math.PI / n)) / Math.cos(rel);
  const k = Math.min(1, Math.max(0, iris.roundness));
  return polygon + (scale - polygon) * k;
}

// Rasterizes the iris mask over stop UV [-halfWidth, halfWidth] on both axes into a size by size Float64Array, row major.
// Texel x grows with u and texel y grows with -v, as in kernels/iris.wgsl.
// The edge is antialiased over one texel, and the stop rim at radius 1 also bounds the mask, as in kernels/iris.wgsl.
export function rasterIris(iris, scale, size, halfWidth) {
  const out = new Float64Array(size * size);
  const texel = (2 * halfWidth) / size;
  for (let y = 0; y < size; y++) {
    const v = halfWidth - (y + 0.5) * texel;
    for (let x = 0; x < size; x++) {
      const u = (x + 0.5) * texel - halfWidth;
      const r = Math.hypot(u, v);
      const phi = Math.atan2(v, u);
      const opening = Math.min(1, Math.max(0, (irisEdgeRadius(iris, scale, phi) - r) / texel + 0.5));
      const rim = Math.min(1, Math.max(0, (1 - r) / texel + 0.5));
      out[y * size + x] = Math.min(opening, rim);
    }
  }
  return out;
}

// Returns the iris radius in stop UV units: the wide open f-number over iris.fNumber, at most 1.
// This is the irisScale expression of docs/schema/iris.md, evaluated at the auto focus wavelength.
export function irisScaleOf(rig) {
  // An iris mechanism's scale for the rig's f-number, written by normalization (lens.irisScale, docs/schema/iris.md), takes the place of the rule.
  if (rig.lens.irisScale > 0) return Math.min(1, rig.lens.irisScale);
  // A lens that focuses by its groups keeps the wide open f-number of its prescription without travel (lens.focus.openFNumber, docs/schema/motion.md).
  const held = rig.lens.focus && rig.lens.focus.openFNumber;
  if (held > 0) return Math.min(1, held / rig.iris.fNumber);
  const para = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  const openF = Math.abs(para.efl) / (2 * para.entrancePupilRadius);
  return Math.min(1, openF / rig.iris.fNumber);
}

// Returns the sensor distance in mm between neighboring texels of a texture from starburstTexture, before starburst.size is applied.
// The raster spans STARBURST_PADDING iris diameters at the entrance pupil, L mm, so one frequency bin is 1 / L cycles per mm and lands lambdaRef * efl / L from its neighbor.
// The far field of the pupil lands at eflX times the angle across and efl times the angle down, so on an anamorphic lens one texel is starburstAnamorphicRatio(rig) times this across.
export function starburstTexelMm(rig, lambdaRefNm) {
  const r = rig.lens && rig.lens.surfaces && rig.lens.surfaces[0] && rig.lens.surfaces[0].vertexZ !== undefined ? rig : normalizeRig(rig);
  const para = paraxialTrace(r.lens, AUTO_FOCUS_LAMBDA_NM);
  const irisRadiusMm = irisScaleOf(r) * para.entrancePupilRadius;
  const span = STARBURST_PADDING * 2 * irisRadiusMm;
  return (lambdaRefNm * 1e-6 * Math.abs(para.efl)) / span;
}

// Returns |eflX / efl| at the auto focus wavelength: the factor the starburst's sensor pitch across is of its pitch down, 1 for a lens without anamorphic power.
export function starburstAnamorphicRatio(rig) {
  const r = rig.lens && rig.lens.surfaces && rig.lens.surfaces[0] && rig.lens.surfaces[0].vertexZ !== undefined ? rig : normalizeRig(rig);
  const para = paraxialTrace(r.lens, AUTO_FOCUS_LAMBDA_NM);
  const m = Math.abs(para.eflX / para.efl);
  return Number.isFinite(m) && m > 0 ? m : 1;
}

// Power spectrum of the iris mask with the zero frequency moved to texel (size / 2, size / 2).
// Texel x grows with the u frequency and texel y grows with minus the v frequency.
// Normalized so the texels sum to 1.
// With lens contamination (core/contamination.js) the mask is multiplied by the specular screen at lambdaNm before the FFT (applyStarburstScreen), and the texels sum to the energy of that screen over the energy of the clean pupil (Parseval).
// `mask`, when given, replaces the iris raster: the iris cut to the vignetted pupil of a field bucket (starburstCutMask), at the same size and half width.
function irisPowerSpectrum(rig, scale, size, lambdaNm, mask = null) {
  const iris = rig.iris;
  const halfWidth = STARBURST_PADDING * scale;
  const re = mask ? Float64Array.from(mask) : rasterIris(iris, scale, size, halfWidth);
  const im = new Float64Array(size * size);
  const model = rig.contamination ? cachedModel(rig) : null;
  let clean = 0;
  if (model) {
    for (let i = 0; i < re.length; i++) clean += re[i] * re[i];
    applyStarburstScreen(model, scatterFractions(rig, model, []).shares, re, im, size, halfWidth, lambdaNm);
  }
  fft2d(re, im, size);
  const out = new Float64Array(size * size);
  const h = size >> 1;
  let sum = 0;
  for (let y = 0; y < size; y++) {
    // FFT row y holds the frequency along the raster's y axis, which already points along -v.
    const sy = (y + h) % size;
    for (let x = 0; x < size; x++) {
      const sx = (x + h) % size;
      const i = y * size + x;
      const p = re[i] * re[i] + im[i] * im[i];
      out[sy * size + sx] = p;
      sum += p;
    }
  }
  const norm = model ? clean * size * size : sum;
  if (norm > 0) for (let i = 0; i < out.length; i++) out[i] /= norm;
  return out;
}

// Bilinear sample of a size by size array at texel coordinates (x, y), zero outside.
function bilinear(a, size, x, y) {
  const x0 = Math.floor(x);
  const y0 = Math.floor(y);
  const fx = x - x0;
  const fy = y - y0;
  let s = 0;
  for (let j = 0; j < 2; j++) {
    const yy = y0 + j;
    if (yy < 0 || yy >= size) continue;
    const wy = j ? fy : 1 - fy;
    for (let i = 0; i < 2; i++) {
      const xx = x0 + i;
      if (xx < 0 || xx >= size) continue;
      s += (i ? fx : 1 - fx) * wy * a[yy * size + xx];
    }
  }
  return s;
}

// Returns the RGB starburst texture of a rig for a list of wavelengths in nm.
// Result: {size, data, center, lambdaRefNm, falloff}.
// `data` is a Float32Array of size * size * 3 linear Rec. 709 values, row major, texel x along +u and texel y along -v.
// Each value is the fraction of the emitter's energy that lands in that texel, so before the falloff each channel sums to about 1 for a flat spectrum.
// `center` is the texel index of the zero frequency on both axes, size / 2.
// `lambdaRefNm` is the shortest wavelength, at which one texel is starburstTexelMm(rig, lambdaRefNm) on the sensor.
// Most sub steps a wavelength band of the starburst is averaged over (starburstTexture).
export const STARBURST_BAND_STEPS = 32;

// Returns [low, high] in nanometers of the band each wavelength sample stands for: edges at the midpoints between neighboring samples in wavelength order, and the outer edges half the neighboring spacing beyond the outer samples; a single sample has the band [lambda, lambda].
export function starburstBands(wavelengths) {
  const order = wavelengths.map((l, i) => i).sort((p, q) => wavelengths[p] - wavelengths[q]);
  const out = new Array(wavelengths.length);
  for (let r = 0; r < order.length; r++) {
    const l = wavelengths[order[r]];
    const prev = r > 0 ? wavelengths[order[r - 1]] : null;
    const next = r < order.length - 1 ? wavelengths[order[r + 1]] : null;
    const lo = prev !== null ? (prev + l) / 2 : next !== null ? l - (next - l) / 2 : l;
    const hi = next !== null ? (l + next) / 2 : prev !== null ? l + (l - prev) / 2 : l;
    out[order[r]] = [lo, hi];
  }
  return out;
}

// `mask` (optional) is the iris cut to a vignetted pupil (starburstCutMask), at `size`; the pattern is then that of the cut pupil, its texels again summing to 1 for a flat spectrum.
// `spectrum` (optional) names a lamp spectrum of core/spectra.js: each wavelength's pattern is then weighted by spectrumUnitPower times its CIE weights, so the channels sum to the color the lamp traces to at luminance 1 instead of to 1; the smooth spectrum (the default) keeps the flat spectrum weights.
// The energy of the reference pattern `base` that a stretch by m about the center keeps inside the texture: the texels whose distance from the center times m is at most size / 2 - 0.5 on both axes.
export function stretchedEnergy(base, size, m) {
  const h = size >> 1;
  const reach = (h - 0.5) / m;
  let sum = 0;
  for (let y = 0; y < size; y++) {
    if (Math.abs(y - h) > reach) continue;
    for (let x = 0; x < size; x++) if (Math.abs(x - h) <= reach) sum += base[y * size + x];
  }
  return sum;
}

export function starburstTexture(rig, wavelengths, size = STARBURST_SIZE, mask = null, spectrum = null) {
  if (!Number.isInteger(size) || size < 4 || (size & (size - 1)) !== 0) throw new Error('starburstTexture: size must be a power of two >= 4');
  if (!Array.isArray(wavelengths) || wavelengths.length === 0) throw new Error('starburstTexture: no wavelengths');
  const r = rig.lens && rig.lens.surfaces && rig.lens.surfaces[0] && rig.lens.surfaces[0].vertexZ !== undefined ? rig : normalizeRig(rig);
  const scale = irisScaleOf(r);
  const falloff = r.starburst && Number.isFinite(r.starburst.falloff) ? r.starburst.falloff : 2;
  const lambdaRef = Math.min(...wavelengths);
  if (mask && mask.length !== size * size) throw new Error('starburstTexture: the mask does not match the texture size');
  const base = irisPowerSpectrum(r, scale, size, lambdaRef, mask);
  const unit = spectrumUnitPower(spectrum, wavelengths);
  const weights = spectralRGBWeights(wavelengths).map((c, w) => (unit ? c.map((v) => v * unit[w]) : c));
  const h = size >> 1;
  const data = new Float32Array(size * size * 3);
  for (let w = 0; w < wavelengths.length; w++) {
    if (unit && !(unit[w] > 0)) continue;
    // The sample stands for a band of the spectrum (starburstBands), and its pattern is the mean of the reference pattern stretched by m = lambda / lambdaRef about the center over sub steps across the band, so the fringes along the rays blur as they do in light of a continuous spectrum.
    const [lo, hi] = starburstBands(wavelengths)[w];
    const steps = Math.min(STARBURST_BAND_STEPS, Math.max(1, Math.ceil(((hi - lo) / lambdaRef) * h / 2)));
    const [wr, wg, wb] = weights[w];
    const step = new Float64Array(size * size);
    for (let j = 0; j < steps; j++) {
      const m = (lo + ((j + 0.5) * (hi - lo)) / steps) / lambdaRef;
      const inv = 1 / m;
      const k = (inv * inv) / steps;
      let sum = 0;
      for (let y = 0; y < size; y++) {
        const sy = h + (y - h) * inv;
        for (let x = 0; x < size; x++) {
          const p = k * (m === 1 ? base[y * size + x] : bilinear(base, size, h + (x - h) * inv, sy));
          step[y * size + x] = p;
          sum += p;
        }
      }
      // A stretched pattern keeps the energy of the reference texels it maps inside the texture, which bilinear resampling of a sharp core does not hold exactly (stretchedEnergy).
      const renorm = m === 1 || !(sum > 0) ? 1 : stretchedEnergy(base, size, m) / steps / sum;
      for (let i = 0; i < step.length; i++) {
        const p = step[i] * renorm;
        if (p === 0) continue;
        const o = i * 3;
        data[o] += wr * p;
        data[o + 1] += wg * p;
        data[o + 2] += wb * p;
      }
    }
  }
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const rho2 = ((x - h) * (x - h) + (y - h) * (y - h)) / (h * h);
      const f = rho2 >= 1 ? 0 : (falloff === 0 ? 1 : Math.pow(1 - rho2, falloff));
      const o = (y * size + x) * 3;
      data[o] *= f;
      data[o + 1] *= f;
      data[o + 2] *= f;
    }
  }
  return { size, data, center: h, lambdaRefNm: lambdaRef, falloff };
}

function normalize3(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return l > 0 ? [v[0] / l, v[1] / l, v[2] / l] : [0, 0, -1];
}

// Start grid chiefRayImage tries when the ray through the paraxial entrance pupil center is vignetted: CHIEF_START_ANGLES points on circles of CHIEF_START_RADII times the entrance pupil radius.
export const CHIEF_START_RADII = [0.25, 0.5, 1, 2, 4];
export const CHIEF_START_ANGLES = 8;

// Number of times chiefRayImage halves a Newton step that loses the ray.
export const CHIEF_STEP_HALVINGS = 6;

// Samples per side of the square grid over the first surface's clear aperture whose traced image centroid chiefRayImage returns when no chief ray reaches the sensor.
export const CHIEF_GRID_SAMPLES = 32;

// Largest emitter distance used; larger values are a parallel bundle, as in the renderer.
const MAX_DISTANCE_MM = 1e30;

// Samples per side of the square grid over the entrance pupil plane on which directShareAt counts the light the direct path delivers (DIRECT_SHARE_GRID in engine/lensed-pack optics.rs).
export const DIRECT_SHARE_GRID = 48;

// Half width of that grid in iris radii on the entrance pupil plane.
export const DIRECT_SHARE_REACH = 2;

// Points of the line across the entrance pupil plane on which directCenter looks for the chief ray, and its regula falsi steps (DIRECT_CENTER_SCAN and DIRECT_CENTER_STEPS in engine/lensed-pack optics.rs).
export const DIRECT_CENTER_SCAN = 129;
export const DIRECT_CENTER_STEPS = 8;

// The x on the entrance pupil plane at which the chief ray of a parallel beam along `toward` (tilted along +x) crosses it, the ray through the stop's center, 0 on the axis.
// Rays are traced at DIRECT_CENTER_SCAN points across twice the largest semi diameter on each side; the stop crossing's u changes sign across the chief ray, and of the pairs of neighbors that bracket it the one nearest the paraxial center is refined by DIRECT_CENTER_STEPS regula falsi steps.
// Without a bracket it is the point of the smallest |u|, and 0 when no ray reaches the stop.
function directCenter(lens, toward, ez, startZ, options) {
  if (toward[0] === 0) return 0;
  const reach = 2 * lens.surfaces.reduce((m, s) => Math.max(m, s.semiDiameter), 0);
  const back = (startZ - ez) / toward[2];
  const stopU = (q) => {
    const r = traceRay(lens, [q + toward[0] * back, 0, startZ], toward, AUTO_FOCUS_LAMBDA_NM, null, options);
    return r.stopUV ? r.stopUV[0] : NaN;
  };
  const n = DIRECT_CENTER_SCAN;
  const qs = [];
  const us = [];
  for (let k = 0; k < n; k++) {
    qs.push(-reach + (2 * reach * k) / (n - 1));
    us.push(stopU(qs[k]));
  }
  let pick = -1;
  for (let k = 0; k + 1 < n; k++) {
    if (!(Number.isFinite(us[k]) && Number.isFinite(us[k + 1])) || (us[k] > 0) === (us[k + 1] > 0)) continue;
    if (pick < 0 || Math.abs(qs[k] + qs[k + 1]) < Math.abs(qs[pick] + qs[pick + 1])) pick = k;
  }
  if (pick < 0) {
    let best = -1;
    for (let k = 0; k < n; k++) if (Number.isFinite(us[k]) && (best < 0 || Math.abs(us[k]) < Math.abs(us[best]))) best = k;
    return best < 0 ? 0 : qs[best];
  }
  let [a, fa, b, fb] = [qs[pick], us[pick], qs[pick + 1], us[pick + 1]];
  for (let s = 0; s < DIRECT_CENTER_STEPS && fb !== fa; s++) {
    const c = a - (fa * (b - a)) / (fb - fa);
    const fc = stopU(c);
    if (!Number.isFinite(fc)) break;
    if (fc === 0) return c;
    if ((fc > 0) === (fa > 0)) [a, fa] = [c, fc];
    else [b, fb] = [c, fc];
  }
  return fb !== fa ? a - (fa * (b - a)) / (fb - fa) : a;
}

// The sum over a square grid of entrance pupil plane points about the chief ray's crossing (directCenter) of the throughput of the direct path rays from field angle theta (tilted along +x) that pass the iris opening and every rim, with throughput 1 when `fresnel` is false.
function directFlux(rig, theta, fresnel) {
  const lens = rig.lens;
  const para = paraxialTrace(lens, AUTO_FOCUS_LAMBDA_NM);
  const scale = irisScaleOf(rig);
  const toward = [Math.sin(theta), 0, Math.cos(theta)];
  const ez = para.entrancePupilZ;
  const startZ = -2 * lens.surfaces[0].semiDiameter;
  const options = { media: mediumIndices(lens, AUTO_FOCUS_LAMBDA_NM), sequence: encounterSequence(lens, null), geometryOnly: !fresnel };
  const n = DIRECT_SHARE_GRID;
  const half = DIRECT_SHARE_REACH * scale * para.entrancePupilRadius;
  const center = directCenter(lens, toward, ez, startZ, { ...options, geometryOnly: true });
  let sum = 0;
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      const qx = center - half + ((i + 0.5) * 2 * half) / n;
      const qy = -half + ((j + 0.5) * 2 * half) / n;
      const back = (startZ - ez) / toward[2];
      const r = traceRay(lens, [qx + toward[0] * back, qy, startZ], toward, AUTO_FOCUS_LAMBDA_NM, null, options);
      if (!r.alive || !(r.throughput > 0) || !r.stopUV) continue;
      const [u, v] = r.stopUV;
      const rho = Math.hypot(u, v);
      if (rho <= 1 && rho <= irisEdgeRadius(rig.iris, scale, Math.atan2(v, u))) sum += fresnel ? r.throughput : 1;
    }
  }
  return sum;
}

// The share of an emitter's energy (core/glare.js emitterEnergy) its direct path delivers at field angle theta: the throughput weighted rays of a parallel beam that pass the iris and every rim, over the rays an axial beam passes without losses (axisFlux, directAxisFlux).
// The lens is taken as rotationally symmetric, as the field table takes it.
export function directShareAt(rig, theta, axisFlux) {
  if (!(axisFlux > 0)) return 0;
  return directFlux(rig, theta, true) / axisFlux;
}

// The axial count of directShareAt: the rays an axial beam passes, each with throughput 1.
export function directAxisFlux(rig) {
  return directFlux(rig, 0, false);
}

// The share of an emitter's energy its direct path delivers (directShareAt), linearly interpolated between the whole degree field angles around its own, with the shares kept in `delivered` by field bucket (-1 the axial count).
export function deliveredShare(rig, emitter, delivered) {
  const d = emitter.dir;
  const l = Math.hypot(d[0], d[1], d[2]);
  const f = l > 0 ? fieldOfDirection([d[0] / l, d[1] / l, d[2] / l]) : null;
  if (!f) return 0;
  if (!delivered.has(-1)) delivered.set(-1, directAxisFlux(rig));
  const axis = delivered.get(-1);
  let share = 0;
  for (const [k, w] of [[f.k, 1 - f.w], [f.k + 1, f.w]]) {
    if (!(w > 0)) continue;
    if (!delivered.has(k)) delivered.set(k, directShareAt(rig, Math.min((k * FIELD_STEP_DEG * Math.PI) / 180, 0.5 * Math.PI), axis));
    share += w * delivered.get(k);
  }
  return share;
}

// Traces the direct path chief ray of an emitter and returns its sensor hit {x, y, throughput}, or null when it does not reach the sensor.
// The chief ray is the ray from the emitter through the center of the stop.
// It is found by Newton iteration on its crossing q of the entrance pupil plane, starting at the paraxial entrance pupil center q = 0, until its stop UV is below 1e-6.
// The paraxial entrance pupil is that of the y z section; an anamorphic lens has its x z pupil elsewhere and pupil aberration moves both, so when the first ray is vignetted the start is the surviving ray of the CHIEF_START_RADII and CHIEF_START_ANGLES grid with the smallest stop UV.
// A Newton step that loses the ray is halved, up to CHIEF_STEP_HALVINGS times.
// Ray directions follow kernels/ghost_grid.wgsl: the emitter sits at dir times distanceMm from the first surface vertex.
export function chiefRayImage(rig, emitter, lambdaNm = AUTO_FOCUS_LAMBDA_NM) {
  const lens = rig.lens;
  const para = paraxialTrace(lens, AUTO_FOCUS_LAMBDA_NM);
  const dir = normalize3(emitter.dir);
  if (!(dir[2] < 0)) return null;
  const dist = Number.isFinite(emitter.distanceMm) && emitter.distanceMm > 0 ? Math.min(emitter.distanceMm, MAX_DISTANCE_MM) : MAX_DISTANCE_MM;
  const toward = [-dir[0], -dir[1], -dir[2]];
  const ez = para.entrancePupilZ;
  const startZ = -2 * lens.surfaces[0].semiDiameter;
  const shoot = (qx, qy) => {
    const d = normalize3([toward[0] + qx / dist, toward[1] + qy / dist, toward[2] + ez / dist]);
    const back = (startZ - ez) / d[2];
    const origin = [qx + d[0] * back, qy + d[1] * back, startZ];
    return traceRay(lens, origin, d, lambdaNm, null);
  };
  let q = [0, 0];
  const eps = 1e-4 * lens.surfaces[0].semiDiameter;
  let r = shoot(q[0], q[1]);
  if (!(r.alive && r.stopUV)) {
    let best = Infinity;
    for (const k of CHIEF_START_RADII) {
      for (let a = 0; a < CHIEF_START_ANGLES; a++) {
        const phi = (2 * Math.PI * a) / CHIEF_START_ANGLES;
        const qk = [k * para.entrancePupilRadius * Math.cos(phi), k * para.entrancePupilRadius * Math.sin(phi)];
        const rk = shoot(qk[0], qk[1]);
        if (!(rk.alive && rk.stopUV)) continue;
        const m = Math.hypot(rk.stopUV[0], rk.stopUV[1]);
        if (m < best) {
          best = m;
          q = qk;
          r = rk;
        }
      }
    }
  }
  for (let it = 0; it < 8 && r.alive && r.stopUV; it++) {
    const [u, v] = r.stopUV;
    if (Math.hypot(u, v) < 1e-6) break;
    const ru = shoot(q[0] + eps, q[1]);
    const rv = shoot(q[0], q[1] + eps);
    if (!ru.stopUV || !rv.stopUV) break;
    const a = (ru.stopUV[0] - u) / eps;
    const b = (rv.stopUV[0] - u) / eps;
    const c = (ru.stopUV[1] - v) / eps;
    const d = (rv.stopUV[1] - v) / eps;
    const det = a * d - b * c;
    if (!(Math.abs(det) > 0)) break;
    const step = [(d * u - b * v) / det, (-c * u + a * v) / det];
    let next = [q[0] - step[0], q[1] - step[1]];
    let rn = shoot(next[0], next[1]);
    for (let h = 0; h < CHIEF_STEP_HALVINGS && !(rn.alive && rn.stopUV); h++) {
      step[0] /= 2;
      step[1] /= 2;
      next = [q[0] - step[0], q[1] - step[1]];
      rn = shoot(next[0], next[1]);
    }
    if (!rn.alive || !rn.stopUV) break;
    q = next;
    r = rn;
  }
  const hit = r.alive ? propagateToZ(r.pos, r.dir, rig.sensor.z) : null;
  if (hit) return { x: hit[0], y: hit[1], throughput: r.throughput };
  // No chief ray reaches the sensor (on an anamorphic or near the frame corner the rims can cut the ray through the stop center while the rest of the beam passes), so the image center is the throughput weighted centroid of the rays that reach it, with their mean throughput; null when none does.
  // The rays cross a CHIEF_GRID_SAMPLES square grid over the first surface's clear aperture at its vertex plane, every ray that can enter the lens: on a wide anamorphic the beam of a corner source enters far from the paraxial entrance pupil, which lies elsewhere in the x z section and moves with the field.
  // The glare, starburst, and halation then sit on the light the direct path draws, not on the pinhole image, which distortion moves by tens of pixels.
  const n = CHIEF_GRID_SAMPLES;
  const front = lens.surfaces[0];
  const span = front.semiDiameter;
  // A ray toward the first surface point (fx, fy) crosses the entrance pupil plane at f + (toward.xy / toward.z) (ez - vertexZ), the q of shoot.
  const back = (ez - front.vertexZ) / toward[2];
  let sx = 0;
  let sy = 0;
  let st = 0;
  let count = 0;
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      const fx = -span + ((i + 0.5) * 2 * span) / n;
      const fy = -span + ((j + 0.5) * 2 * span) / n;
      if (fx * fx + fy * fy > span * span) continue;
      const rk = shoot(fx + toward[0] * back, fy + toward[1] * back);
      if (!rk.alive || !(rk.throughput > 0)) continue;
      const hk = propagateToZ(rk.pos, rk.dir, rig.sensor.z);
      if (!hk) continue;
      sx += hk[0] * rk.throughput;
      sy += hk[1] * rk.throughput;
      st += rk.throughput;
      count++;
    }
  }
  if (!(st > 0)) return null;
  return { x: sx / st, y: sy / st, throughput: st / count, centroid: true };
}

// The direction toward a source whose direct path image (chiefRayImage) lands at sensor point (x, y), by Newton iteration on the slopes from the pinhole guess (x / eflX, y / efl), so a source placed with the mouse lands under it through the lens's distortion and squeeze.
// Returns a unit direction toward the source (dir[2] < 0), or the pinhole direction when the iteration cannot reach the point.
export function imageDirection(rig, x, y) {
  const para = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  const efl = Math.abs(para.efl);
  const eflX = Math.abs(para.eflX);
  // Slopes s of the source direction (s, -1), normalized; the image of slope s lies near (-eflX s.x, -efl s.y) for an inverting lens.
  const toDir = (s) => normalize3([s[0], s[1], -1]);
  const imageOf = (s) => {
    const h = chiefRayImage(rig, { dir: toDir(s), distanceMm: rig.sources.assumedDistanceMm });
    return h ? [h.x, h.y] : null;
  };
  let s = [-x / eflX, -y / efl];
  let p = imageOf(s);
  if (!p) return toDir(s);
  const tol = 1e-4 * (rig.sensor.width / rig.sensor.cols);
  const h = 1e-5;
  for (let it = 0; it < 12; it++) {
    const rx = p[0] - x;
    const ry = p[1] - y;
    if (Math.hypot(rx, ry) < tol) break;
    const px = imageOf([s[0] + h, s[1]]);
    const py = imageOf([s[0], s[1] + h]);
    if (!px || !py) break;
    const a = (px[0] - p[0]) / h;
    const b = (py[0] - p[0]) / h;
    const c = (px[1] - p[1]) / h;
    const d = (py[1] - p[1]) / h;
    const det = a * d - b * c;
    if (!(Math.abs(det) > 0)) break;
    let step = [(d * rx - b * ry) / det, (-c * rx + a * ry) / det];
    let next = [s[0] - step[0], s[1] - step[1]];
    let pn = imageOf(next);
    for (let k = 0; k < 6 && !pn; k++) {
      step = [step[0] / 2, step[1] / 2];
      next = [s[0] - step[0], s[1] - step[1]];
      pn = imageOf(next);
    }
    if (!pn) break;
    s = next;
    p = pn;
  }
  return toDir(s);
}

// ---- Field dependent starburst (starburst.fieldDependent) ----
// Off axis the rims of the lens cut the pupil (the cat's eye of the field table probes, core/cutoff.js), and the far field of the cut pupil differs from the far field of the iris.
// The pattern at a field is the power spectrum of the iris raster times the coverage of the vignetted pupil in stop UV, built by starburstTexture with that mask.
// The coverage of radial bucket k (field angle k * FIELD_STEP_DEG, tilt along +x) is traced once (starburstCutGrid) and rasterized at any azimuth (starburstCutMask).
// The lens is taken as rotationally symmetric, as the field table takes it, so the coverage at azimuth phi is that of the +x tilt rotated by phi; the iris is not, so a pattern is kept per radial bucket and per azimuth bucket.
// The iris polygon is unchanged by a rotation of 2 pi / blades and by the mirror across a line through a vertex, and the coverage by the mirror across its tilt, so the azimuth relative to iris.rotation folds into [0, pi / blades] (starburstFieldFold); a round iris has one azimuth bucket.
// Radial bucket k has 1 + ceil(fold * k) azimuth buckets spread evenly over the fold, the ends included, so neighboring buckets lie at most FIELD_STEP_DEG apart on the sky (starburstAzimuthCount).
// An emitter draws the patterns of the two radial buckets around its field angle and, in each, the two azimuth buckets around its folded azimuth, blended bilinearly (starburstFieldPlace), each carrying its bucket's energy share, the cut pupil's area over the iris area (starburstCutMask).
// Lens contamination multiplies the cut mask as it multiplies the iris (irisPowerSpectrum); its screen is not symmetric, and the fold rotates and mirrors its diffraction with the pattern.

// Rays per side of the grid traced over the surviving region of a field bucket.
export const STARBURST_CUT_GRID = 360;

// Subsamples per texel side at which the traced grid is rasterized into the iris raster.
export const STARBURST_CUT_SUBSAMPLES = 4;

// Factor the stop's semi diameter is widened by in the trace of the coverage, so the iris raster alone bounds the pupil at the stop and an uncut pupil covers every texel of the iris.
export const STARBURST_CUT_STOP_WIDEN = 2;

// Returns the half sector the azimuth folds into: pi / blades for a polygon iris, 0 for a round one (fewer than 3 blades, or roundness 1).
export function starburstFieldFold(iris) {
  if (iris.blades < 3 || iris.roundness >= 1) return 0;
  return Math.PI / iris.blades;
}

// Returns the number of azimuth buckets of radial bucket k: 1 on axis and for a round iris, else 1 + ceil(fold * k).
export function starburstAzimuthCount(iris, k) {
  const fold = starburstFieldFold(iris);
  if (fold === 0 || k <= 0) return 1;
  return 1 + Math.ceil(fold * k);
}

// Returns the azimuth in radians at which azimuth bucket b of radial bucket k is built: iris.rotation plus b times the fold over the bucket count less 1.
export function starburstBucketAzimuth(iris, k, b) {
  const n = starburstAzimuthCount(iris, k);
  return iris.rotation + (n > 1 ? (b * starburstFieldFold(iris)) / (n - 1) : 0);
}

// Rotation by a as a row major 2 by 2 matrix [m00, m01, m10, m11].
function rotation2(a) {
  const c = Math.cos(a);
  const s = Math.sin(a);
  return [c, -s, s, c];
}

function mul2(p, q) {
  return [p[0] * q[0] + p[1] * q[2], p[0] * q[1] + p[1] * q[3], p[2] * q[0] + p[3] * q[2], p[2] * q[1] + p[3] * q[3]];
}

// Places an emitter's field dependent pattern for a unit direction toward it: returns null for a direction that cannot enter the lens, else {theta, phi, fold, psi, sectors, mirrored, transform, buckets}.
// phi is the azimuth of the field (the probe tilt rotated to the emitter), psi its folded azimuth relative to iris.rotation in [0, fold], sectors the whole sectors of 2 fold removed, and mirrored whether the fold mirrored it.
// buckets lists {k, b, weight}: the two radial buckets around the field angle, each with the two azimuth buckets around psi, weighted bilinearly in field angle and in azimuth; buckets of weight 0 are left out.
// The emitter's pattern is the sum over its buckets of weight times share times the bucket's pattern (pixel blending between neighboring buckets is within 0.6 percent total variation of the traced pattern, docs/schema/starburst.md).
// `transform` [t00, t01, t10, t11] maps a frequency of the emitter's pattern to the frequency of its buckets' patterns at which they are sampled, P(f) = P_b(T f): the fold's whole sector rotations and mirror for a polygon iris (the bucket patterns are built at iris.rotation + psi_b), and the rotation from the emitter's azimuth to iris.rotation for a round one.
// For a polygon iris the cut mask at phi equals the mask at iris.rotation + psi at T p for stop UV p, so its power spectrum is that one's at T f, since T is orthogonal: unmirrored T = R(-sectors sector), mirrored T = R(sector) S R(-sectors sector), with S the mirror across the line through the iris vertex at iris.rotation.
export function starburstFieldPlace(iris, dir) {
  const f = fieldOfDirection(dir);
  if (!f) return null;
  const phi = Math.atan2(f.axis[1], f.axis[0]);
  const fold = starburstFieldFold(iris);
  let psi = 0;
  let sectors = 0;
  let mirrored = false;
  let transform;
  if (fold > 0) {
    const sector = 2 * fold;
    const rel = phi - iris.rotation;
    sectors = Math.floor(rel / sector);
    const r = rel - sectors * sector;
    if (r <= fold) psi = r;
    else {
      psi = sector - r;
      mirrored = true;
    }
    if (!mirrored) transform = rotation2(-sectors * sector);
    else {
      const rho = iris.rotation;
      const mirror = [Math.cos(2 * rho), Math.sin(2 * rho), Math.sin(2 * rho), -Math.cos(2 * rho)];
      transform = mul2(mul2(rotation2(sector), mirror), rotation2(-sectors * sector));
    }
  } else {
    transform = rotation2(iris.rotation - phi);
  }
  const buckets = [];
  for (const [k, wk] of [[f.k, 1 - f.w], [f.k + 1, f.w]]) {
    if (!(wk > 0)) continue;
    const n = starburstAzimuthCount(iris, k);
    if (n === 1) {
      buckets.push({ k, b: 0, weight: wk });
      continue;
    }
    const t = (psi * (n - 1)) / fold;
    const b = Math.min(n - 1, Math.floor(t));
    const u = b === n - 1 ? 0 : t - b;
    if (1 - u > 0) buckets.push({ k, b, weight: wk * (1 - u) });
    if (u > 0) buckets.push({ k, b: b + 1, weight: wk * u });
  }
  return { theta: f.theta, phi, fold, psi, sectors, mirrored, transform, buckets };
}

// Traces the coverage of radial bucket k of a rig: {k, empty} and, when direct light survives, {n, u, v, alive}, an n by n grid of stop UV points (row major) and their alive flags.
// The direct path's probe (probeFieldGeometry) and its fit at the iris opening (fitField) bound the surviving region on the entrance plane; that region, grown by one more fine probe spacing, is traced on a STARBURST_CUT_GRID by STARBURST_CUT_GRID grid of cells with the stop widened by STARBURST_CUT_STOP_WIDEN, for a parallel bundle tilted along +x.
// A ray is alive when it passes every other rim and reaches the sensor plane; its stop UV is in units of the stop's own semi diameter.
export function starburstCutGrid(rig, k) {
  const r = rig.lens && rig.lens.surfaces && rig.lens.surfaces[0] && rig.lens.surfaces[0].vertexZ !== undefined ? rig : normalizeRig(rig);
  const ctx = fieldContext(r);
  const scale = irisScaleOf(r);
  const tan = Math.tan((k * FIELD_STEP_DEG * Math.PI) / 180);
  const probe = probeFieldGeometry(r.lens, null, ctx, tan);
  const fit = fitField(probe, scale, null);
  if (!fit) return { k, empty: true };
  const f = probe.fine;
  const r0 = fit.rLo - f.dr;
  const r1 = fit.rHi + f.dr;
  const t1 = fit.tHi + f.dt;
  const t0 = -t1;
  const widen = STARBURST_CUT_STOP_WIDEN;
  const lens = { ...r.lens, surfaces: r.lens.surfaces.map((s) => (s.type === 'stop' ? { ...s, semiDiameter: s.semiDiameter * widen } : s)) };
  const opts = { media: mediumIndices(lens, ctx.lambdaNm), sequence: encounterSequence(lens, null), geometryOnly: true };
  const back = ctx.startZ - ctx.entranceZ;
  const g = STARBURST_CUT_GRID;
  const n = g + 1;
  const u = new Float64Array(n * n);
  const v = new Float64Array(n * n);
  const alive = new Uint8Array(n * n);
  for (let j = 0; j < n; j++) {
    const y = t0 + ((t1 - t0) * j) / g;
    for (let i = 0; i < n; i++) {
      const x = r0 + ((r1 - r0) * i) / g;
      const res = traceRay(lens, [x + back * tan, y, ctx.startZ], [tan, 0, 1], ctx.lambdaNm, null, opts);
      if (!res.alive || !res.stopUV) continue;
      if (!propagateToZ(res.pos, res.dir, ctx.sensorZ)) continue;
      const q = j * n + i;
      alive[q] = 1;
      u[q] = res.stopUV[0] * widen;
      v[q] = res.stopUV[1] * widen;
    }
  }
  return { k, empty: false, n, u, v, alive };
}

// Rasterizes a coverage grid (starburstCutGrid) rotated to azimuth phi into the iris raster of a rig.
// Returns {mask, share, cut}: `mask` the size by size raster of rasterIris times the coverage (null when nothing is cut), `share` its sum over the iris raster's sum (the vignetted pupil area over the full pupil area), and `cut` false when the coverage is 1 on every texel the iris covers, where the pattern is the iris's own and the share is 1.
// Each grid quad whose four corners live is split into two triangles, rasterized at STARBURST_CUT_SUBSAMPLES by STARBURST_CUT_SUBSAMPLES subsamples per texel (a subsample is covered when its center lies inside or on a triangle), and a texel's coverage is its covered subsamples over their count.
export function starburstCutMask(rig, grid, phi, size = STARBURST_SIZE) {
  const r = rig.lens && rig.lens.surfaces && rig.lens.surfaces[0] && rig.lens.surfaces[0].vertexZ !== undefined ? rig : normalizeRig(rig);
  if (grid.empty) return { mask: null, share: 0, cut: true };
  const scale = irisScaleOf(r);
  const halfWidth = STARBURST_PADDING * scale;
  const iris = rasterIris(r.iris, scale, size, halfWidth);
  const texel = (2 * halfWidth) / size;
  const sub = STARBURST_CUT_SUBSAMPLES;
  const subN = size * sub;
  const covered = new Uint8Array(subN * subN);
  const n = grid.n;
  const c = Math.cos(phi);
  const s = Math.sin(phi);
  const px = new Float64Array(n * n);
  const py = new Float64Array(n * n);
  for (let q = 0; q < n * n; q++) {
    if (!grid.alive[q]) continue;
    const ur = c * grid.u[q] - s * grid.v[q];
    const vr = s * grid.u[q] + c * grid.v[q];
    px[q] = ((ur + halfWidth) / texel) * sub;
    py[q] = ((halfWidth - vr) / texel) * sub;
  }
  const tri = (a, b, d) => {
    const ax = px[a];
    const ay = py[a];
    const bx = px[b];
    const by = py[b];
    const cx = px[d];
    const cy = py[d];
    const x0 = Math.max(0, Math.floor(Math.min(ax, bx, cx)));
    const x1 = Math.min(subN - 1, Math.ceil(Math.max(ax, bx, cx)));
    const y0 = Math.max(0, Math.floor(Math.min(ay, by, cy)));
    const y1 = Math.min(subN - 1, Math.ceil(Math.max(ay, by, cy)));
    const det = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
    if (det === 0) return;
    for (let y = y0; y <= y1; y++) {
      const sy = y + 0.5;
      for (let x = x0; x <= x1; x++) {
        const sx = x + 0.5;
        const w1 = ((bx - sx) * (cy - sy) - (cx - sx) * (by - sy)) / det;
        const w2 = ((cx - sx) * (ay - sy) - (ax - sx) * (cy - sy)) / det;
        const w3 = 1 - w1 - w2;
        if (w1 >= 0 && w2 >= 0 && w3 >= 0) covered[y * subN + x] = 1;
      }
    }
  };
  for (let j = 0; j + 1 < n; j++) {
    for (let i = 0; i + 1 < n; i++) {
      const a = j * n + i;
      const b = a + 1;
      const e = a + n;
      const d = e + 1;
      if (!(grid.alive[a] && grid.alive[b] && grid.alive[e] && grid.alive[d])) continue;
      tri(a, b, d);
      tri(a, d, e);
    }
  }
  const mask = new Float64Array(size * size);
  let cut = false;
  let irisSum = 0;
  let maskSum = 0;
  const per = sub * sub;
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const t = y * size + x;
      const w = iris[t];
      irisSum += w;
      if (w === 0) continue;
      let count = 0;
      for (let b = 0; b < sub; b++) {
        const row = (y * sub + b) * subN + x * sub;
        for (let a = 0; a < sub; a++) count += covered[row + a];
      }
      if (count < per) cut = true;
      mask[t] = (w * count) / per;
      maskSum += mask[t];
    }
  }
  if (!cut) return { mask: null, share: 1, cut: false };
  return { mask, share: irisSum > 0 ? maskSum / irisSum : 0, cut: true };
}
