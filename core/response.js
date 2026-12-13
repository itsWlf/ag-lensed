// Sensor and film response: what a camera does to the light that reaches the sensor, applied to the linear sum of every layer at sensor resolution.
// Pure module, no DOM, no fetch.
// kernels/response.wgsl implements the same mechanism, and engine/lensed-gpu/src/stages/response.rs draws it.
//
// Stages, in order, each optional with its own rig section.
// 1. Optical low pass filter (sensor.olpf): the four spot filter of two birefringent plates, which replaces the image by the mean of four copies shifted by (+-d/2, +-d/2) pixels with d = spacingPx (Greivenkamp 1990, "Color dependent optical prefilter for the suppression of aliasing artifacts", Applied Optics 29(5), 676).
// Its transfer is cos(pi d fx) cos(pi d fy), which is zero at the Nyquist frequency for d = 1.
// Each copy is a bilinear sample of the pixel image with clamp to edge.
// 2. Color filter array (sensor.mosaic): each photosite records one channel of a 2 by 2 Bayer pattern (Bayer 1976, US 3,971,065), with the filters taken equal to the working primaries.
// 3. Photosite (sensor.photosite, sensor.noise): a linear value v becomes mu = v * electronsPerUnit electrons.
// Noise follows the Poissonian Gaussian model (Foi, Trimeche, Katkovnik, Egiazarian 2008, "Practical Poissonian-Gaussian noise modeling and fitting for single-image raw-data", IEEE Transactions on Image Processing 17(10), 1737) and the EMVA 1288 sensor model (EMVA Standard 1288, release 4.0, 2021).
// Photon shot noise draws the electron count from a Poisson distribution of mean mu, read noise adds a Gaussian of readElectrons, and the fixed pattern adds a Gaussian offset per row (rowElectrons) and per column (columnElectrons) and a Gaussian gain error per photosite of standard deviation prnu (photo response nonuniformity).
// The fixed pattern is drawn from sensor.noise.seed alone, so it is the same in every frame; shot and read noise are drawn from the seed and the frame number.
// The noise gain scales the difference between the noisy and the noise free electron count.
// 4. Full well (sensor.highlights.clip): each photosite is clipped at fullWellElectrons, after the noise, so a clipped photosite reads full well.
// Values below zero are kept, as in raw data with the black level subtracted.
// 5. Demosaic (sensor.mosaic.demosaic): bilinear interpolation, the gradient corrected linear interpolation of Malvar, He, and Cutler 2004 ("High-quality linear interpolation for demosaicing of Bayer-patterned color images", IEEE ICASSP 2004, iii-485), or adaptive homogeneity directed interpolation (Hirakawa and Parks 2005, "Adaptive homogeneity-directed demosaicing algorithm", IEEE Transactions on Image Processing 14(3), 360), with reflection about the edge photosites so the pattern phase is kept at the frame edges.
// Bilinear and Malvar are linear; all three reproduce a flat field of any color exactly.
// AHD, in the form of Coffin's dcraw (ahd_interpolate): green at a red or blue photosite is interpolated along the row and along the column, each (2 (g- + c + g+) - c-- - c++) / 4 clamped to its two green neighbors; red and blue follow each green from the color differences of the neighbors that hold them.
// Both candidates go to CIELAB (Rec. 709 primaries, D65 white, CIE 15:2004); the homogeneity of a candidate at a pixel is how many of its four neighbors lie within epsL in lightness and epsAB in squared chroma, with epsL the smaller of the larger row difference of the row candidate and the larger column difference of the column candidate, and epsAB the same for chroma.
// The pixel takes the candidate whose homogeneity summed over its 3 by 3 neighborhood is larger, and the mean of the two on a tie, so it interpolates along an edge and not across it.
// 6. Highlight desaturation (sensor.highlights.desaturation): where the largest channel nears the clip value fullWellElectrons / electronsPerUnit, the pixel is blended toward that largest channel, so clipped highlights go to white instead of shifting hue, as raw converters do when they clip highlights to white (Coffin, dcraw, option -H 0).
// The blend weight is desaturation * smoothstep(desaturationStart, 1, max / clip).
// 7. Film grain (sensor.grain), see below.
// 8. Shoulder (sensor.highlights.shoulder): per channel, values above shoulderStart s roll off toward shoulderWhite w as s + (w - s) (1 - exp(-(v - s) / (w - s))), which has slope 1 at s and never reaches w.
// Values below s are unchanged, so the output stays linear scene referred below the shoulder and is never display encoded.
//
// Film grain.
// The emulsion layer of channel c is a Boolean model of opaque disks of radius radiusUm[c] whose centers form a Poisson process (Newson, Delon, Galerne 2017, "A Stochastic Film Grain Model for Resolution-Independent Rendering", Computer Graphics Forum 36(8), 684).
// With grain intensity lambda the covered fraction is u = 1 - exp(-lambda pi r^2), and the density is D = -log10(1 - u), proportional to the grain count (Nutting 1913, Philosophical Magazine 26, 423).
// Exposure sets the density through the characteristic curve D = fogDensity + gamma log10(1 + v / toe) for v >= 0.
// A pixel integrates the covered fraction over its area p by p on the film, p the pixel pitch of the sensor in micrometers, so grains scale with the film format.
// The covariance of the Boolean model at offset tau is q^2 (q^(-beta(tau)) - 1) with q = 1 - u and beta the overlap area of two disks at distance tau over pi r^2 (Newson et al. 2017, section 3; Matheron 1975, "Random Sets and Integral Geometry").
// The pixel variance of the covered fraction is then q^2 F(D)^2 with F(D)^2 = integral of (10^(beta D) - 1) T(tau), T the autocorrelation of the pixel box, which for grains small against a pixel is Selwyn's law sigma_D^2 = 0.434 D a / A (Selwyn 1935, Photographic Journal 75, 571).
// The grain is rendered as a Gaussian field with this variance per pixel and the correlation of horizontally or vertically adjacent pixels, rho(D) = integral of (10^(beta D) - 1) T(tau - p) / F(D)^2.
// This keeps the first and second order statistics of the Boolean model at the pixel scale and drops its higher moments, which the central limit theorem removes when many grains fall in a pixel.
// Unit white noise w per pixel and channel is filtered with the separable kernel [t, 1, t] / sqrt(1 + 2 t^2) on each axis, t chosen so the adjacent correlation 2 t / (1 + 2 t^2) equals rho, capped at GRAIN_MAX_CORRELATION.
// The kernel taps of a pixel come from its own density.
// The covered fraction is carried back to the linear value through the characteristic curve to first order: dv = (toe + v) du / (gamma q), so the grain has zero mean and standard deviation gain (toe + v) F(D) / gamma.
// F and rho are tabulated per layer over D in [0, GRAIN_MAX_DENSITY] at GRAIN_TABLE_SIZE points by midpoint integration on a GRAIN_GRID by GRAIN_GRID grid over the disk overlap support, and interpolated linearly; densities above GRAIN_MAX_DENSITY use the last entry.
//
// Layers.
// A is the response without noise and grain, B adds the noise, and C adds the grain to B.
// The stage returns image = C, response = A - source, noise = B - A, and grain = C - B, so source + response + noise + grain = image and each part can be exported, removed, or regenerated from its seed on its own.
//
// Random numbers.
// Every draw is a pure function of (seed, frame, stream, x, y) through the integer hash lowbias32 (Wellons 2018, "Prospecting for Hash Functions", nullprogram.com), so a frame is the same whenever it is drawn and the CPU and GPU draw the same numbers.
// A uniform is ((h >> 9) + 0.5) / 2^23, in (0, 1) and exact in float32.
// A normal is the Box-Muller transform of two uniforms of different streams (Box and Muller 1958, Annals of Mathematical Statistics 29(2), 610).
// A Poisson count of mean mu <= POISSON_EXACT_MAX is the inverse of its distribution function at one uniform; above it, mu + sqrt(mu) z with z normal, whose variance is mu.

