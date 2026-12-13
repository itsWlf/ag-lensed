// Veiling glare: a wide scattering point spread function per emitter plus a uniform veil.
// Pure module, no DOM, no fetch.
//
// Model.
// Light scattered by the glass bulk, surface micro roughness, coatings, dust, and polish marks, plus many weak reflections, forms a broad halo around every source and a veil over the frame.
// The halo is the power law profile PSF(theta) = 1 / (theta^2 + theta0^2)^(n / 2), with theta the angle from the source's image, theta0 = glare.thetaZero, and n = glare.exponent.
// This is the Moffat profile (Moffat 1969, "A theoretical investigation of focal stellar images in the photographic emulsion", Astronomy and Astrophysics 3, 455) with beta = n / 2.
// Power law wings with n between 2 and 3 from scattering by surface roughness and dust are reported for telescope PSFs by Racine 1996, "The telescope point spread function", PASP 108, 699.
// For camera lenses, Talvala, Adams, Horowitz, and Levoy 2007, "Veiling glare in high dynamic range imaging", ACM TOG 26(3), measure a glare spread function with the same wide tail and a near uniform veil.
// ISO 9358:1994 defines the veiling glare index as the fraction of light from a uniform field that reaches the image of a black spot, which is the quantity glare.veil and glare.fraction set together.
//
// Sensor mapping.
// A point at distance r mm from the emitter's image on the sensor sees the angle theta = atan(r / efl), with efl the paraxial focal length at 550 nm.
// The profile is evaluated per unit sensor area and normalized so that its integral over the disk of radius R is glare.fraction.
// R is the sensor diagonal, so the halo of any emitter in the frame reaches every pixel.
// The profile is multiplied by a raised cosine window over the outer GLARE_TAPER of R, so the halo has no visible edge; the normalization includes the window.
// With n <= 2 the integral over the whole plane diverges, so the bounded support is part of the model and not only a cutoff.
//
// Pixel filter.
// The core width efl * tan(theta0) can be smaller than one glare layer pixel.
// The kernel is therefore the profile convolved with a Gaussian of standard deviation half a layer pixel, so point samples at pixel centers sum to the integral of the profile.
// The convolution keeps the integral, so the kernel still integrates to glare.fraction.
//
// Energy.
// The renderer's pixel values integrate over the sensor to L * omega * T * cos(theta) * efl^2 for an emitter of radiance L and solid angle omega (host/web/gpu/renderer.js).
// The glare uses the same expression with T = 1: the scattered light is a fraction of the light entering the lens, whether or not the direct path reaches the sensor.
// An emitter with angular radius 0 gets the solid angle of one sensor pixel, as in renderer.js.
// The veil is glare.veil times the summed energy of all emitters, in or out of frame, spread evenly over the sensor area.
// glare.gain scales the halo and the veil.
// The primary image is not reduced by the scattered fraction.

import { AUTO_FOCUS_LAMBDA_NM } from './rig.js';
import { paraxialTrace } from './sensor.js';
import { chiefRayImage, deliveredShare } from './starburst.js';
import { imageScale } from './sources.js';
import { wavelengthSamples } from './color.js';
import { emitterLayerColor } from './spectra.js';

// Number of radial samples in the kernel texture.
export const GLARE_KERNEL_SIZE = 1024;

// Fraction of the support radius, at its outer end, over which the raised cosine window takes the profile to zero.
export const GLARE_TAPER = 0.25;

// Half width of the Gaussian pixel filter's integration window, in standard deviations.
const FILTER_REACH = 8;

// Simpson intervals for the normalization and for each convolution sample.
const NORM_STEPS = 8192;
const CONV_STEPS = 256;

// Returns the unnormalized glare profile 1 / (theta^2 + theta0^2)^(n / 2) for angles in radians.
export function glareProfile(theta, exponent, thetaZero) {
  return Math.pow(theta * theta + thetaZero * thetaZero, -0.5 * exponent);
}

// Raised cosine window over the outer GLARE_TAPER of the support radius R.
function taper(r, R) {
  if (r >= R) return 0;
  const start = (1 - GLARE_TAPER) * R;
  if (r <= start) return 1;
  return 0.5 * (1 + Math.cos((Math.PI * (r - start)) / (R - start)));
}

// Integral of f(r) over [a, b] with the substitution u = ln(1 + r / rs), which resolves features near r = 0 at the scale rs.
// Composite Simpson rule with `steps` intervals (made even).
function integrateLog(f, a, b, rs, steps) {
  if (!(b > a)) return 0;
  const n = steps + (steps % 2);
  const ua = Math.log1p(a / rs);
  const ub = Math.log1p(b / rs);
  const du = (ub - ua) / n;
  let sum = 0;
  for (let i = 0; i <= n; i++) {
    const u = ua + i * du;
    const r = rs * Math.expm1(u);
    const w = i === 0 || i === n ? 1 : (i % 2 ? 4 : 2);
    sum += w * f(r) * (r + rs);
  }
  return (sum * du) / 3;
}

