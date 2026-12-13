// Sensor stage: bloom and film halation, drawn after the lens.
// Pure module, no DOM, no fetch.
// kernels/sensor.wgsl evaluates the same kernels, and engine/lensed-gpu/src/stages/sensor_stage.rs draws them.
// Sensor reflection ghosts are not here: they are ghost paths that reflect at the sensor plane (core/trace.js encounterSurface, core/ghosts.js).
//
// Bloom.
// Bloom is driven by the image on the sensor, not by emitters: every pixel of the primary layer whose value exceeds sensor.bloom.threshold spreads the excess.
// The primary layer holds the plate, the relensed plate, or the emitter disks (render.primarySource), so in every mode the same pass applies to the same kind of data.
// Per pixel and channel the excess is e = max(0, v - threshold), and gain * e is spread with the bloom point spread function, so the bloom layer integrates to gain times the summed excess.
// The point spread function is the sum of an exponential core and a power law tail:
// P(r) = (1 - f) exp(-r / a) / (2 pi a^2) + f (n - 1) (n - 2) / (2 pi a^2) (1 + r / a)^(-n), each part integrating to 1 over the plane for n > 2.
// f = sensor.bloom.tailFraction and n = sensor.bloom.tailExponent.
// The exponential core models charge diffusion and crosstalk between neighboring photosites, whose spread falls off with distance (carrier diffusion: Seib 1974, IEEE Transactions on Electron Devices 21(3), 210; crosstalk in color CMOS sensors: Agranov, Berezin, and Tsai 2003, IEEE Transactions on Electron Devices 50(1), 4; blooming: Janesick 2001, "Scientific Charge-Coupled Devices", SPIE Press).
// The power law tail models light scattered in the microlens, filter, and cover glass stack, which gives point spread functions with power law wings (Racine 1996, PASP 108, 699) and veiling glare in cameras (McCann and Rizzi 2007, Journal of the Society for Information Display 15(9), 721; Talvala et al. 2007, ACM Transactions on Graphics 26(3)).
// The scale a grows with the log of the excess, so a source further over the threshold bleeds further:
// a = radiusPx * X / BLOOM_CORE_SCALES with X = 1 + log2(1 + E / T), E the Rec. 709 luminance of the pixel's excess and T the threshold (1 when the threshold is 0).
// X is 1 at the threshold and 1 + s for a pixel s stops over it, so radiusPx is BLOOM_CORE_SCALES core scales at the threshold, a radius that holds 80 percent of the core.
// The core is cut at BLOOM_CORE_REACH * a and the tail at BLOOM_TAIL_REACH * a, and each is renormalized to its support.
//
// Bloom tiles.
// The excess is gathered into square tiles, and each tile with any excess spreads its summed excess from its centroid, weighted by excess luminance, with the extent X averaged over its pixels with the same weights.
// Tiles come in BLOOM_TILE_LEVELS sizes, BLOOM_TILE * 2^l sensor pixels for level l, and a pixel goes to the level l = floor(log2(a / BLOOM_TILE)), clamped to the levels, of its own core scale a.
// A tile is then at most the core scale of its pixels (or BLOOM_TILE), so the cost of a source is about proportional to its area whatever its brightness.
// The core is drawn at sensor resolution and the tail into a layer BLOOM_TAIL_DOWNSAMPLE times coarser on each axis, which is upsampled bilinearly into the bloom layer.
// A layer pixel takes the mean of the point spread function over its area, from n by n midpoint samples with n = min(BLOOM_MAX_SUBSAMPLES, ceil(4 * pixel / a)), so pixel sums match the integral when a is near a pixel.
// Bloom that falls outside the frame is lost.
//
// Halation.
// In color film, light that passes through the emulsion is reflected at the back of the film base and returns into the red sensitive layer, the layer nearest the base, which records a red halo around bright sources (Mees and James, "The Theory of the Photographic Process", 3rd ed., Macmillan 1966, on halation and antihalation layers).
// The model treats the light leaving the emulsion at a point as Lambertian and the back of the base, at depth t, as a plane mirror.
// The returning light then comes from a virtual Lambertian point at depth 2 t, and the irradiance at distance r on the emulsion is proportional to cos^2(theta) / d^2 with d^2 = (2 t)^2 + r^2 and cos(theta) = 2 t / d (cosine and inverse square laws, McCluney, "Introduction to Radiometry and Photometry", Artech House 1994).
// With h = 2 t this is H(r) = h^2 / (pi (h^2 + r^2)^2), which integrates to 1 over the plane; half of it lies within r = h.
// h = sensor.halation.radiusPx pixels.
// Total internal reflection at the back of the base past the critical angle, which adds a ring, is not modeled.
// Per channel the halation energy is gain * tint * k * L, drawn per emitter.
//
// Emitter size.
// An emitter of angular radius a images to a disk of radius rho = efl * tan(a), as the primary image footprint in host/web/gpu/renderer.js.
// The drawn halation kernel is the point kernel convolved with the uniform disk: V(r) = 1 / (pi rho^2) * integral from 0 to rho of t * Phi(r, t) dt.
// Phi(r, t) is the point kernel integrated around the circle of radius t about the disk center, in closed form:
// Phi = 2 h^2 A / (A^2 - B^2)^(3/2) with A = h^2 + r^2 + t^2 and B = 2 r t, from the integral of 1 / (A - B cos(phi))^2 over phi, which is 2 pi A / (A^2 - B^2)^(3/2), the derivative with respect to A of minus the integral of 1 / (A - B cos(phi)), 2 pi / sqrt(A^2 - B^2).
// The t integral uses the substitution t = r + scale * sinh(v), which concentrates samples where t is near r, and the composite Simpson rule with DISK_STEPS intervals.
// A disk smaller than POINT_DISK times the kernel scale is drawn as a point.
// The halation kernel is cut at HALATION_REACH * h beyond the disk and renormalized to that support by (1 + HALATION_REACH^2) / HALATION_REACH^2.
//
// Energy.
// k = omega * cos(theta) * efl^2 is the emitter's energy per unit radiance in the renderer's pixel value units times mm^2, as emitterEnergy in core/glare.js: omega = 2 pi (1 - cos a), or the solid angle of one sensor pixel when a is 0.
// The lens transmission is taken as 1, as for the glare.
// A halation splat is drawn only when the emitter's direct path chief ray reaches the sensor (chiefRayImage in core/starburst.js) and its image disk overlaps the sensor rectangle.
// The primary image is not reduced by the light that blooms or halates.