// Patterns of sensor.mosaic.pattern, read left to right and top to bottom over the 2 by 2 cell whose top left photosite is at column 0, row 0.
export const MOSAIC_PATTERNS = ['rggb', 'bggr', 'grbg', 'gbrg'];

// Methods of sensor.mosaic.demosaic.
export const DEMOSAIC_METHODS = ['bilinear', 'malvar', 'ahd'];

// Largest Poisson mean drawn exactly by inversion; larger means use the normal approximation.
export const POISSON_EXACT_MAX = 32;

// Largest number of inversion steps, which reaches past mu + 16 sqrt(mu) for mu <= POISSON_EXACT_MAX.
export const POISSON_MAX_STEPS = 128;

// Entries of the grain table per layer, over density 0 to GRAIN_MAX_DENSITY.
export const GRAIN_TABLE_SIZE = 65;

// Largest density of the grain table.
export const GRAIN_MAX_DENSITY = 4;

// Midpoints per axis of the grain covariance integral.
export const GRAIN_GRID = 64;

// Largest adjacent pixel correlation the separable three tap kernel can give is 1 / sqrt(2); the grain uses at most this.
export const GRAIN_MAX_CORRELATION = 0.7;

// Random streams, as STREAM_* in kernels/response.wgsl; channel c adds c.
export const STREAM = {
  shot: 0, shotNormal: 3, read: 6, readNormal: 9, grain: 12, grainNormal: 15,
  prnu: 64, prnuNormal: 67, row: 70, rowNormal: 71, column: 72, columnNormal: 73,
};

