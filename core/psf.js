// Field varying point spread function of the direct path at the focus plane (rig.lensBlur), and its application to an image.
// kernels/psf.wgsl implements the same application.
// Pure module, no DOM, no fetch.
//
// Model.
// The geometric PSF at a field point is the distribution on the sensor of the rays from one object point through the open iris (Born and Wolf, Principles of Optics, 7th ed., section 9.1; Smith, Modern Optical Engineering, 4th ed., chapter 11, spot diagrams).
// The object point lies on the plane z = -sensor.focusDistanceMm, so field curvature, astigmatism, coma, spherical aberration, and longitudinal color appear as blur where the flat sensor at sensor.z misses the image.
// A focus distance of FOCUS_INFINITY_MM or more is a parallel beam.
// Field points are a grid of lensBlur.fieldSamples [cols, rows] nodes on the sensor, the first and last nodes on the frame edges.
// The scene direction of a node is the 550 nm chief ray that lands on it, traced backward as in the STMap distort map (core/stmap.js).
// Rays start on an aim plane at the STMap start plane and form a pupilSamples by pupilSamples grid over the bounding box of the region whose linearized stop hit lies within AIM_MARGIN times the iris outline; the region grows by AIM_GROWTH when a surviving ray lies beyond AIM_BORDER of it.
// A ray survives when it passes every semi diameter (core/trace.js traceRay) and its stop hit lies inside the iris outline of irisEdgeRadius (core/starburst.js), so cat's eye vignetting and the iris shape enter the spot.
// Each ray carries the flux of its aim cell: equal for a parallel beam, dz / r^3 for a point source at distance r and axial separation dz.
// Fresnel transmission is left out (traceRay geometryOnly), so coatings do not apodize the pupil.
//
// Reference point.
// The relensed plate (render.primarySource "relensed") already moves channel c to the chief ray of its STMap wavelength, CHROMATIC_LAMBDAS_NM[c] (650, 550, 450 nm).
// Channel c of a kernel is therefore binned relative to the chief ray of direction d at that wavelength, traced without clipping as the STMaps do, so distortion and lateral color are not counted twice.
// What remains in a channel is the blur and the lateral color between the wavelengths inside its band.
// On a plate that is not relensed the pass adds blur only.
//
// Spectrum.
// Each wavelength of render.wavelengths (core/color.js wavelengthSamples) gives a spot normalized to 1 over its surviving rays.
// Channel c is the sum of the spots with the weights of spectralRGBWeights, which sum to 1 per channel, so a flat spectrum keeps its energy.
// Negative weights (475 nm in red) can make a kernel texel negative; negative texels are set to 0 and the channel is normalized to 1 again.
// Each kernel is normalized, so the pass moves light and never removes it; the surviving fraction is reported as node.transmission and vignetting stays with the plate pass and the gain maps.
//
// Pixels.
// A ray adds its weight bilinearly to the four kernel texels around its offset in sensor pixels.
// This is the PSF convolved with the pixel box twice (box times box is the tent), which is the exact transfer from the pixels of a plate held constant over each pixel to the pixels of the result.
// The kernel radius is the largest ray offset over every node, channel, and wavelength, plus the Airy support when diffraction is on, at most lensBlur.maxRadiusPx; light beyond it is dropped and the kernel normalized again.
//
// Diffraction.
// With lensBlur.diffraction each spot is convolved with the Fraunhofer pattern of an elliptical pupil, the Airy pattern stretched along two axes (Goodman, Introduction to Fourier Optics, 3rd ed., section 4.4.2).
// The ellipse has the second moments of the image space direction cosines of the surviving rays (a uniform ellipse of semi axis a has variance a^2 / 4 along it), so cat's eye and anamorphic pupils narrow the pattern along the right axis.
// The pattern is I(v) = (2 J1(v) / v)^2 with v = 2 pi n sqrt((NA1 q.e1)^2 + (NA2 q.e2)^2) / lambda for a sensor offset q, cut at the AIRY_ZEROS-th dark ring, averaged over AIRY_SUBSAMPLES by AIRY_SUBSAMPLES points per texel, and normalized to 1.
// The iris polygon is not in the diffraction pattern; core/starburst.js draws it for bright sources.
// The pattern is applied whenever diffraction is true; at an Airy radius well below a pixel it changes the kernel little.
//
// Symmetry.
// Every surface in the tracer is centered on the axis, so a lens whose cylinders and biconics all have axes at multiples of pi / 2 is mirror symmetric in x and in y.
// When the iris outline is also mirror symmetric across an axis, the nodes on one side are computed and the others are their mirror images.
//
// Atlas.
// buildPsfAtlas returns the kernels on a K by K grid, K = 2 R + 1, per node and channel, and the same kernels as a list of taps for the GPU.
// A tap is a pixel offset (dcol, drow) from a source pixel to the pixel it lights, kept when any node has a nonzero weight there.
// `weights` holds per tap, node row, and node column the RGB weight and a zero, the layout of an rgba16float 3D texture of fieldCols by fieldRows by tapCount texels.
// The weights are rounded to float16, and the largest tap of each channel absorbs the rounding so that each channel sums to 1 as closely as float16 allows.
//
// Application.
// applyPsf is a scatter written as a gather: each source pixel q spreads its light with the kernel of its own field position, the bilinear interpolation of the four nodes around it.
// The bilinear weights sum to 1 and every kernel sums to 1, so the pass conserves energy, apart from light that leaves the frame (Nagy and O'Leary 1998, "Restoring images degraded by spatially variant blur", SIAM J. Sci. Comput. 19(4), 1063, interpolation of a PSF field between sampled points).
// Outside the frame lensBlur.edge "black" reads nothing and "repeat" reads the nearest edge pixel with its kernel.
// Light that leaves the frame is lost with either edge.
// The result is (1 - mix) times the source plus mix times the blurred image.