// Exponentially scaled modified Bessel function of the first kind of order 0, exp(-x) I0(x) for x >= 0.
// Polynomial approximations 9.8.1 and 9.8.2 of Abramowitz and Stegun, Handbook of Mathematical Functions, relative error below 2e-7.
export function besselI0e(x) {
  if (x <= 3.75) {
    const t = (x / 3.75) * (x / 3.75);
    const i0 = 1 + t * (3.5156229 + t * (3.0899424 + t * (1.2067492 + t * (0.2659732 + t * (0.0360768 + t * 0.0045813)))));
    return i0 * Math.exp(-x);
  }
  const t = 3.75 / x;
  const p = 0.39894228 + t * (0.01328592 + t * (0.00225319 + t * (-0.00157565 + t * (0.00916281
    + t * (-0.02057706 + t * (0.02635537 + t * (-0.01647633 + t * 0.00392377)))))));
  return p / Math.sqrt(x);
}

// Glare geometry of a normalized rig for a layer of cols by rows pixels over the sensor.
// Returns {efl, radiusMm, sigmaMm, coreMm, thetaZero, exponent, fraction}: the support radius R (the sensor diagonal), the pixel filter width, and the core width efl * tan(theta0), all in mm on the sensor.
export function glareGeometry(rig, cols, rows) {
  const g = rig.glare;
  const efl = Math.abs(paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM).efl);
  const thetaZero = (g.thetaZero * Math.PI) / 180;
  const pixel = Math.sqrt((rig.sensor.width / cols) * (rig.sensor.height / rows));
  return {
    efl,
    radiusMm: Math.hypot(rig.sensor.width, rig.sensor.height),
    sigmaMm: 0.5 * pixel,
    coreMm: efl * Math.tan(thetaZero),
    thetaZero,
    exponent: g.exponent,
    fraction: g.fraction,
  };
}

// Returns the constant C for which C * glareProfile(atan(r / efl)) times the window integrates to 1 over the disk of radius R on the sensor.
// `geo` is the result of glareGeometry.
export function glareNormalization(geo) {
  const f = (r) => 2 * Math.PI * r * taper(r, geo.radiusMm) * glareProfile(Math.atan(r / geo.efl), geo.exponent, geo.thetaZero);
  const total = integrateLog(f, 0, geo.radiusMm, geo.coreMm, NORM_STEPS);
  return total > 0 ? 1 / total : 0;
}

// Returns the unfiltered glare density at distance r mm from the emitter's image, as a fraction of the emitter's energy per mm^2.
// `norm` is glareNormalization(geo).
export function glareDensity(r, geo, norm) {
  const w = taper(r, geo.radiusMm);
  if (w === 0) return 0;
  return geo.fraction * norm * w * glareProfile(Math.atan(r / geo.efl), geo.exponent, geo.thetaZero);
}

// Builds the radial kernel texture of a normalized rig for a glare layer of cols by rows pixels.
// Texel i holds the filtered density, a fraction of the emitter's energy per mm^2, at radius r_i = scaleMm * (exp(i * uMax / (count - 1)) - 1).
// The logarithmic spacing resolves the core at the pixel scale and the tail out to extentMm = R + FILTER_REACH * sigma.
// Result: {data: Float32Array, count, scaleMm, uMax, extentMm, radiusMm, sigmaMm, coreMm, efl, fraction}.
export function glareKernel(rig, cols, rows, count = GLARE_KERNEL_SIZE) {
  const geo = glareGeometry(rig, cols, rows);
  const norm = glareNormalization(geo);
  const sigma = geo.sigmaMm;
  const R = geo.radiusMm;
  const extent = R + FILTER_REACH * sigma;
  const scale = sigma;
  const uMax = Math.log1p(extent / scale);
  const rsConv = Math.min(geo.coreMm, sigma);
  const inv2s2 = 1 / (2 * sigma * sigma);
  const data = new Float32Array(count);
  for (let i = 0; i < count; i++) {
    const r = scale * Math.expm1((i * uMax) / (count - 1));
    // Radial form of the 2D Gaussian convolution: K_c(r) = integral of rho K(rho) / sigma^2 exp(-(r - rho)^2 / (2 sigma^2)) I0e(r rho / sigma^2) d rho.
    const f = (rho) => {
      const d = r - rho;
      return (rho * glareDensity(rho, geo, norm) * Math.exp(-d * d * inv2s2) * besselI0e((r * rho) / (sigma * sigma))) / (sigma * sigma);
    };
    const a = Math.max(0, r - FILTER_REACH * sigma);
    const b = Math.min(R, r + FILTER_REACH * sigma);
    data[i] = integrateLog(f, a, b, rsConv, CONV_STEPS);
  }
  return {
    data, count, scaleMm: scale, uMax, extentMm: extent, radiusMm: R, sigmaMm: sigma, coreMm: geo.coreMm, efl: geo.efl, fraction: geo.fraction,
  };
}