// Bits of ResponseParams.flags in kernels/response.wgsl.
export const FLAG = { olpf: 1, mosaic: 2, noise: 4, shot: 8, clip: 16, highlights: 32, shoulder: 64, grain: 128, malvar: 256, ahd: 512 };

const LN10 = Math.log(10);

// The lowbias32 integer hash of Wellons 2018, on unsigned 32 bit integers.
export function lowbias32(v) {
  let x = v >>> 0;
  x ^= x >>> 16;
  x = Math.imul(x, 0x7feb352d) >>> 0;
  x ^= x >>> 15;
  x = Math.imul(x, 0x846ca68b) >>> 0;
  x ^= x >>> 16;
  return x >>> 0;
}

// Returns the hash of (seed, frame, stream, x, y), each taken as an unsigned 32 bit integer.
export function rngHash(seed, frame, stream, x, y) {
  let h = lowbias32(x >>> 0);
  h = lowbias32((y >>> 0) ^ h);
  h = lowbias32((stream >>> 0) ^ h);
  h = lowbias32((frame >>> 0) ^ h);
  return lowbias32((seed >>> 0) ^ h);
}

// Returns a uniform number in (0, 1) from a hash.
export function hashUniform(h) {
  return ((h >>> 9) + 0.5) / 8388608;
}

// Returns the Box-Muller normal of two uniforms.
export function boxMuller(u1, u2) {
  return Math.sqrt(-2 * Math.log(u1)) * Math.cos(2 * Math.PI * u2);
}

// Returns a normal number for (seed, frame, x, y) from the uniforms of streams a and b.
export function rngNormal(seed, frame, a, b, x, y) {
  return boxMuller(hashUniform(rngHash(seed, frame, a, x, y)), hashUniform(rngHash(seed, frame, b, x, y)));
}

// Returns the frame number as the unsigned 32 bit word the random streams use.
function frameWord(frame) {
  return (Math.floor(Number(frame) || 0) | 0) >>> 0;
}

// Returns a Poisson count of mean mu >= 0 from a uniform u, or mu + sqrt(mu) z above POISSON_EXACT_MAX.
export function poissonSample(mu, u, z) {
  if (!(mu > 0)) return 0;
  if (mu > POISSON_EXACT_MAX) return mu + Math.sqrt(mu) * z;
  let k = 0;
  let p = Math.exp(-mu);
  let F = p;
  while (u > F && k < POISSON_MAX_STEPS) {
    k += 1;
    p *= mu / k;
    F += p;
  }
  return k;
}

// Returns the channel index of each site of a pattern, packed two bits per site at bit 2 * ((row & 1) * 2 + (col & 1)).
export function packPattern(pattern) {
  const index = { r: 0, g: 1, b: 2 };
  let packed = 0;
  for (let s = 0; s < 4; s++) packed |= index[pattern[s]] << (2 * s);
  return packed;
}

// Returns the channel a photosite at (x, y) records.
export function siteChannel(packed, x, y) {
  return (packed >>> (2 * ((y & 1) * 2 + (x & 1)))) & 3;
}

// Returns the index i reflected about the edge photosites into [0, n - 1]: -1 is 1 and n is n - 2, which keeps the parity of the pattern.
function reflect101(i, n) {
  if (n === 1) return 0;
  let j = i < 0 ? -i : i;
  if (j >= n) j = 2 * (n - 1) - j;
  return Math.min(n - 1, Math.max(0, j));
}

// Returns true when any part of the response is enabled.
export function responseActive(rig) {
  const s = rig.sensor;
  return !!(s.olpf.enabled || s.mosaic.enabled || s.noise.enabled || s.grain.enabled || s.highlights.enabled);
}