import { normalizeRig, LENS_BLUR_MAX_RADIUS_PX } from './rig.js';
import { traceRay, propagateToZ, mediumIndices, encounterSequence, intersectSurface } from './trace.js';
import { stmapSetup, chiefRayFromSensor, traceForward, CHROMATIC_LAMBDAS_NM, STMAP_LAMBDA_NM, SOLVER } from './stmap.js';
import { irisEdgeRadius, irisScaleOf } from './starburst.js';
import { wavelengthSamples, spectralRGBWeights } from './color.js';
import { pixelToSensor } from './sensor.js';

// Object distances at or beyond this many millimeters are a parallel beam, as in focusZ of core/sensor.js.
export const FOCUS_INFINITY_MM = 1e15;

// The aim region starts at this multiple of the linearized iris outline: aims whose linearized stop hit lies farther out are not traced.
export const AIM_MARGIN = 1.1;

// A surviving ray whose linearized stop hit lies beyond this fraction of the aim region grows the region by AIM_GROWTH.
export const AIM_BORDER = 0.92;

// Growth factor of the aim region per retry.
export const AIM_GROWTH = 1.5;

// Retries of the aim region per node at most.
export const AIM_RETRIES = 3;

// The Airy pattern is cut at this dark ring; J1 has its fourth zero at v = 13.3237, inside which about 95 percent of the energy lies.
export const AIRY_ZEROS = 4;

// First zeros of J1 (Abramowitz and Stegun, Handbook of Mathematical Functions, table 9.5).
const J1_ZEROS = [3.831706, 7.015587, 10.173468, 13.323692, 16.470630, 19.615859];

// Subsamples per axis of a texel for the Airy pattern.
export const AIRY_SUBSAMPLES = 4;

// Largest lensBlur.maxRadiusPx, from core/rig.js: a kernel of (2 R + 1)^2 taps must fit the 2048 texel depth limit of a 3D texture (WebGPU maxTextureDimension3D default).
export const PSF_MAX_RADIUS_PX = LENS_BLUR_MAX_RADIUS_PX;

// Bessel function J1 by the polynomial approximations of Abramowitz and Stegun 9.4.4 (|x| <= 3, error below 1.3e-8 in J1 / x) and 9.4.6 (x >= 3, error below 4e-8 in f1 and 9e-8 in theta1).
export function besselJ1(x) {
  const ax = Math.abs(x);
  if (ax <= 3) {
    const t = (x / 3) * (x / 3);
    return x * (0.5 + t * (-0.56249985 + t * (0.21093573 + t * (-0.03954289 + t * (0.00443319 + t * (-0.00031761 + t * 0.00001109))))));
  }
  const t = 3 / ax;
  const f1 = 0.79788456 + t * (0.00000156 + t * (0.01659667 + t * (0.00017105 + t * (-0.00249511 + t * (0.00113653 + t * -0.00020033)))));
  const th = ax - 2.35619449 + t * (0.12499612 + t * (0.0000565 + t * (-0.00637879 + t * (0.00074348 + t * (0.00079824 + t * -0.00029166)))));
  const j = (f1 * Math.cos(th)) / Math.sqrt(ax);
  return x < 0 ? -j : j;
}

// Airy intensity (2 J1(v) / v)^2, 1 at v = 0.
export function airy(v) {
  if (Math.abs(v) < 1e-8) return 1;
  const a = (2 * besselJ1(v)) / v;
  return a * a;
}

const F16_BUFFER = new Float32Array(1);
const F16_BITS = new Uint32Array(F16_BUFFER.buffer);

// Rounds a number to the nearest float16 and returns its bits (round to nearest even, overflow to infinity).
export function toHalfBits(value) {
  F16_BUFFER[0] = value;
  const x = F16_BITS[0];
  const sign = (x >>> 16) & 0x8000;
  const exp = (x >>> 23) & 0xff;
  let mant = x & 0x7fffff;
  if (exp === 0xff) return sign | 0x7c00 | (mant ? 0x200 : 0);
  let e = exp - 127 + 15;
  if (e >= 0x1f) return sign | 0x7c00;
  if (e <= 0) {
    if (e < -10) return sign;
    mant |= 0x800000;
    const shift = 14 - e;
    let half = mant >>> shift;
    const rest = mant & ((1 << shift) - 1);
    const mid = 1 << (shift - 1);
    if (rest > mid || (rest === mid && (half & 1))) half++;
    return sign | half;
  }
  let half = (e << 10) | (mant >>> 13);
  const rest = mant & 0x1fff;
  if (rest > 0x1000 || (rest === 0x1000 && (half & 1))) half++;
  return sign | half;
}

// Returns the number a float16 bit pattern holds.
export function fromHalfBits(h) {
  const sign = h & 0x8000 ? -1 : 1;
  const exp = (h >>> 10) & 0x1f;
  const mant = h & 0x3ff;
  if (exp === 0) return sign * mant * 2 ** -24;
  if (exp === 0x1f) return mant ? NaN : sign * Infinity;
  return sign * (1 + mant / 1024) * 2 ** (exp - 15);
}