// Returns the kernel value at radius r mm by linear interpolation between texels, as kernels/glare.wgsl reads it.
export function glareKernelAt(kernel, r) {
  if (!(r < kernel.extentMm)) return 0;
  const t = (Math.log1p(r / kernel.scaleMm) / kernel.uMax) * (kernel.count - 1);
  const i = Math.min(kernel.count - 2, Math.floor(t));
  const f = t - i;
  return kernel.data[i] * (1 - f) + kernel.data[i + 1] * f;
}

// Returns the energy of the kernel inside radius r mm, as a fraction of the emitter's energy, integrated from the texture.
export function encircledEnergy(kernel, r) {
  const top = Math.min(r, kernel.extentMm);
  return integrateLog((x) => 2 * Math.PI * x * glareKernelAt(kernel, x), 0, top, kernel.scaleMm, 4 * kernel.count);
}

function normalize3(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return l > 0 ? [v[0] / l, v[1] / l, v[2] / l] : [0, 0, -1];
}

// Returns the per channel energy an emitter brings into the lens, L * omega * cos(theta) * efl^2, in the renderer's pixel value units times mm^2.
// `color` replaces the radiance L per channel (emitterLayerColor or emitterLayerScale of core/spectra.js for a lamp spectrum); it defaults to the radiance.
// Returns null for an emitter behind the lens or with zero radiance.
export function emitterEnergy(rig, emitter, efl, color = null) {
  const radiance = emitter.radiance || [0, 0, 0];
  if (radiance[0] === 0 && radiance[1] === 0 && radiance[2] === 0) return null;
  const L = color || radiance;
  const dir = normalize3(emitter.dir);
  if (!(dir[2] < 0)) return null;
  const s = rig.sensor;
  const pixelArea = (s.width / s.cols) * (s.height / s.rows);
  const a = emitter.angularRadius > 0 ? emitter.angularRadius : 0;
  const omega = a > 0 ? 2 * Math.PI * (1 - Math.cos(a)) : pixelArea / (efl * efl);
  const k = omega * -dir[2] * efl * efl;
  return [k * L[0], k * L[1], k * L[2]];
}

// Returns the sensor position in mm of an emitter's halo center: its direct path chief ray hit, as for the starburst.
// chiefRayImage falls back to the centroid of the traced direct path image when the rims cut the chief ray; when no ray of the direct path reaches the sensor, the pinhole image (eflX d.x / d.z, efl d.y / d.z) is used, which also places emitters far outside the frame.
// `efl` and `eflX` are the image scale down and across (imageScale in core/sources.js); eflX defaults to efl.
export function glareCenter(rig, emitter, efl, eflX = efl) {
  const hit = chiefRayImage(rig, emitter, AUTO_FOCUS_LAMBDA_NM);
  if (hit && Number.isFinite(hit.x) && Number.isFinite(hit.y)) return [hit.x, hit.y];
  const d = normalize3(emitter.dir);
  return [(eflX * d[0]) / d[2], (efl * d[1]) / d[2]];
}

// Returns the halos and the veil of a normalized rig for an emitter list, ignoring inFrame.
// Result: {halos: [{x, y, color: [r, g, b]}], veil: [r, g, b]}.
// Each halo color is glare.gain times the emitter energy, so the drawn value at a pixel is color times the kernel value there.
// The veil is a pixel value: glare.gain * glare.veil * the summed emitter energy / the sensor area.
// The energy of a lamp emitter is that of the color its spectrum traces to at the rig's wavelength samples (emitterLayerColor), as the traced paths draw it.
// `transmitted` is the share of the light the lens contamination lets through (transmittedShare in core/contamination.js), 1 without it; halos and veil take it.
// A halo takes the share of the emitter's energy its direct path delivers (deliveredShare in core/starburst.js), as the disk it is taken from; the veil takes the energy entering the lens.
export function glareSources(rig, emitters, transmitted = 1) {
  const delivered = new Map();
  const g = rig.glare;
  const para = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  const efl = Math.abs(para.efl);
  // The image scale of a source at sources.assumedDistanceMm places a halo whose chief ray misses the sensor.
  const [across, down] = imageScale(rig, rig.sources.assumedDistanceMm);
  const halos = [];
  const total = [0, 0, 0];
  const lambdas = wavelengthSamples(rig.render.wavelengths);
  for (const e of emitters) {
    const energy = emitterEnergy(rig, e, efl, emitterLayerColor(e, lambdas));
    if (!energy) continue;
    for (let c = 0; c < 3; c++) total[c] += energy[c];
    if (g.fraction > 0) {
      const [x, y] = glareCenter(rig, e, Math.abs(down), Math.abs(across));
      const share = deliveredShare(rig, e, delivered);
      halos.push({ x, y, color: energy.map((v) => g.gain * transmitted * share * v) });
    }
  }
  const area = rig.sensor.width * rig.sensor.height;
  return { halos, veil: total.map((v) => (g.gain * g.veil * transmitted * v) / area) };
}