// Returns the response parameters of a normalized rig for a frame, with floats rounded to float32 as the GPU uniform holds them.
// Layout and meaning follow ResponseParams in kernels/response.wgsl.
export function responseParams(rig, frame, cols = rig.sensor.cols, rows = rig.sensor.rows) {
  const s = rig.sensor;
  const f = Math.fround;
  const ps = s.photosite;
  const n = s.noise;
  const g = s.grain;
  const h = s.highlights;
  let flags = 0;
  if (s.olpf.enabled) flags |= FLAG.olpf;
  if (s.mosaic.enabled) flags |= FLAG.mosaic;
  if (s.mosaic.demosaic === 'malvar') flags |= FLAG.malvar;
  if (s.mosaic.demosaic === 'ahd') flags |= FLAG.ahd;
  if (n.enabled) flags |= FLAG.noise;
  if (n.shot) flags |= FLAG.shot;
  if (h.enabled) flags |= FLAG.highlights;
  if (h.enabled && h.clip) flags |= FLAG.clip;
  if (h.enabled && h.shoulder) flags |= FLAG.shoulder;
  if (g.enabled) flags |= FLAG.grain;
  return {
    cols, rows, flags,
    pattern: packPattern(s.mosaic.pattern),
    noiseSeed: n.seed >>> 0,
    grainSeed: g.seed >>> 0,
    frame: frameWord(frame),
    olpfHalf: f(0.5 * s.olpf.spacingPx),
    electronsPerUnit: f(ps.electronsPerUnit),
    fullWell: f(ps.fullWellElectrons),
    clipValue: f(ps.fullWellElectrons / ps.electronsPerUnit),
    readNoise: f(n.readElectrons),
    rowNoise: f(n.rowElectrons),
    columnNoise: f(n.columnElectrons),
    prnu: f(n.prnu),
    noiseGain: f(n.gain),
    desaturation: f(h.desaturation),
    desaturationStart: f(h.desaturationStart),
    shoulderStart: f(h.shoulderStart),
    shoulderWhite: f(h.shoulderWhite),
    grainGain: f(g.gain),
    grainGamma: f(g.gamma),
    grainFog: f(g.fogDensity),
    grainToe: f(g.toe),
  };
}

// Pixel pitch in micrometers of a layer of cols by rows pixels over the sensor, the geometric mean of its width and height.
function pixelPitchUm(rig, cols = rig.sensor.cols, rows = rig.sensor.rows) {
  const s = rig.sensor;
  return 1000 * Math.sqrt((s.width / cols) * (s.height / rows));
}

// Returns the overlap area of two disks of radius 1 at distance d, over pi.
export function diskOverlap(d) {
  if (!(d < 2)) return 0;
  const h = d / 2;
  return (2 / Math.PI) * (Math.acos(h) - h * Math.sqrt(1 - h * h));
}

// Returns {F, rho} of a layer of grain radius R pixels at each density in `densities`: the pixel standard deviation of the covered fraction over q, and the adjacent pixel correlation.
export function grainMoments(R, densities) {
  const M = GRAIN_GRID;
  const step = (4 * R) / M;
  const tri = (s) => Math.max(0, 1 - Math.abs(s));
  const beta = [];
  const t0 = [];
  const t1 = [];
  for (let j = 0; j < M; j++) {
    const ty = -2 * R + (j + 0.5) * step;
    for (let i = 0; i < M; i++) {
      const tx = -2 * R + (i + 0.5) * step;
      const b = diskOverlap(Math.hypot(tx, ty) / R);
      if (!(b > 0)) continue;
      beta.push(b);
      t0.push(tri(tx) * tri(ty) * step * step);
      t1.push(tri(tx - 1) * tri(ty) * step * step);
    }
  }
  return densities.map((D) => {
    const d = Math.max(D, 1e-6);
    let v0 = 0;
    let v1 = 0;
    for (let k = 0; k < beta.length; k++) {
      const c = Math.expm1(beta[k] * d * LN10);
      v0 += c * t0[k];
      v1 += c * t1[k];
    }
    return { F: D > 0 ? Math.sqrt(v0) : 0, rho: v0 > 0 ? v1 / v0 : 0 };
  });
}

// Returns the tap t of the kernel [t, 1, t] whose adjacent correlation 2 t / (1 + 2 t^2) is rho, with rho capped at GRAIN_MAX_CORRELATION.
function grainTap(rho) {
  const r = Math.min(GRAIN_MAX_CORRELATION, Math.max(0, rho));
  return r > 0 ? (1 - Math.sqrt(1 - 2 * r * r)) / (2 * r) : 0;
}

// Returns the cache key of the grain table of a rig.
export function grainTableKey(rig, cols = rig.sensor.cols, rows = rig.sensor.rows) {
  return JSON.stringify([rig.sensor.grain.radiusUm, pixelPitchUm(rig, cols, rows)]);
}