// Rounds a number to the nearest float16 value.
function roundHalf(value) {
  return fromHalfBits(toHalfBits(value));
}

const isNormalized = (rig) => rig.lens && rig.lens.surfaces && rig.lens.surfaces[0] && rig.lens.surfaces[0].vertexZ !== undefined && typeof rig.sensor.z === 'number';

// Returns {mirrorX, mirrorY}: whether the lens and iris are mirror symmetric across x = 0 and across y = 0.
export function psfSymmetry(rig) {
  const lens = rig.lens;
  let lensMirror = true;
  for (const s of lens.surfaces) {
    if (s.type === 'cylinder' || s.type === 'biconic') {
      if (Math.abs(Math.sin(2 * (s.axis || 0))) > 1e-12) lensMirror = false;
    }
  }
  const iris = rig.iris;
  let irisX = true;
  let irisY = true;
  if (iris.blades >= 3) {
    const steps = 720;
    for (let k = 0; k < steps; k++) {
      const phi = (2 * Math.PI * (k + 0.5)) / steps;
      const r = irisEdgeRadius(iris, 1, phi);
      if (Math.abs(irisEdgeRadius(iris, 1, Math.PI - phi) - r) > 1e-9) irisX = false;
      if (Math.abs(irisEdgeRadius(iris, 1, -phi) - r) > 1e-9) irisY = false;
    }
  }
  return { mirrorX: lensMirror && irisX, mirrorY: lensMirror && irisY };
}

// Returns the sensor pixel (col, row) of node (i, j) of a fieldCols by fieldRows grid: the first and last nodes lie on the frame edges.
function psfNodePixel(cols, rows, fieldCols, fieldRows, i, j) {
  return [(i * cols) / (fieldCols - 1), (j * rows) / (fieldRows - 1)];
}

function invert2(m) {
  const det = m[0] * m[3] - m[1] * m[2];
  if (!(Math.abs(det) > 0) || !Number.isFinite(det)) return null;
  return [m[3] / det, -m[1] / det, -m[2] / det, m[0] / det];
}

// Stop plane hit of a ray from `origin` along `dir`, traced without clipping, or null.
function stopPoint(lens, n, stop, origin, dir) {
  const ray = traceForward(lens, n, origin, dir, 0, stop);
  if (!ray) return null;
  const t = intersectSurface(lens.surfaces[stop], ray.p, ray.d, true);
  if (t < 0) return null;
  return [ray.p[0] + t * ray.d[0], ray.p[1] + t * ray.d[1]];
}

// Traces the spot of one node at every wavelength.
// Returns {d, hits: [{x, y, w, dx, dy} arrays per wavelength], transmission} or null when the node has no chief ray.
function traceNode(ctx, x, y) {
  const { lens, setup, rig, n550, waves } = ctx;
  const back = chiefRayFromSensor(lens, setup, x, y, STMAP_LAMBDA_NM, n550);
  if (!back) return null;
  const d = back.d;
  const zA = setup.startZ;
  const w = [-d[0], -d[1], -d[2]];
  // The chief ray's aim: where its object space line crosses the aim plane.
  const ta = (zA - back.p[2]) / d[2];
  const chief = { q: [back.p[0] + ta * d[0], back.p[1] + ta * d[1]] };
  const F = rig.sensor.focusDistanceMm;
  let P = null;
  if (Number.isFinite(F) && F < FOCUS_INFINITY_MM) {
    const t = (-F - zA) / w[2];
    P = [chief.q[0] + w[0] * t, chief.q[1] + w[1] * t, -F];
    if (!(P[2] < zA)) throw new Error('lensBlur: sensor.focusDistanceMm lies in front of the aim plane of the lens');
  }
  const rayFor = (ax, ay) => {
    if (!P) return { o: [ax, ay, zA], dir: w, weight: 1 };
    const v = [ax - P[0], ay - P[1], zA - P[2]];
    const r = Math.hypot(v[0], v[1], v[2]);
    return { o: P, dir: [v[0] / r, v[1] / r, v[2] / r], weight: (v[2] / (r * r * r)) * (P[2] * P[2]) };
  };
  const a0 = chief.q;
  const s0r = rayFor(a0[0], a0[1]);
  const s0 = stopPoint(lens, n550, ctx.stop, s0r.o, s0r.dir);
  const eps = SOLVER.offsetStep;
  const sxr = rayFor(a0[0] + eps, a0[1]);
  const syr = rayFor(a0[0], a0[1] + eps);
  const sx = stopPoint(lens, n550, ctx.stop, sxr.o, sxr.dir);
  const sy = stopPoint(lens, n550, ctx.stop, syr.o, syr.dir);
  if (!s0 || !sx || !sy) return null;
  const J = [(sx[0] - s0[0]) / eps, (sy[0] - s0[0]) / eps, (sx[1] - s0[1]) / eps, (sy[1] - s0[1]) / eps];
  const Ji = invert2(J);
  if (!Ji) return null;
  const rStop = ctx.irisScale * ctx.stopSD;
  const N = ctx.pupilSamples;
  let margin = AIM_MARGIN;
  for (let attempt = 0; ; attempt++) {
    const R = margin * rStop;
    const hx = R * Math.hypot(Ji[0], Ji[1]);
    const hy = R * Math.hypot(Ji[2], Ji[3]);
    const hits = waves.map(() => ({ x: [], y: [], w: [], dx: [], dy: [] }));
    let inIris = 0;
    let border = 0;
    for (let gy = 0; gy < N; gy++) {
      const ty = -1 + (2 * gy + 1) / N;
      for (let gx = 0; gx < N; gx++) {
        const tx = -1 + (2 * gx + 1) / N;
        const da = [tx * hx, ty * hy];
        const lx = J[0] * da[0] + J[1] * da[1];
        const ly = J[2] * da[0] + J[3] * da[1];
        const lr = Math.hypot(lx, ly);
        if (lr > R) continue;
        const edge = irisEdgeRadius(rig.iris, ctx.irisScale, Math.atan2(ly, lx)) * ctx.stopSD;
        if (lr > margin * edge) continue;
        if (lr <= edge) inIris++;
        const ray = rayFor(a0[0] + da[0], a0[1] + da[1]);
        for (let k = 0; k < waves.length; k++) {
          const res = traceRay(lens, ray.o, ray.dir, waves[k].lambda, null, waves[k].options);
          if (!res.alive || !res.stopUV) continue;
          const [u, v] = res.stopUV;
          if (Math.hypot(u, v) > irisEdgeRadius(rig.iris, ctx.irisScale, Math.atan2(v, u))) continue;
          const hit = propagateToZ(res.pos, res.dir, rig.sensor.z);
          if (!hit) continue;
          const h = hits[k];
          h.x.push(hit[0]);
          h.y.push(hit[1]);
          h.w.push(ray.weight);
          h.dx.push(res.dir[0]);
          h.dy.push(res.dir[1]);
          if (lr > AIM_BORDER * margin * edge) border++;
        }
      }
    }
    if (border > 0 && attempt < AIM_RETRIES) {
      margin *= AIM_GROWTH;
      continue;
    }
    const center = waves.findIndex((wv) => wv.lambda === STMAP_LAMBDA_NM);
    const ref = hits[center >= 0 ? center : Math.floor(waves.length / 2)];
    const transmission = inIris > 0 ? Math.min(1, ref.x.length / inIris) : 0;
    return { d, aim: a0, hits, transmission };
  }
}