import { AUTO_FOCUS_LAMBDA_NM } from './rig.js';
import { paraxialTrace } from './sensor.js';
import { chiefRayImage, deliveredShare } from './starburst.js';
import { REC709_LUMA } from './color.js';

// Halation splat kind, as SPLAT_HALATION in kernels/sensor.wgsl.
export const SPLAT_HALATION = 1;

// The halation kernel reaches this many h beyond the emitter's image disk.
export const HALATION_REACH = 16;

// Simpson intervals of the disk integral.
export const DISK_STEPS = 32;

// A disk with radius below this fraction of the kernel scale is drawn as a point, which changes the kernel by at most 0.04 percent.
export const POINT_DISK = 0.02;

// Side of the smallest bloom tile in sensor pixels.
export const BLOOM_TILE = 2;

// Number of bloom tile sizes, each twice the previous.
export const BLOOM_TILE_LEVELS = 5;

// sensor.bloom.radiusPx is this many core scales a at the threshold.
export const BLOOM_CORE_SCALES = 3;

// The bloom core is cut at this many a, inside which 1 - 11 exp(-10), 99.95 percent, of it lies.
export const BLOOM_CORE_REACH = 10;

// The bloom tail is cut at this many a, inside which 94 percent of its plane integral lies for n = 3.
export const BLOOM_TAIL_REACH = 32;

// The tail layer is this many times coarser than the sensor on each axis.
export const BLOOM_TAIL_DOWNSAMPLE = 4;

// Largest number of midpoint samples per axis of a layer pixel.
export const BLOOM_MAX_SUBSAMPLES = 8;

// Returns the extent factor X = 1 + log2(1 + E / T) of a pixel with excess luminance E over the threshold T, with T taken as 1 when it is 0.
export function bloomExtent(excessLuminance, threshold) {
  const t = threshold > 0 ? threshold : 1;
  return 1 + Math.log2(1 + Math.max(0, excessLuminance) / t);
}

// Returns the core scale a in sensor pixels for an extent factor X.
export function bloomCoreScale(radiusPx, extent) {
  return (radiusPx * extent) / BLOOM_CORE_SCALES;
}

// Fraction of the tail (n - 1) (n - 2) (1 + u)^(-n) / (2 pi), integrated over the plane, that lies beyond u = r / a.
function bloomTailBeyond(u, n) {
  return (n - 1) * Math.pow(1 + u, 2 - n) - (n - 2) * Math.pow(1 + u, 1 - n);
}