// Builds the grain table of a normalized rig: per layer c and entry i at density i * GRAIN_MAX_DENSITY / (GRAIN_TABLE_SIZE - 1), F at 2 (c * GRAIN_TABLE_SIZE + i) and the kernel tap t after it, as float32.
// Returns {key, data, radiusPx}.
export function grainTable(rig, cols = rig.sensor.cols, rows = rig.sensor.rows) {
  const pitch = pixelPitchUm(rig, cols, rows);
  const densities = Array.from({ length: GRAIN_TABLE_SIZE }, (_, i) => (i * GRAIN_MAX_DENSITY) / (GRAIN_TABLE_SIZE - 1));
  const data = new Float32Array(3 * GRAIN_TABLE_SIZE * 2);
  const radiusPx = rig.sensor.grain.radiusUm.map((r) => r / pitch);
  radiusPx.forEach((R, c) => {
    grainMoments(R, densities).forEach((m, i) => {
      data[2 * (c * GRAIN_TABLE_SIZE + i)] = m.F;
      data[2 * (c * GRAIN_TABLE_SIZE + i) + 1] = grainTap(m.rho);
    });
  });
  return { key: grainTableKey(rig, cols, rows), data, radiusPx };
}

// Returns the film density of a linear value, D = fog + gamma log10(1 + max(v, 0) / toe).
export function grainDensity(v, P) {
  return P.grainFog + (P.grainGamma * Math.log(1 + Math.max(v, 0) / P.grainToe)) / LN10;
}

// Returns [F, t] of layer c at density D from the table, interpolated linearly, as grainLookup in kernels/response.wgsl.
export function grainLookup(table, c, D) {
  const x = Math.min(1, Math.max(0, D / GRAIN_MAX_DENSITY)) * (GRAIN_TABLE_SIZE - 1);
  const i = Math.min(GRAIN_TABLE_SIZE - 2, Math.floor(x));
  const w = x - i;
  const o = 2 * (c * GRAIN_TABLE_SIZE + i);
  return [table[o] + w * (table[o + 2] - table[o]), table[o + 1] + w * (table[o + 3] - table[o + 1])];
}

// Returns the grain standard deviation in linear units at value v of layer c: gain (toe + v) F(D) / gamma.
export function grainSigma(table, c, v, P) {
  const [F] = grainLookup(table, c, grainDensity(v, P));
  return (P.grainGain * (P.grainToe + Math.max(v, 0)) * F) / P.grainGamma;
}

// Bilinear sample of an RGB image at pixel coordinates (px, py), pixel centers at i + 0.5, clamp to edge.
function bilinear(image, px, py, out) {
  const { width, height, data } = image;
  const tx = px - 0.5;
  const ty = py - 0.5;
  const bx = Math.floor(tx);
  const by = Math.floor(ty);
  const fx = tx - bx;
  const fy = ty - by;
  const x0 = Math.min(width - 1, Math.max(0, bx));
  const x1 = Math.min(width - 1, Math.max(0, bx + 1));
  const y0 = Math.min(height - 1, Math.max(0, by));
  const y1 = Math.min(height - 1, Math.max(0, by + 1));
  for (let c = 0; c < 3; c++) {
    const a = data[(y0 * width + x0) * 3 + c];
    const b = data[(y0 * width + x1) * 3 + c];
    const d = data[(y1 * width + x0) * 3 + c];
    const e = data[(y1 * width + x1) * 3 + c];
    out[c] = (a + (b - a) * fx) + ((d + (e - d) * fx) - (a + (b - a) * fx)) * fy;
  }
}