// Sensor point of the chief ray of a node's direction at another wavelength, traced without clipping as the STMaps do.
// Newton's method on the aim of a parallel ray so that its stop hit is the stop center, started from the 550 nm chief aim, with the settings of SOLVER in core/stmap.js.
// Returns [x, y] or null.
function chiefSensorPoint(ctx, node, lambdaNm) {
  const { lens, setup } = ctx;
  const n = mediumIndices(lens, lambdaNm);
  const zA = setup.startZ;
  const w = [-node.d[0], -node.d[1], -node.d[2]];
  const res = (q) => stopPoint(lens, n, ctx.stop, [q[0], q[1], zA], w);
  let q = [node.aim[0], node.aim[1]];
  let r = res(q);
  if (!r) return null;
  const h = SOLVER.offsetStep;
  for (let it = 0; it < SOLVER.iterations && Math.hypot(r[0], r[1]) >= SOLVER.convergedMm; it++) {
    const rx = res([q[0] + h, q[1]]);
    const ry = res([q[0], q[1] + h]);
    if (!rx || !ry) return null;
    const inv = invert2([(rx[0] - r[0]) / h, (ry[0] - r[0]) / h, (rx[1] - r[1]) / h, (ry[1] - r[1]) / h]);
    if (!inv) return null;
    q = [q[0] - (inv[0] * r[0] + inv[1] * r[1]), q[1] - (inv[2] * r[0] + inv[3] * r[1])];
    r = res(q);
    if (!r) return null;
  }
  if (Math.hypot(r[0], r[1]) > SOLVER.acceptMm) return null;
  const ray = traceForward(lens, n, [q[0], q[1], zA], w, 0, lens.surfaces.length);
  if (!ray || !(ray.d[2] > 0)) return null;
  const s = (setup.sensorZ - ray.p[2]) / ray.d[2];
  return s >= 0 ? [ray.p[0] + s * ray.d[0], ray.p[1] + s * ray.d[1]] : null;
}