// Returns the exponential core at distance r, per pixel^2, renormalized to its support.
export function bloomCoreDensity(r, a) {
  if (!(r < BLOOM_CORE_REACH * a)) return 0;
  const inside = 1 - (1 + BLOOM_CORE_REACH) * Math.exp(-BLOOM_CORE_REACH);
  return Math.exp(-r / a) / (2 * Math.PI * a * a * inside);
}

// Returns the power law tail at distance r, per pixel^2, renormalized to its support.
export function bloomTailDensity(r, a, n) {
  if (!(r < BLOOM_TAIL_REACH * a)) return 0;
  const inside = 1 - bloomTailBeyond(BLOOM_TAIL_REACH, n);
  return ((n - 1) * (n - 2) * Math.pow(1 + r / a, -n)) / (2 * Math.PI * a * a * inside);
}

// Returns the bloom point spread function at distance r in pixels for core scale a, per pixel^2: (1 - f) core + f tail.
export function bloomDensity(r, a, bloom) {
  const f = bloom.tailFraction;
  return (1 - f) * bloomCoreDensity(r, a) + f * bloomTailDensity(r, a, bloom.tailExponent);
}

// Returns the tile level of a pixel with core scale a.
function bloomTileLevel(a) {
  return Math.min(BLOOM_TILE_LEVELS - 1, Math.max(0, Math.floor(Math.log2(a / BLOOM_TILE))));
}

// Returns the midpoint samples per axis of a layer pixel of `pixel` sensor pixels for core scale a.
function bloomSubsamples(a, pixel) {
  return Math.min(BLOOM_MAX_SUBSAMPLES, Math.max(1, Math.ceil((4 * pixel) / a)));
}

// Gathers the excess of a sensor resolution image into bloom tiles, as bloomTiles in kernels/sensor.wgsl.
// `image` is {width, height, data} with RGB per pixel, row 0 at the top, in pixel value units.
// Returns [{x, y, extent, energy: [r, g, b]}]: the centroid in sensor pixels (pixel centers at i + 0.5), the extent factor X, and gain times the summed excess in pixel value units times pixel^2.
export function bloomTiles(image, bloom) {
  const { width, height, data } = image;
  const tiles = [];
  for (let level = 0; level < BLOOM_TILE_LEVELS; level++) {
    const side = BLOOM_TILE * 2 ** level;
    for (let ty = 0; ty < height; ty += side) {
      for (let tx = 0; tx < width; tx += side) {
        const energy = [0, 0, 0];
        let weight = 0;
        let sx = 0;
        let sy = 0;
        let sX = 0;
        for (let y = ty; y < Math.min(height, ty + side); y++) {
          for (let x = tx; x < Math.min(width, tx + side); x++) {
            const o = (y * width + x) * 3;
            const e = [0, 1, 2].map((c) => Math.max(0, data[o + c] - bloom.threshold));
            const lum = REC709_LUMA[0] * e[0] + REC709_LUMA[1] * e[1] + REC709_LUMA[2] * e[2];
            if (!(lum > 0)) continue;
            const X = bloomExtent(lum, bloom.threshold);
            if (bloomTileLevel(bloomCoreScale(bloom.radiusPx, X)) !== level) continue;
            for (let c = 0; c < 3; c++) energy[c] += e[c];
            weight += lum;
            sx += lum * (x + 0.5);
            sy += lum * (y + 0.5);
            sX += lum * X;
          }
        }
        if (!(weight > 0)) continue;
        tiles.push({ x: sx / weight, y: sy / weight, extent: sX / weight, energy: energy.map((v) => bloom.gain * v) });
      }
    }
  }
  return tiles;
}