// Returns the noisy and noise free electron counts of channel c of a photosite at (x, y) with linear value v, clipped at full well when enabled, as linear values.
function photosite(v, c, x, y, P) {
  const mu = v * P.electronsPerUnit;
  let clean = mu;
  let noisy = mu;
  if (P.flags & FLAG.noise) {
    let m = mu;
    if (P.prnu > 0) m *= 1 + P.prnu * rngNormal(P.noiseSeed, 0, STREAM.prnu + c, STREAM.prnuNormal + c, x, y);
    let e = m;
    if (P.flags & FLAG.shot) {
      const mp = Math.max(m, 0);
      const u = hashUniform(rngHash(P.noiseSeed, P.frame, STREAM.shot + c, x, y));
      const z = mp > POISSON_EXACT_MAX ? boxMuller(u, hashUniform(rngHash(P.noiseSeed, P.frame, STREAM.shotNormal + c, x, y))) : 0;
      e = m + (poissonSample(mp, u, z) - mp);
    }
    if (P.readNoise > 0) e += P.readNoise * rngNormal(P.noiseSeed, P.frame, STREAM.read + c, STREAM.readNormal + c, x, y);
    if (P.rowNoise > 0) e += P.rowNoise * rngNormal(P.noiseSeed, 0, STREAM.row, STREAM.rowNormal, 0, y);
    if (P.columnNoise > 0) e += P.columnNoise * rngNormal(P.noiseSeed, 0, STREAM.column, STREAM.columnNormal, x, 0);
    noisy = mu + P.noiseGain * (e - mu);
  }
  if (P.flags & FLAG.clip) {
    clean = Math.min(clean, P.fullWell);
    noisy = Math.min(noisy, P.fullWell);
  }
  return [clean / P.electronsPerUnit, noisy / P.electronsPerUnit];
}

// First pass, as csMosaic in kernels/response.wgsl: the low pass filtered source sampled by the photosites, without and with noise.
// Returns {clean, noisy}, each {width, height, data} with RGB per pixel; with the mosaic on, channel 0 holds the photosite value and the others are 0.
export function responseMosaic(source, P) {
  const { width, height } = source;
  const clean = new Float32Array(width * height * 3);
  const noisy = new Float32Array(width * height * 3);
  const s = [0, 0, 0];
  const t = [0, 0, 0];
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 3;
      if (P.flags & FLAG.olpf) {
        s[0] = s[1] = s[2] = 0;
        for (const [dx, dy] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) {
          bilinear(source, x + 0.5 + dx * P.olpfHalf, y + 0.5 + dy * P.olpfHalf, t);
          for (let c = 0; c < 3; c++) s[c] += 0.25 * t[c];
        }
      } else {
        for (let c = 0; c < 3; c++) s[c] = source.data[o + c];
      }
      // The filtered value is held as float32, as the GPU holds it.
      for (let c = 0; c < 3; c++) s[c] = Math.fround(s[c]);
      if (P.flags & FLAG.mosaic) {
        const c = siteChannel(P.pattern, x, y);
        const [a, b] = photosite(s[c], c, x, y, P);
        clean[o] = a;
        noisy[o] = b;
      } else {
        for (let c = 0; c < 3; c++) {
          const [a, b] = photosite(s[c], c, x, y, P);
          clean[o + c] = a;
          noisy[o + c] = b;
        }
      }
    }
  }
  return { clean: { width, height, data: clean }, noisy: { width, height, data: noisy } };
}

// The green of an AHD candidate at photosite (x, y) along the row (d 0) or the column (d 1), as ahdGreen in kernels/response.wgsl: the photosite's own value at a green site, else (2 (g- + c + g+) - c-- - c++) / 4 clamped to the two green neighbors.
function ahdGreen(m, P, x, y, d) {
  if (siteChannel(P.pattern, x, y) === 1) return m(x, y);
  const [ax, ay] = d === 0 ? [1, 0] : [0, 1];
  const a = m(x - ax, y - ay);
  const b = m(x + ax, y + ay);
  const v = (2 * (a + m(x, y) + b) - m(x - 2 * ax, y - 2 * ay) - m(x + 2 * ax, y + 2 * ay)) / 4;
  return Math.min(Math.max(v, Math.min(a, b)), Math.max(a, b));
}

// The RGB of the AHD candidate along d at photosite (x, y), as ahdCandidate in kernels/response.wgsl: red and blue from the color differences to the candidate's green of the neighbors that hold them.
function ahdCandidate(m, P, x, y, d) {
  const site = siteChannel(P.pattern, x, y);
  const out = [0, 0, 0];
  const g = ahdGreen(m, P, x, y, d);
  const diff = (i, j) => m(i, j) - ahdGreen(m, P, i, j, d);
  out[site] = m(x, y);
  out[1] = g;
  if (site === 1) {
    const hc = siteChannel(P.pattern, x + 1, y);
    out[hc] = g + (diff(x - 1, y) + diff(x + 1, y)) / 2;
    out[2 - hc] = g + (diff(x, y - 1) + diff(x, y + 1)) / 2;
  } else {
    out[2 - site] = g + (diff(x - 1, y - 1) + diff(x + 1, y - 1) + diff(x - 1, y + 1) + diff(x + 1, y + 1)) / 4;
  }
  return out;
}