// Elliptical Airy kernel of one spot on a (2 A + 1)^2 texel grid in sensor pixels, from the image space direction cosines of its rays.
// Returns {A, data} or null when the cone is degenerate.
function airyKernel(ctx, h, lambdaNm, A) {
  let sw = 0;
  let mx = 0;
  let my = 0;
  for (let i = 0; i < h.w.length; i++) {
    sw += h.w[i];
    mx += h.w[i] * h.dx[i];
    my += h.w[i] * h.dy[i];
  }
  if (!(sw > 0)) return null;
  mx /= sw;
  my /= sw;
  let cxx = 0;
  let cxy = 0;
  let cyy = 0;
  for (let i = 0; i < h.w.length; i++) {
    const ex = h.dx[i] - mx;
    const ey = h.dy[i] - my;
    cxx += h.w[i] * ex * ex;
    cxy += h.w[i] * ex * ey;
    cyy += h.w[i] * ey * ey;
  }
  cxx /= sw;
  cxy /= sw;
  cyy /= sw;
  // Eigen decomposition of the 2 by 2 covariance.
  const tr = cxx + cyy;
  const disc = Math.sqrt(Math.max(0, ((cxx - cyy) * (cxx - cyy)) / 4 + cxy * cxy));
  const l1 = tr / 2 + disc;
  const l2 = Math.max(0, tr / 2 - disc);
  const ang = 0.5 * Math.atan2(2 * cxy, cxx - cyy);
  const e1 = [Math.cos(ang), Math.sin(ang)];
  const e2 = [-e1[1], e1[0]];
  const nImg = ctx.nImage;
  const na1 = nImg * 2 * Math.sqrt(l1);
  const na2 = nImg * 2 * Math.sqrt(l2);
  if (!(na2 > 0)) return null;
  const lambdaMm = lambdaNm * 1e-6;
  const k = (2 * Math.PI) / lambdaMm;
  const vMax = J1_ZEROS[AIRY_ZEROS - 1];
  const size = 2 * A + 1;
  const data = new Float64Array(size * size);
  const S = AIRY_SUBSAMPLES;
  let sum = 0;
  for (let r = -A; r <= A; r++) {
    for (let c = -A; c <= A; c++) {
      let acc = 0;
      for (let sy = 0; sy < S; sy++) {
        for (let sx = 0; sx < S; sx++) {
          const pc = c - 0.5 + (sx + 0.5) / S;
          const pr = r - 0.5 + (sy + 0.5) / S;
          // Pixel offsets to sensor millimeters: col grows with -x, row grows with +y.
          const qx = -pc * ctx.pitchX;
          const qy = pr * ctx.pitchY;
          const v = k * Math.hypot(na1 * (qx * e1[0] + qy * e1[1]), na2 * (qx * e2[0] + qy * e2[1]));
          if (v <= vMax) acc += airy(v);
        }
      }
      data[(r + A) * size + (c + A)] = acc;
      sum += acc;
    }
  }
  if (!(sum > 0)) return null;
  for (let i = 0; i < data.length; i++) data[i] /= sum;
  return { A, data };
}

// Airy support radius in pixels of a spot: the AIRY_ZEROS-th dark ring along the narrower pupil axis.
function airyRadiusPx(ctx, h, lambdaNm) {
  let sw = 0;
  let mx = 0;
  let my = 0;
  for (let i = 0; i < h.w.length; i++) {
    sw += h.w[i];
    mx += h.w[i] * h.dx[i];
    my += h.w[i] * h.dy[i];
  }
  if (!(sw > 0)) return 0;
  mx /= sw;
  my /= sw;
  let cxx = 0;
  let cxy = 0;
  let cyy = 0;
  for (let i = 0; i < h.w.length; i++) {
    const ex = h.dx[i] - mx;
    const ey = h.dy[i] - my;
    cxx += h.w[i] * ex * ex;
    cxy += h.w[i] * ex * ey;
    cyy += h.w[i] * ey * ey;
  }
  const tr = (cxx + cyy) / sw;
  const disc = Math.sqrt(Math.max(0, (((cxx - cyy) / sw) ** 2) / 4 + (cxy / sw) ** 2));
  const l2 = Math.max(0, tr / 2 - disc);
  const na2 = ctx.nImage * 2 * Math.sqrt(l2);
  if (!(na2 > 0)) return PSF_MAX_RADIUS_PX;
  const rMm = (J1_ZEROS[AIRY_ZEROS - 1] * lambdaNm * 1e-6) / (2 * Math.PI * na2);
  return Math.ceil(rMm / Math.min(ctx.pitchX, ctx.pitchY)) + 1;
}