// Draws one part of the bloom of `tiles` into a layer of cols by rows pixels, each `pixel` sensor pixels on a side, as fsBloom in kernels/sensor.wgsl.
// `part` is 'core' or 'tail'; the result is RGB per layer pixel in pixel value units.
export function bloomPartLayer(tiles, bloom, part, pixel, cols, rows) {
  const out = new Float32Array(cols * rows * 3);
  const f = part === 'core' ? 1 - bloom.tailFraction : bloom.tailFraction;
  if (!(f > 0)) return out;
  for (const t of tiles) {
    const a = bloomCoreScale(bloom.radiusPx, t.extent);
    const reach = (part === 'core' ? BLOOM_CORE_REACH : BLOOM_TAIL_REACH) * a + pixel;
    const n = bloomSubsamples(a, pixel);
    const c0 = Math.max(0, Math.floor((t.x - reach) / pixel));
    const c1 = Math.min(cols - 1, Math.floor((t.x + reach) / pixel));
    const r0 = Math.max(0, Math.floor((t.y - reach) / pixel));
    const r1 = Math.min(rows - 1, Math.floor((t.y + reach) / pixel));
    for (let row = r0; row <= r1; row++) {
      for (let col = c0; col <= c1; col++) {
        let sum = 0;
        for (let j = 0; j < n; j++) {
          for (let i = 0; i < n; i++) {
            const px = (col + (i + 0.5) / n) * pixel;
            const py = (row + (j + 0.5) / n) * pixel;
            const r = Math.hypot(px - t.x, py - t.y);
            sum += part === 'core' ? bloomCoreDensity(r, a) : bloomTailDensity(r, a, bloom.tailExponent);
          }
        }
        const v = (f * sum) / (n * n);
        const o = (row * cols + col) * 3;
        for (let c = 0; c < 3; c++) out[o + c] += t.energy[c] * v;
      }
    }
  }
  return out;
}

// Bilinear sample of a layer of `pixel` sensor pixels per texel at sensor position (px, py), with clamp to edge, as fsUpsample in kernels/sensor.wgsl.
export function bloomUpsample(layer, cols, rows, pixel, px, py) {
  const tx = px / pixel - 0.5;
  const ty = py / pixel - 0.5;
  const bx = Math.floor(tx);
  const by = Math.floor(ty);
  const fx = tx - bx;
  const fy = ty - by;
  const cx = (x) => Math.min(cols - 1, Math.max(0, x));
  const cy = (y) => Math.min(rows - 1, Math.max(0, y));
  const out = [0, 0, 0];
  const taps = [[bx, by, (1 - fx) * (1 - fy)], [bx + 1, by, fx * (1 - fy)], [bx, by + 1, (1 - fx) * fy], [bx + 1, by + 1, fx * fy]];
  for (const [x, y, w] of taps) {
    const o = (cy(y) * cols + cx(x)) * 3;
    for (let c = 0; c < 3; c++) out[c] += w * layer[o + c];
  }
  return out;
}

// Returns the bloom layer of a sensor resolution image: the core at sensor resolution plus the tail drawn BLOOM_TAIL_DOWNSAMPLE times coarser and upsampled.
// Result: {data (RGB per pixel), tiles}; this is the CPU reference of the bloom of kernels/sensor.wgsl.
export function bloomLayer(image, bloom) {
  const { width, height } = image;
  const tiles = bloomTiles(image, bloom);
  const out = bloomPartLayer(tiles, bloom, 'core', 1, width, height);
  const d = BLOOM_TAIL_DOWNSAMPLE;
  const tc = Math.ceil(width / d);
  const tr = Math.ceil(height / d);
  const tail = bloomPartLayer(tiles, bloom, 'tail', d, tc, tr);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const v = bloomUpsample(tail, tc, tr, d, x + 0.5, y + 0.5);
      const o = (y * width + x) * 3;
      for (let c = 0; c < 3; c++) out[o + c] += v[c];
    }
  }
  return { data: out, tiles };
}

// Returns the halation point kernel at distance r mm, per mm^2, before renormalization to its support.
function pointDensity(r, scale) {
  const s2 = scale * scale;
  const d = s2 + r * r;
  return s2 / (Math.PI * d * d);
}

// Returns Phi(r, t), the halation point kernel integrated over the circle of radius t about a point at distance r.
function ringDensity(r, t, scale) {
  const s2 = scale * scale;
  const a = s2 + r * r + t * t;
  const m = s2 + (r - t) * (r - t);
  const p = s2 + (r + t) * (r + t);
  return (2 * s2 * a) / Math.pow(m * p, 1.5);
}

// Returns the renormalization of the halation point kernel to its support.
function supportNorm() {
  return (1 + HALATION_REACH * HALATION_REACH) / (HALATION_REACH * HALATION_REACH);
}

// Returns the support radius in mm of a halation splat with kernel scale `scale` and image disk radius `rho`.
function supportRadius(scale, rho) {
  return rho + HALATION_REACH * scale;
}