// CIELAB of a linear Rec. 709 color with the D65 white (CIE 15:2004), as cielab in kernels/response.wgsl.
export function cielab(rgb) {
  const [r, g, b] = rgb;
  const f = (t) => (t > 0.008856 ? Math.cbrt(t) : 7.787 * t + 16 / 116);
  const fx = f((0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047);
  const fy = f(0.2126729 * r + 0.7151522 * g + 0.072175 * b);
  const fz = f((0.0193339 * r + 0.119192 * g + 0.9503041 * b) / 1.08883);
  return [116 * fy - 16, 500 * (fx - fy), 200 * (fy - fz)];
}

// The AHD planes of a mosaic, as csAhdCandidates and csAhdHomogeneity in kernels/response.wgsl: per pixel the RGB of the row and column candidates (float32, as the GPU stores them) and the homogeneity of each.
function ahdPlanes(mosaic, P) {
  const { width, height, data } = mosaic;
  const m = (x, y) => data[(reflect101(y, height) * width + reflect101(x, width)) * 3];
  const cand = [new Float32Array(width * height * 3), new Float32Array(width * height * 3)];
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      for (let d = 0; d < 2; d++) cand[d].set(ahdCandidate(m, P, x, y, d), (y * width + x) * 3);
    }
  }
  const at = (d, x, y) => { const o = (reflect101(y, height) * width + reflect101(x, width)) * 3; return [cand[d][o], cand[d][o + 1], cand[d][o + 2]]; };
  const homo = new Float32Array(width * height * 2);
  const near = [[-1, 0], [1, 0], [0, -1], [0, 1]];
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const ld = [[], []];
      const abd = [[], []];
      for (let d = 0; d < 2; d++) {
        const c = cielab(at(d, x, y));
        for (const [i, j] of near) {
          const n = cielab(at(d, x + i, y + j));
          ld[d].push(Math.abs(c[0] - n[0]));
          abd[d].push((c[1] - n[1]) ** 2 + (c[2] - n[2]) ** 2);
        }
      }
      const epsL = Math.min(Math.max(ld[0][0], ld[0][1]), Math.max(ld[1][2], ld[1][3]));
      const epsAB = Math.min(Math.max(abd[0][0], abd[0][1]), Math.max(abd[1][2], abd[1][3]));
      for (let d = 0; d < 2; d++) {
        let count = 0;
        for (let k = 0; k < 4; k++) if (ld[d][k] <= epsL && abd[d][k] <= epsAB) count++;
        homo[(y * width + x) * 2 + d] = count;
      }
    }
  }
  return { cand, homo, at };
}

// Returns the RGB of a mosaic at (x, y), as demosaic in kernels/response.wgsl.
// With the mosaic off the value is returned as it is.
// AHD reads the planes of the whole mosaic, built at its first pixel and kept on the mosaic.
export function demosaicAt(mosaic, x, y, P) {
  const { width, height, data } = mosaic;
  if (!(P.flags & FLAG.mosaic)) {
    const o = (y * width + x) * 3;
    return [data[o], data[o + 1], data[o + 2]];
  }
  if (P.flags & FLAG.ahd) {
    if (!mosaic.ahd || mosaic.ahd.pattern !== P.pattern) mosaic.ahd = { pattern: P.pattern, ...ahdPlanes(mosaic, P) };
    const { homo, at } = mosaic.ahd;
    const sums = [0, 0];
    for (let j = -1; j <= 1; j++) {
      for (let i = -1; i <= 1; i++) {
        const o = (reflect101(y + j, height) * width + reflect101(x + i, width)) * 2;
        sums[0] += homo[o];
        sums[1] += homo[o + 1];
      }
    }
    const h = at(0, x, y);
    const v = at(1, x, y);
    if (sums[0] > sums[1]) return h;
    if (sums[1] > sums[0]) return v;
    return [(h[0] + v[0]) / 2, (h[1] + v[1]) / 2, (h[2] + v[2]) / 2];
  }
  const m = (dx, dy) => data[(reflect101(y + dy, height) * width + reflect101(x + dx, width)) * 3];
  const site = siteChannel(P.pattern, x, y);
  const c0 = m(0, 0);
  const h1 = m(-1, 0) + m(1, 0);
  const v1 = m(0, -1) + m(0, 1);
  const diag = m(-1, -1) + m(1, -1) + m(-1, 1) + m(1, 1);
  const malvar = (P.flags & FLAG.malvar) !== 0;
  const h2 = malvar ? m(-2, 0) + m(2, 0) : 0;
  const v2 = malvar ? m(0, -2) + m(0, 2) : 0;
  const out = [0, 0, 0];
  out[site] = c0;
  if (site !== 1) {
    // A red or blue photosite: green from the four neighbors, the other color from the four diagonals.
    const other = 2 - site;
    out[1] = malvar ? (4 * c0 + 2 * (h1 + v1) - (h2 + v2)) / 8 : (h1 + v1) / 4;
    out[other] = malvar ? (6 * c0 + 2 * diag - 1.5 * (h2 + v2)) / 8 : diag / 4;
  } else {
    // A green photosite: one color from the horizontal neighbors, the other from the vertical ones.
    const hc = siteChannel(P.pattern, x + 1, y);
    const vc = 2 - hc;
    out[hc] = malvar ? (5 * c0 + 4 * h1 - h2 - diag + 0.5 * v2) / 8 : h1 / 2;
    out[vc] = malvar ? (5 * c0 + 4 * v1 - v2 - diag + 0.5 * h2) / 8 : v1 / 2;
  }
  return out;
}