// Builds the PSF atlas of a rig.
// `options.cols` and `options.rows` override the pixel grid (default rig.sensor.cols and rows); the sensor size in mm is the rig's.
// `options.symmetry` false traces every node, for checking the mirrored nodes.
// Returns {cols, rows, fieldCols, fieldRows, radius, size, kernels, tapCount, taps, weights, half, nodes, wavelengths, chiefLambdasNm, symmetry, diffraction, mix, edge, ms}.
// `kernels` is a Float64Array of fieldRows * fieldCols * 3 * size * size values, node (i, j) at (j * fieldCols + i), then channel, then texel row (drow + radius) and column (dcol + radius).
export function buildPsfAtlas(rigIn, options = {}) {
  const t0 = typeof performance !== 'undefined' ? performance.now() : Date.now();
  const rig = isNormalized(rigIn) ? rigIn : normalizeRig(rigIn);
  const lb = rig.lensBlur;
  const cols = options.cols || rig.sensor.cols;
  const rows = options.rows || rig.sensor.rows;
  const [fieldCols, fieldRows] = lb.fieldSamples;
  const lens = rig.lens;
  const setup = stmapSetup(rig);
  const lambdas = wavelengthSamples(rig.render.wavelengths);
  const spectral = spectralRGBWeights(lambdas);
  const sequence = encounterSequence(lens, null);
  const waves = lambdas.map((lambda) => ({ lambda, options: { media: mediumIndices(lens, lambda), sequence, geometryOnly: true } }));
  const ctx = {
    rig,
    lens,
    setup,
    waves,
    n550: mediumIndices(lens, STMAP_LAMBDA_NM),
    stop: setup.stop,
    stopSD: lens.surfaces[setup.stop].semiDiameter,
    irisScale: irisScaleOf(rig),
    pupilSamples: lb.pupilSamples,
    pitchX: rig.sensor.width / cols,
    pitchY: rig.sensor.height / rows,
    nImage: mediumIndices(lens, STMAP_LAMBDA_NM)[lens.surfaces.length],
  };
  const symmetry = options.symmetry === false ? { mirrorX: false, mirrorY: false } : psfSymmetry(rig);

  // Representative node of (i, j) under the symmetry, and whether it is mirrored in x and in y.
  const repOf = (i, j) => {
    let ri = i;
    let rj = j;
    let fx = false;
    let fy = false;
    if (symmetry.mirrorX && 2 * i < fieldCols - 1) {
      ri = fieldCols - 1 - i;
      fx = true;
    }
    if (symmetry.mirrorY && 2 * j < fieldRows - 1) {
      rj = fieldRows - 1 - j;
      fy = true;
    }
    return { ri, rj, fx, fy };
  };

  // Trace the representative nodes.
  const traced = new Map();
  for (let j = 0; j < fieldRows; j++) {
    for (let i = 0; i < fieldCols; i++) {
      const { ri, rj } = repOf(i, j);
      const key = rj * fieldCols + ri;
      if (traced.has(key)) continue;
      const [col, row] = psfNodePixel(cols, rows, fieldCols, fieldRows, ri, rj);
      const [x, y] = pixelToSensor({ sensor: { ...rig.sensor, cols, rows } }, col, row);
      const node = traceNode(ctx, x, y);
      if (node) {
        node.chief = CHROMATIC_LAMBDAS_NM.map((lc) => (lc === STMAP_LAMBDA_NM ? [x, y] : chiefSensorPoint(ctx, node, lc)) || [x, y]);
        if (node.hits.every((h) => h.x.length === 0)) node.empty = true;
      }
      traced.set(key, { node, x, y, col, row });
    }
  }

  // Kernel radius from the largest offset of any ray, plus the Airy support.
  let need = 0;
  let airyNeed = 0;
  for (const { node } of traced.values()) {
    if (!node || node.empty) continue;
    for (let k = 0; k < waves.length; k++) {
      const h = node.hits[k];
      for (let c = 0; c < 3; c++) {
        const [cx, cy] = node.chief[c];
        for (let m = 0; m < h.x.length; m++) {
          const dc = Math.abs(h.x[m] - cx) / ctx.pitchX;
          const dr = Math.abs(h.y[m] - cy) / ctx.pitchY;
          need = Math.max(need, Math.ceil(Math.max(dc, dr)) + 1);
        }
      }
      if (lb.diffraction) airyNeed = Math.max(airyNeed, airyRadiusPx(ctx, h, lambdas[k]));
    }
  }
  const radius = Math.max(0, Math.min(lb.maxRadiusPx, need + airyNeed));
  const size = 2 * radius + 1;
  const area = size * size;

  // Kernels of the representative nodes.
  const repKernels = new Map();
  for (const [key, entry] of traced) {
    const { node } = entry;
    if (!node || node.empty) {
      repKernels.set(key, null);
      continue;
    }
    const out = new Float64Array(3 * area);
    const spot = new Float64Array(area);
    for (let k = 0; k < waves.length; k++) {
      const h = node.hits[k];
      let total = 0;
      for (let m = 0; m < h.w.length; m++) total += h.w[m];
      if (!(total > 0)) continue;
      const ak = lb.diffraction ? airyKernel(ctx, h, lambdas[k], Math.min(radius, airyRadiusPx(ctx, h, lambdas[k]))) : null;
      for (let c = 0; c < 3; c++) {
        const wc = spectral[k][c];
        if (wc === 0) continue;
        spot.fill(0);
        const [cx, cy] = node.chief[c];
        for (let m = 0; m < h.x.length; m++) {
          const fc = -(h.x[m] - cx) / ctx.pitchX + radius;
          const fr = (h.y[m] - cy) / ctx.pitchY + radius;
          const c0 = Math.floor(fc);
          const r0 = Math.floor(fr);
          const tx = fc - c0;
          const ty = fr - r0;
          const wgt = h.w[m] / total;
          for (let b = 0; b < 2; b++) {
            const rr = r0 + b;
            if (rr < 0 || rr >= size) continue;
            const wy = b ? ty : 1 - ty;
            for (let a = 0; a < 2; a++) {
              const cc = c0 + a;
              if (cc < 0 || cc >= size) continue;
              spot[rr * size + cc] += wgt * wy * (a ? tx : 1 - tx);
            }
          }
        }
        const src = ak ? convolveCrop(spot, size, ak) : spot;
        const o = c * area;
        for (let t = 0; t < area; t++) out[o + t] += wc * src[t];
      }
    }
    for (let c = 0; c < 3; c++) normalizeChannel(out, c * area, area, radius);
    repKernels.set(key, out);
  }

  // Fill every node, mirroring representative kernels, and give nodes without a kernel the nearest valid one.
  const nodes = [];
  const kernels = new Float64Array(fieldCols * fieldRows * 3 * area);
  for (let j = 0; j < fieldRows; j++) {
    for (let i = 0; i < fieldCols; i++) {
      const { ri, rj, fx, fy } = repOf(i, j);
      const key = rj * fieldCols + ri;
      const entry = traced.get(key);
      const base = repKernels.get(key);
      const [col, row] = psfNodePixel(cols, rows, fieldCols, fieldRows, i, j);
      nodes.push({ i, j, col, row, valid: Boolean(base), mirrored: fx || fy, transmission: entry.node ? entry.node.transmission : 0 });
      if (!base) continue;
      writeMirrored(kernels, (j * fieldCols + i) * 3 * area, base, size, fx, fy);
    }
  }
  const valid = nodes.filter((n) => n.valid);
  for (const n of nodes) {
    if (n.valid) continue;
    const o = (n.j * fieldCols + n.i) * 3 * area;
    if (valid.length === 0) {
      for (let c = 0; c < 3; c++) kernels[o + c * area + radius * size + radius] = 1;
      continue;
    }
    let best = valid[0];
    let bd = Infinity;
    for (const v of valid) {
      const dd = (v.i - n.i) ** 2 + (v.j - n.j) ** 2;
      if (dd < bd) {
        bd = dd;
        best = v;
      }
    }
    kernels.copyWithin(o, (best.j * fieldCols + best.i) * 3 * area, (best.j * fieldCols + best.i + 1) * 3 * area);
    n.filledFrom = [best.i, best.j];
  }
  for (const n of nodes) {
    const o = (n.j * fieldCols + n.i) * 3 * area;
    n.rmsPx = [0, 1, 2].map((c) => kernelMoments(kernels, o + c * area, size).rms);
  }

  const atlas = {
    cols,
    rows,
    fieldCols,
    fieldRows,
    radius,
    size,
    kernels,
    nodes,
    wavelengths: lambdas,
    chiefLambdasNm: CHROMATIC_LAMBDAS_NM.slice(),
    symmetry,
    diffraction: lb.diffraction,
    mix: lb.mix,
    edge: lb.edge,
    tracedNodes: traced.size,
  };
  Object.assign(atlas, packTaps(atlas));
  atlas.ms = (typeof performance !== 'undefined' ? performance.now() : Date.now()) - t0;
  return atlas;
}