// Returns the drawn kernel of a halation splat at distance r mm from its center, as a fraction of its energy per mm^2.
// `splat` holds {scale, rho, support, norm}; kernels/sensor.wgsl evaluates the same expression.
export function splatDensity(splat, r) {
  if (!(r < splat.support)) return 0;
  const { scale, rho } = splat;
  if (rho <= POINT_DISK * scale) return splat.norm * pointDensity(r, scale);
  const v0 = Math.asinh(-r / scale);
  const v1 = Math.asinh((rho - r) / scale);
  const dv = (v1 - v0) / DISK_STEPS;
  let sum = 0;
  for (let i = 0; i <= DISK_STEPS; i++) {
    const v = v0 + i * dv;
    const t = Math.max(0, r + scale * Math.sinh(v));
    const w = i === 0 || i === DISK_STEPS ? 1 : (i % 2 ? 4 : 2);
    sum += w * t * ringDensity(r, t, scale) * scale * Math.cosh(v);
  }
  return (splat.norm * sum * dv) / (3 * Math.PI * rho * rho);
}

// Sensor stage geometry of a normalized rig for a layer of cols by rows pixels over the sensor.
// Returns {efl, pixelMm, halationScale}: the pixel size is the geometric mean of its width and height, and halationScale is h in mm.
export function sensorStageGeometry(rig, cols = rig.sensor.cols, rows = rig.sensor.rows) {
  const s = rig.sensor;
  const efl = Math.abs(paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM).efl);
  const pixelMm = Math.sqrt((s.width / cols) * (s.height / rows));
  return { efl, pixelMm, halationScale: s.halation.radiusPx * pixelMm };
}

function normalize3(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return l > 0 ? [v[0] / l, v[1] / l, v[2] / l] : [0, 0, -1];
}

// Returns k = omega * cos(theta) * efl^2 for an emitter, or 0 for an emitter behind the lens.
export function emitterFactor(rig, emitter, efl) {
  const dir = normalize3(emitter.dir);
  if (!(dir[2] < 0)) return 0;
  const s = rig.sensor;
  const pixelArea = (s.width / s.cols) * (s.height / s.rows);
  const a = emitter.angularRadius > 0 ? emitter.angularRadius : 0;
  const omega = a > 0 ? 2 * Math.PI * (1 - Math.cos(a)) : pixelArea / (efl * efl);
  return omega * -dir[2] * efl * efl;
}

// Returns the halation splats of a normalized rig for an emitter list, for a layer of cols by rows pixels.
// Result: {halation: [splat], geometry}, each splat {kind, x, y, rho, scale, support, norm, color: [r, g, b]}.
// The drawn value at a point is color times splatDensity there, in the renderer's pixel value units.
// When sensor.halation is not enabled there are no splats.
// A splat carries the light the source puts on the sensor near its image: the share its direct path delivers (deliveredShare in core/starburst.js) times `transmitted`, the share the lens contamination lets through, or all of it for a source the plate holds (`plateLoaded` with render.primarySource other than "emitters" and a source with pixelCount or carried).
export function sensorStageSplats(rig, emitters, cols = rig.sensor.cols, rows = rig.sensor.rows, { plateLoaded = false, transmitted = 1 } = {}) {
  const delivered = new Map();
  const geo = sensorStageGeometry(rig, cols, rows);
  const s = rig.sensor;
  const halation = [];
  if (!s.halation.enabled) return { halation, geometry: geo };
  const hw = 0.5 * s.width;
  const hh = 0.5 * s.height;
  const ha = s.halation;
  for (const e of emitters) {
    const radiance = e.radiance || [0, 0, 0];
    if (radiance[0] <= 0 && radiance[1] <= 0 && radiance[2] <= 0) continue;
    const k = emitterFactor(rig, e, geo.efl);
    if (!(k > 0)) continue;
    const hit = chiefRayImage(rig, e, AUTO_FOCUS_LAMBDA_NM);
    if (!hit || !Number.isFinite(hit.x) || !Number.isFinite(hit.y)) continue;
    const a = e.angularRadius > 0 ? e.angularRadius : 0;
    const rho = geo.efl * Math.tan(a);
    if (Math.abs(hit.x) - rho > hw || Math.abs(hit.y) - rho > hh) continue;
    const held = plateLoaded && rig.render.primarySource !== 'emitters' && ((e.pixelCount > 0) || !!e.carried);
    const share = held ? 1 : deliveredShare(rig, e, delivered) * transmitted;
    const color = radiance.map((L, c) => ha.gain * ha.tint[c] * share * k * Math.max(0, L));
    if (color.some((c) => c > 0)) {
      halation.push({
        kind: SPLAT_HALATION, x: hit.x, y: hit.y, rho, scale: geo.halationScale,
        support: supportRadius(geo.halationScale, rho), norm: supportNorm(), color,
      });
    }
  }
  return { halation, geometry: geo };
}