// Blends a pixel toward its largest channel near the clip value, in place.
export function desaturateHighlights(rgb, P) {
  if (!(P.flags & FLAG.highlights) || !(P.desaturation > 0)) return rgb;
  const top = Math.max(rgb[0], rgb[1], rgb[2]);
  const x = Math.min(1, Math.max(0, (top / P.clipValue - P.desaturationStart) / (1 - P.desaturationStart)));
  const w = P.desaturation * x * x * (3 - 2 * x);
  for (let c = 0; c < 3; c++) rgb[c] += w * (top - rgb[c]);
  return rgb;
}

// Returns the shoulder of a linear value: s + (w - s) (1 - exp(-(v - s) / (w - s))) above s, v below.
export function shoulder(v, P) {
  if (!(P.flags & FLAG.shoulder) || !(v > P.shoulderStart)) return v;
  const span = P.shoulderWhite - P.shoulderStart;
  return P.shoulderStart - span * Math.expm1(-(v - P.shoulderStart) / span);
}

// Returns the unit grain field of layer c at pixel (x, y) for kernel tap t.
function grainField(P, c, x, y, t) {
  const a = [t, 1, t];
  let sum = 0;
  for (let j = -1; j <= 1; j++) {
    for (let i = -1; i <= 1; i++) {
      sum += a[i + 1] * a[j + 1] * rngNormal(P.grainSeed, P.frame, STREAM.grain + c, STREAM.grainNormal + c, (x + i) >>> 0, (y + j) >>> 0);
    }
  }
  return sum / (1 + 2 * t * t);
}

// Applies the sensor and film response to a linear RGB image at sensor resolution, the CPU reference of kernels/response.wgsl.
// `image` is {width, height, data} with RGB per pixel, row 0 at the top; `frame` is the frame number; `table` is the grain table (built when not given).
// Returns {image, response, noise, grain}, each a Float32Array of RGB per pixel, with source + response + noise + grain = image.
export function sensorResponse(image, rig, frame = 0, table = null) {
  const { width, height } = image;
  const P = responseParams(rig, frame, width, height);
  const grainData = P.flags & FLAG.grain ? (table || grainTable(rig, width, height)).data : null;
  const { clean, noisy } = responseMosaic(image, P);
  const n = width * height * 3;
  const out = { image: new Float32Array(n), response: new Float32Array(n), noise: new Float32Array(n), grain: new Float32Array(n) };
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const o = (y * width + x) * 3;
      const A = desaturateHighlights(demosaicAt(clean, x, y, P), P);
      const B = P.flags & FLAG.noise ? desaturateHighlights(demosaicAt(noisy, x, y, P), P) : A.slice();
      const C = B.slice();
      if (grainData) {
        for (let c = 0; c < 3; c++) {
          const v = Math.max(B[c], 0);
          const [F, t] = grainLookup(grainData, c, grainDensity(v, P));
          C[c] = B[c] + ((P.grainGain * (P.grainToe + v) * F) / P.grainGamma) * grainField(P, c, x, y, t);
        }
      }
      // The recorded values are clipped at 0, as a sensor's converter cannot output less, which also removes the undershoot of the demosaic next to bright edges.
      for (let c = 0; c < 3; c++) {
        const a = Math.max(0, shoulder(A[c], P));
        const b = Math.max(0, shoulder(B[c], P));
        const d = Math.max(0, shoulder(C[c], P));
        out.image[o + c] = d;
        out.response[o + c] = a - image.data[o + c];
        out.noise[o + c] = b - a;
        out.grain[o + c] = d - b;
      }
    }
  }
  return out;
}