// Convolves a size by size spot with an Airy kernel and keeps the size by size center.
function convolveCrop(spot, size, ak) {
  const out = new Float64Array(size * size);
  const A = ak.A;
  const as = 2 * A + 1;
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      const v = spot[r * size + c];
      if (v === 0) continue;
      for (let br = -A; br <= A; br++) {
        const rr = r + br;
        if (rr < 0 || rr >= size) continue;
        for (let bc = -A; bc <= A; bc++) {
          const cc = c + bc;
          if (cc < 0 || cc >= size) continue;
          out[rr * size + cc] += v * ak.data[(br + A) * as + (bc + A)];
        }
      }
    }
  }
  return out;
}

// Sets negative texels of one channel to 0 and normalizes it to 1; an empty channel becomes a delta.
function normalizeChannel(k, o, area, radius) {
  let sum = 0;
  for (let t = 0; t < area; t++) {
    if (k[o + t] < 0) k[o + t] = 0;
    sum += k[o + t];
  }
  if (sum > 0) {
    for (let t = 0; t < area; t++) k[o + t] /= sum;
  } else {
    const size = 2 * radius + 1;
    k[o + radius * size + radius] = 1;
  }
}

// Writes a representative kernel into the atlas, mirrored in columns (fx) and rows (fy).
function writeMirrored(dst, o, src, size, fx, fy) {
  const area = size * size;
  for (let c = 0; c < 3; c++) {
    for (let r = 0; r < size; r++) {
      const sr = fy ? size - 1 - r : r;
      for (let q = 0; q < size; q++) {
        const sq = fx ? size - 1 - q : q;
        dst[o + c * area + r * size + q] = src[c * area + sr * size + sq];
      }
    }
  }
}

// Returns {sum, meanCol, meanRow, varCol, varRow, covColRow, skewCol, skewRow, rms} of one channel of a kernel, offsets in pixels from its center.
export function kernelMoments(k, o, size) {
  const R = (size - 1) / 2;
  let sum = 0;
  let mc = 0;
  let mr = 0;
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      const v = k[o + r * size + c];
      sum += v;
      mc += v * (c - R);
      mr += v * (r - R);
    }
  }
  if (!(sum > 0)) return { sum: 0, meanCol: 0, meanRow: 0, varCol: 0, varRow: 0, covColRow: 0, skewCol: 0, skewRow: 0, rms: 0 };
  mc /= sum;
  mr /= sum;
  let vc = 0;
  let vr = 0;
  let cv = 0;
  let sc = 0;
  let sr = 0;
  let rms = 0;
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      const v = k[o + r * size + c] / sum;
      const dc = c - R - mc;
      const dr = r - R - mr;
      vc += v * dc * dc;
      vr += v * dr * dr;
      cv += v * dc * dr;
      sc += v * dc * dc * dc;
      sr += v * dr * dr * dr;
      rms += v * ((c - R) ** 2 + (r - R) ** 2);
    }
  }
  return { sum, meanCol: mc, meanRow: mr, varCol: vc, varRow: vr, covColRow: cv, skewCol: sc, skewRow: sr, rms: Math.sqrt(rms) };
}

// Packs the kernels of an atlas into the tap list and float16 texture layout described at the top of this file.
// Returns {tapCount, taps, weights, half}.
function packTaps(atlas) {
  const { fieldCols, fieldRows, size, radius, kernels } = atlas;
  const area = size * size;
  const nodeCount = fieldCols * fieldRows;
  const taps = [];
  const index = [];
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      const t = r * size + c;
      let any = r === radius && c === radius;
      for (let n = 0; n < nodeCount && !any; n++) {
        for (let ch = 0; ch < 3; ch++) {
          if (roundHalf(kernels[(n * 3 + ch) * area + t]) !== 0) {
            any = true;
            break;
          }
        }
      }
      if (any) {
        taps.push(c - radius, r - radius);
        index.push(t);
      }
    }
  }
  const tapCount = index.length;
  const half = new Uint16Array(tapCount * nodeCount * 4);
  const weights = new Float32Array(tapCount * nodeCount * 4);
  for (let n = 0; n < nodeCount; n++) {
    for (let ch = 0; ch < 3; ch++) {
      const o = (n * 3 + ch) * area;
      let sum = 0;
      let largest = 0;
      for (let t = 0; t < tapCount; t++) {
        const bits = toHalfBits(kernels[o + index[t]]);
        half[(t * nodeCount + n) * 4 + ch] = bits;
        sum += fromHalfBits(bits);
        if (kernels[o + index[t]] > kernels[o + index[largest]]) largest = t;
      }
      // The largest tap absorbs the float16 rounding of the channel sum.
      const at = (largest * nodeCount + n) * 4 + ch;
      half[at] = toHalfBits(fromHalfBits(half[at]) + (1 - sum));
      for (let t = 0; t < tapCount; t++) weights[(t * nodeCount + n) * 4 + ch] = fromHalfBits(half[(t * nodeCount + n) * 4 + ch]);
    }
  }
  return { tapCount, taps: Int32Array.from(taps), weights, half };
}

// Bilinear field interpolation of the atlas at a source pixel: returns [i0, j0, tx, ty] with node (i0, j0) the top left of the cell.
// The pixel center (col + 0.5, row + 0.5) lies at f = (col + 0.5) / cols * (fieldCols - 1) node units, as kernels/psf.wgsl samples the 3D texture.
export function psfFieldCell(atlas, col, row) {
  const fx = ((col + 0.5) / atlas.cols) * (atlas.fieldCols - 1);
  const fy = ((row + 0.5) / atlas.rows) * (atlas.fieldRows - 1);
  const i0 = Math.min(atlas.fieldCols - 2, Math.max(0, Math.floor(fx)));
  const j0 = Math.min(atlas.fieldRows - 2, Math.max(0, Math.floor(fy)));
  return [i0, j0, fx - i0, fy - j0];
}

// Applies an atlas to an image {width, height, data: Float32Array RGB}, whose size must equal atlas.cols by atlas.rows.
// Uses the float16 rounded tap weights, as kernels/psf.wgsl does; `mix` defaults to atlas.mix and `edge` to atlas.edge.
// With edge "repeat" the source pixels within the kernel radius outside the frame take the value and the kernel of the nearest edge pixel.
// Returns {width, height, data: Float32Array RGB}.
export function applyPsf(image, atlas, mix = atlas.mix, edge = atlas.edge) {
  const { width, height, data } = image;
  if (width !== atlas.cols || height !== atlas.rows) throw new Error(`applyPsf: image is ${width} by ${height}, the atlas is for ${atlas.cols} by ${atlas.rows}`);
  const { fieldCols, tapCount, taps, weights } = atlas;
  const nodeCount = fieldCols * atlas.fieldRows;
  const blurred = new Float64Array(width * height * 3);
  let reach = 0;
  if (edge === 'repeat') for (let i = 0; i < taps.length; i++) reach = Math.max(reach, Math.abs(taps[i]));
  for (let row = -reach; row < height + reach; row++) {
    const sr = Math.min(height - 1, Math.max(0, row));
    for (let col = -reach; col < width + reach; col++) {
      const sc = Math.min(width - 1, Math.max(0, col));
      const s = (sr * width + sc) * 3;
      const r = data[s];
      const g = data[s + 1];
      const b = data[s + 2];
      if (r === 0 && g === 0 && b === 0) continue;
      const [i0, j0, tx, ty] = psfFieldCell(atlas, sc, sr);
      const n00 = j0 * fieldCols + i0;
      const n10 = n00 + 1;
      const n01 = n00 + fieldCols;
      const n11 = n01 + 1;
      const w00 = (1 - tx) * (1 - ty);
      const w10 = tx * (1 - ty);
      const w01 = (1 - tx) * ty;
      const w11 = tx * ty;
      for (let t = 0; t < tapCount; t++) {
        const dc = col + taps[2 * t];
        const dr = row + taps[2 * t + 1];
        if (dc < 0 || dc >= width || dr < 0 || dr >= height) continue;
        const base = t * nodeCount;
        const a = (base + n00) * 4;
        const bb = (base + n10) * 4;
        const c = (base + n01) * 4;
        const d = (base + n11) * 4;
        const o = (dr * width + dc) * 3;
        blurred[o] += r * (w00 * weights[a] + w10 * weights[bb] + w01 * weights[c] + w11 * weights[d]);
        blurred[o + 1] += g * (w00 * weights[a + 1] + w10 * weights[bb + 1] + w01 * weights[c + 1] + w11 * weights[d + 1]);
        blurred[o + 2] += b * (w00 * weights[a + 2] + w10 * weights[bb + 2] + w01 * weights[c + 2] + w11 * weights[d + 2]);
      }
    }
  }
  const out = new Float32Array(width * height * 3);
  for (let i = 0; i < out.length; i++) out[i] = (1 - mix) * data[i] + mix * blurred[i];
  return { width, height, data: out };
}

// Returns the cache key of the atlas inputs of a normalized rig at a pixel grid: everything buildPsfAtlas reads except lensBlur.enabled, lensBlur.mix, and lensBlur.edge.
export function psfAtlasKey(rig, cols = rig.sensor.cols, rows = rig.sensor.rows) {
  const surfaces = rig.lens.surfaces.map(({ coating, ...rest }) => rest);
  const { enabled, mix, edge, ...lb } = rig.lensBlur;
  void enabled;
  void mix;
  void edge;
  const s = rig.sensor;
  return JSON.stringify([surfaces, rig.iris, s.width, s.height, s.z, s.focusDistanceMm, cols, rows, rig.render.wavelengths, lb]);
}
