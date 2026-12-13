// Sensor and film response (rig.sensor.photosite, olpf, mosaic, noise, grain, highlights).
// Same mechanism as core/response.js; the model and its sources are documented there.
// Compute passes over the sensor resolution, 8 by 8 invocations per workgroup:
// csSum adds the plate, primary, ghost, and pattern layers into the source, as fsLinear in kernels/composite.wgsl.
// csMosaic filters the source with the optical low pass filter and samples it with the photosites, without and with noise, into two mosaics.
// With the AHD demosaic, csAhdCandidates writes the row and column candidates of each mosaic and csAhdHomogeneity their homogeneity (ahdPlanes in core/response.js).
// csFinal demosaics both, desaturates highlights, adds the grain, applies the shoulder, and writes the image and the response, noise, and grain difference layers.
// vsDisplay and fsDisplay draw the image to a canvas with a gain and the sRGB transfer function, as fsDisplay in kernels/composite.wgsl.

struct ResponseParams {
  // Image columns and rows.
  cols: u32,
  rows: u32,
  // FLAG_* bits.
  flags: u32,
  // Channel of each 2 by 2 site, two bits per site at bit 2 * ((row & 1) * 2 + (col & 1)).
  pattern: u32,
  // sensor.noise.seed and sensor.grain.seed.
  noiseSeed: u32,
  grainSeed: u32,
  // Frame number as an unsigned word.
  frame: u32,
  // 1 when the plate layer is added to the source, else 0.
  hasPlate: u32,
  // Half of sensor.olpf.spacingPx.
  olpfHalf: f32,
  // sensor.photosite.electronsPerUnit and fullWellElectrons, and their ratio fullWell / electronsPerUnit.
  electronsPerUnit: f32,
  fullWell: f32,
  clipValue: f32,
  // sensor.noise readElectrons, rowElectrons, columnElectrons, prnu, and gain.
  readNoise: f32,
  rowNoise: f32,
  columnNoise: f32,
  prnu: f32,
  noiseGain: f32,
  // sensor.highlights desaturation, desaturationStart, shoulderStart, and shoulderWhite.
  desaturation: f32,
  desaturationStart: f32,
  shoulderStart: f32,
  shoulderWhite: f32,
  // sensor.grain gain, gamma, fogDensity, and toe.
  grainGain: f32,
  grainGamma: f32,
  grainFog: f32,
  grainToe: f32,
  // Reciprocal of the ghost layer pre-scale, which the pattern layer also carries.
  ghostUnscale: f32,
  // Gains applied to the plate, primary, and ghost layers before they are summed: the view gains, and 2^render.exposure on the primary and ghost layers.
  // The pattern layer takes the ghost gain.
  plateGain: f32,
  primaryGain: f32,
  ghostGain: f32,
  // Flare tint of the ghost and pattern layers per channel (render.flareTint, FlareTint::factor in engine/lensed-core/src/rig.rs).
  tintR: f32,
  tintG: f32,
  tintB: f32,
};

const FLAG_OLPF: u32 = 1u;
const FLAG_MOSAIC: u32 = 2u;
const FLAG_NOISE: u32 = 4u;
const FLAG_SHOT: u32 = 8u;
const FLAG_CLIP: u32 = 16u;
const FLAG_HIGHLIGHTS: u32 = 32u;
const FLAG_SHOULDER: u32 = 64u;
const FLAG_GRAIN: u32 = 128u;
const FLAG_MALVAR: u32 = 256u;
const FLAG_AHD: u32 = 512u;

// Random streams, as STREAM in core/response.js; channel c adds c.
const STREAM_SHOT: u32 = 0u;
const STREAM_SHOT_NORMAL: u32 = 3u;
const STREAM_READ: u32 = 6u;
const STREAM_READ_NORMAL: u32 = 9u;
const STREAM_GRAIN: u32 = 12u;
const STREAM_GRAIN_NORMAL: u32 = 15u;
const STREAM_PRNU: u32 = 64u;
const STREAM_PRNU_NORMAL: u32 = 67u;
const STREAM_ROW: u32 = 70u;
const STREAM_ROW_NORMAL: u32 = 71u;
const STREAM_COLUMN: u32 = 72u;
const STREAM_COLUMN_NORMAL: u32 = 73u;

// POISSON_EXACT_MAX and POISSON_MAX_STEPS of core/response.js.
const POISSON_EXACT_MAX: f32 = 32.0;
const POISSON_MAX_STEPS: u32 = 128u;

// GRAIN_TABLE_SIZE and GRAIN_MAX_DENSITY of core/response.js.
const GRAIN_TABLE_SIZE: u32 = 65u;
const GRAIN_MAX_DENSITY: f32 = 4.0;

const TWO_PI: f32 = 6.283185307179586;
const INV_LN10: f32 = 0.4342944819032518;

@group(0) @binding(0) var<uniform> rp: ResponseParams;
@group(0) @binding(1) var plateLayer: texture_2d<f32>;
@group(0) @binding(2) var primaryLayer: texture_2d<f32>;
@group(0) @binding(3) var ghostLayer: texture_2d<f32>;
@group(0) @binding(4) var sourceOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(5) var sourceTex: texture_2d<f32>;
@group(0) @binding(6) var cleanOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(7) var noisyOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(8) var cleanTex: texture_2d<f32>;
@group(0) @binding(9) var noisyTex: texture_2d<f32>;
// Per layer c and entry i: F at 2 (c * GRAIN_TABLE_SIZE + i), the kernel tap t after it (grainTable in core/response.js).
@group(0) @binding(10) var<storage, read> grainTable: array<f32>;
@group(0) @binding(11) var imageOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(12) var responseOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(13) var noiseOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(14) var grainOut: texture_storage_2d<rgba32float, write>;
// The pattern layer: the starburst, glare, and lens contamination patterns, at render.patternScale times the sensor resolution.
@group(0) @binding(17) var patternLayer: texture_2d<f32>;
// The AHD candidates of the clean and the noisy mosaic: per pixel the two channels its photosite does not hold, in channel order, of the row candidate and then of the column candidate.
@group(0) @binding(18) var ahdCleanOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(19) var ahdNoisyOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(20) var ahdCleanTex: texture_2d<f32>;
@group(0) @binding(21) var ahdNoisyTex: texture_2d<f32>;
// The homogeneity of the row and column candidates of the clean mosaic, then of the noisy one.
@group(0) @binding(22) var homoOut: texture_storage_2d<rgba32float, write>;
@group(0) @binding(23) var homoTex: texture_2d<f32>;

// The lowbias32 integer hash (Wellons 2018).
fn lowbias32(v: u32) -> u32 {
  var x = v;
  x ^= x >> 16u;
  x *= 0x7feb352du;
  x ^= x >> 15u;
  x *= 0x846ca68bu;
  x ^= x >> 16u;
  return x;
}

fn rngHash(seed: u32, frame: u32, stream: u32, x: u32, y: u32) -> u32 {
  var h = lowbias32(x);
  h = lowbias32(y ^ h);
  h = lowbias32(stream ^ h);
  h = lowbias32(frame ^ h);
  return lowbias32(seed ^ h);
}

fn hashUniform(h: u32) -> f32 {
  return (f32(h >> 9u) + 0.5) / 8388608.0;
}

fn boxMuller(u1: f32, u2: f32) -> f32 {
  return sqrt(-2.0 * log(u1)) * cos(TWO_PI * u2);
}

fn rngNormal(seed: u32, frame: u32, a: u32, b: u32, x: u32, y: u32) -> f32 {
  return boxMuller(hashUniform(rngHash(seed, frame, a, x, y)), hashUniform(rngHash(seed, frame, b, x, y)));
}

fn poissonSample(mu: f32, u: f32, z: f32) -> f32 {
  if (!(mu > 0.0)) {
    return 0.0;
  }
  if (mu > POISSON_EXACT_MAX) {
    return mu + sqrt(mu) * z;
  }
  var k = 0u;
  var p = exp(-mu);
  var F = p;
  loop {
    if (!(u > F) || k >= POISSON_MAX_STEPS) {
      break;
    }
    k += 1u;
    p *= mu / f32(k);
    F += p;
  }
  return f32(k);
}

fn siteChannel(x: i32, y: i32) -> u32 {
  let s = u32((y & 1) * 2 + (x & 1));
  return (rp.pattern >> (2u * s)) & 3u;
}

fn has(flag: u32) -> bool {
  return (rp.flags & flag) != 0u;
}

// Bilinear sample of a layer at uv in [0, 1], texel centers at (i + 0.5) / size, clamp to edge, as bilinear in kernels/composite.wgsl.
fn layerBilinear(layer: texture_2d<f32>, uv: vec2f) -> vec3f {
  let size = vec2i(textureDimensions(layer));
  let t = uv * vec2f(size) - 0.5;
  let base = floor(t);
  let f = t - base;
  let hi = size - 1;
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(layer, vec2i(i0.x, i0.y), 0).rgb;
  let b = textureLoad(layer, vec2i(i1.x, i0.y), 0).rgb;
  let c = textureLoad(layer, vec2i(i0.x, i1.y), 0).rgb;
  let d = textureLoad(layer, vec2i(i1.x, i1.y), 0).rgb;
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

@compute @workgroup_size(8, 8)
fn csSum(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= rp.cols || id.y >= rp.rows) {
    return;
  }
  let p = vec2i(id.xy);
  var sum = textureLoad(primaryLayer, p, 0).rgb * rp.primaryGain;
  if (rp.hasPlate != 0u) {
    sum += textureLoad(plateLayer, p, 0).rgb * rp.plateGain;
  }
  let uv = (vec2f(p) + 0.5) / vec2f(f32(rp.cols), f32(rp.rows));
  let tint = vec3f(rp.tintR, rp.tintG, rp.tintB);
  sum += layerBilinear(ghostLayer, uv) * tint * (rp.ghostUnscale * rp.ghostGain);
  // A pattern layer of the source size is read per pixel, any other size bilinearly.
  let patternSize = textureDimensions(patternLayer);
  if (patternSize.x == rp.cols && patternSize.y == rp.rows) {
    sum += textureLoad(patternLayer, p, 0).rgb * tint * (rp.ghostUnscale * rp.ghostGain);
  } else {
    sum += layerBilinear(patternLayer, uv) * tint * (rp.ghostUnscale * rp.ghostGain);
  }
  textureStore(sourceOut, p, vec4f(sum, 1.0));
}

// Bilinear sample of the source at pixel coordinates (px, py), pixel centers at i + 0.5, clamp to edge.
fn sourceBilinear(px: f32, py: f32) -> vec3f {
  let t = vec2f(px, py) - 0.5;
  let base = floor(t);
  let f = t - base;
  let hi = vec2i(i32(rp.cols) - 1, i32(rp.rows) - 1);
  let i0 = clamp(vec2i(base), vec2i(0), hi);
  let i1 = clamp(vec2i(base) + 1, vec2i(0), hi);
  let a = textureLoad(sourceTex, vec2i(i0.x, i0.y), 0).rgb;
  let b = textureLoad(sourceTex, vec2i(i1.x, i0.y), 0).rgb;
  let c = textureLoad(sourceTex, vec2i(i0.x, i1.y), 0).rgb;
  let d = textureLoad(sourceTex, vec2i(i1.x, i1.y), 0).rgb;
  let top = a + (b - a) * f.x;
  return top + ((c + (d - c) * f.x) - top) * f.y;
}

// Noise free and noisy value of channel c of a photosite, as photosite in core/response.js.
fn photosite(v: f32, c: u32, x: u32, y: u32) -> vec2f {
  let mu = v * rp.electronsPerUnit;
  var clean = mu;
  var noisy = mu;
  if (has(FLAG_NOISE)) {
    var m = mu;
    if (rp.prnu > 0.0) {
      m *= 1.0 + rp.prnu * rngNormal(rp.noiseSeed, 0u, STREAM_PRNU + c, STREAM_PRNU_NORMAL + c, x, y);
    }
    var e = m;
    if (has(FLAG_SHOT)) {
      let mp = max(m, 0.0);
      let u = hashUniform(rngHash(rp.noiseSeed, rp.frame, STREAM_SHOT + c, x, y));
      var z = 0.0;
      if (mp > POISSON_EXACT_MAX) {
        z = boxMuller(u, hashUniform(rngHash(rp.noiseSeed, rp.frame, STREAM_SHOT_NORMAL + c, x, y)));
      }
      e = m + (poissonSample(mp, u, z) - mp);
    }
    if (rp.readNoise > 0.0) {
      e += rp.readNoise * rngNormal(rp.noiseSeed, rp.frame, STREAM_READ + c, STREAM_READ_NORMAL + c, x, y);
    }
    if (rp.rowNoise > 0.0) {
      e += rp.rowNoise * rngNormal(rp.noiseSeed, 0u, STREAM_ROW, STREAM_ROW_NORMAL, 0u, y);
    }
    if (rp.columnNoise > 0.0) {
      e += rp.columnNoise * rngNormal(rp.noiseSeed, 0u, STREAM_COLUMN, STREAM_COLUMN_NORMAL, x, 0u);
    }
    noisy = mu + rp.noiseGain * (e - mu);
  }
  if (has(FLAG_CLIP)) {
    clean = min(clean, rp.fullWell);
    noisy = min(noisy, rp.fullWell);
  }
  return vec2f(clean, noisy) / rp.electronsPerUnit;
}

@compute @workgroup_size(8, 8)
fn csMosaic(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= rp.cols || id.y >= rp.rows) {
    return;
  }
  let p = vec2i(id.xy);
  var s = textureLoad(sourceTex, p, 0).rgb;
  if (has(FLAG_OLPF)) {
    let cx = f32(p.x) + 0.5;
    let cy = f32(p.y) + 0.5;
    let h = rp.olpfHalf;
    s = 0.25 * sourceBilinear(cx - h, cy - h) + 0.25 * sourceBilinear(cx + h, cy - h) + 0.25 * sourceBilinear(cx - h, cy + h) + 0.25 * sourceBilinear(cx + h, cy + h);
  }
  var clean = vec3f(0.0);
  var noisy = vec3f(0.0);
  if (has(FLAG_MOSAIC)) {
    let c = siteChannel(p.x, p.y);
    let v = photosite(s[c], c, id.x, id.y);
    clean.x = v.x;
    noisy.x = v.y;
  } else {
    for (var c = 0u; c < 3u; c++) {
      let v = photosite(s[c], c, id.x, id.y);
      clean[c] = v.x;
      noisy[c] = v.y;
    }
  }
  textureStore(cleanOut, p, vec4f(clean, 1.0));
  textureStore(noisyOut, p, vec4f(noisy, 1.0));
}

fn reflect101(i: i32, n: i32) -> i32 {
  if (n == 1) {
    return 0;
  }
  var j = abs(i);
  if (j >= n) {
    j = 2 * (n - 1) - j;
  }
  return clamp(j, 0, n - 1);
}

fn mosaicAt(tex: texture_2d<f32>, x: i32, y: i32) -> f32 {
  return textureLoad(tex, vec2i(reflect101(x, i32(rp.cols)), reflect101(y, i32(rp.rows))), 0).x;
}

// Demosaic of a mosaic at (x, y), as demosaicAt in core/response.js.
fn demosaic(tex: texture_2d<f32>, x: i32, y: i32) -> vec3f {
  if (!has(FLAG_MOSAIC)) {
    return textureLoad(tex, vec2i(x, y), 0).rgb;
  }
  let site = siteChannel(x, y);
  let c0 = mosaicAt(tex, x, y);
  let h1 = mosaicAt(tex, x - 1, y) + mosaicAt(tex, x + 1, y);
  let v1 = mosaicAt(tex, x, y - 1) + mosaicAt(tex, x, y + 1);
  let diag = mosaicAt(tex, x - 1, y - 1) + mosaicAt(tex, x + 1, y - 1) + mosaicAt(tex, x - 1, y + 1) + mosaicAt(tex, x + 1, y + 1);
  let malvar = has(FLAG_MALVAR);
  var h2 = 0.0;
  var v2 = 0.0;
  if (malvar) {
    h2 = mosaicAt(tex, x - 2, y) + mosaicAt(tex, x + 2, y);
    v2 = mosaicAt(tex, x, y - 2) + mosaicAt(tex, x, y + 2);
  }
  var out = vec3f(0.0);
  out[site] = c0;
  if (site != 1u) {
    let other = 2u - site;
    if (malvar) {
      out[1] = (4.0 * c0 + 2.0 * (h1 + v1) - (h2 + v2)) / 8.0;
      out[other] = (6.0 * c0 + 2.0 * diag - 1.5 * (h2 + v2)) / 8.0;
    } else {
      out[1] = (h1 + v1) / 4.0;
      out[other] = diag / 4.0;
    }
  } else {
    let hc = siteChannel(x + 1, y);
    let vc = 2u - hc;
    if (malvar) {
      out[hc] = (5.0 * c0 + 4.0 * h1 - h2 - diag + 0.5 * v2) / 8.0;
      out[vc] = (5.0 * c0 + 4.0 * v1 - v2 - diag + 0.5 * h2) / 8.0;
    } else {
      out[hc] = h1 / 2.0;
      out[vc] = v1 / 2.0;
    }
  }
  return out;
}

// The green of an AHD candidate at photosite (x, y) along the row (d 0) or the column (d 1), as ahdGreen in core/response.js.
fn ahdGreen(tex: texture_2d<f32>, x: i32, y: i32, d: u32) -> f32 {
  if (siteChannel(x, y) == 1u) {
    return mosaicAt(tex, x, y);
  }
  var a = vec2i(1, 0);
  if (d == 1u) {
    a = vec2i(0, 1);
  }
  let lo = mosaicAt(tex, x - a.x, y - a.y);
  let hi = mosaicAt(tex, x + a.x, y + a.y);
  let v = (2.0 * (lo + mosaicAt(tex, x, y) + hi) - mosaicAt(tex, x - 2 * a.x, y - 2 * a.y) - mosaicAt(tex, x + 2 * a.x, y + 2 * a.y)) / 4.0;
  return clamp(v, min(lo, hi), max(lo, hi));
}

// The color difference to the candidate's green of photosite (x, y).
fn ahdDiff(tex: texture_2d<f32>, x: i32, y: i32, d: u32) -> f32 {
  return mosaicAt(tex, x, y) - ahdGreen(tex, x, y, d);
}

// The RGB of the AHD candidate along d at photosite (x, y), as ahdCandidate in core/response.js.
fn ahdCandidate(tex: texture_2d<f32>, x: i32, y: i32, d: u32) -> vec3f {
  let site = siteChannel(x, y);
  let g = ahdGreen(tex, x, y, d);
  var out = vec3f(0.0);
  out[site] = mosaicAt(tex, x, y);
  out[1] = g;
  if (site == 1u) {
    let hc = siteChannel(x + 1, y);
    out[hc] = g + (ahdDiff(tex, x - 1, y, d) + ahdDiff(tex, x + 1, y, d)) / 2.0;
    out[2u - hc] = g + (ahdDiff(tex, x, y - 1, d) + ahdDiff(tex, x, y + 1, d)) / 2.0;
  } else {
    out[2u - site] = g + (ahdDiff(tex, x - 1, y - 1, d) + ahdDiff(tex, x + 1, y - 1, d) + ahdDiff(tex, x - 1, y + 1, d) + ahdDiff(tex, x + 1, y + 1, d)) / 4.0;
  }
  return out;
}

// The two channels of photosite channel site's complement, in channel order.
fn ahdMissing(site: u32) -> vec2u {
  if (site == 0u) {
    return vec2u(1u, 2u);
  }
  if (site == 1u) {
    return vec2u(0u, 2u);
  }
  return vec2u(0u, 1u);
}

// The row (xyz) and column candidates at pixel (x, y), reflected into the frame, from the mosaic and its candidate texture.
fn ahdAt(tex: texture_2d<f32>, cand: texture_2d<f32>, x: i32, y: i32) -> array<vec3f, 2> {
  let q = vec2i(reflect101(x, i32(rp.cols)), reflect101(y, i32(rp.rows)));
  let site = siteChannel(q.x, q.y);
  let k = ahdMissing(site);
  let c = textureLoad(cand, q, 0);
  let v = textureLoad(tex, q, 0).x;
  var h = vec3f(0.0);
  var w = vec3f(0.0);
  h[site] = v;
  w[site] = v;
  h[k.x] = c.x;
  h[k.y] = c.y;
  w[k.x] = c.z;
  w[k.y] = c.w;
  return array<vec3f, 2>(h, w);
}

// CIELAB of a linear Rec. 709 color with the D65 white (CIE 15:2004), as cielab in core/response.js.
fn labF(t: f32) -> f32 {
  if (t > 0.008856) {
    return sign(t) * pow(abs(t), 1.0 / 3.0);
  }
  return 7.787 * t + 16.0 / 116.0;
}

fn cielab(c: vec3f) -> vec3f {
  let fx = labF(dot(c, vec3f(0.4124564, 0.3575761, 0.1804375)) / 0.95047);
  let fy = labF(dot(c, vec3f(0.2126729, 0.7151522, 0.072175)));
  let fz = labF(dot(c, vec3f(0.0193339, 0.119192, 0.9503041)) / 1.08883);
  return vec3f(116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz));
}

// The homogeneity of the row and column candidates at pixel (x, y), as in ahdPlanes of core/response.js.
fn ahdHomogeneity(tex: texture_2d<f32>, cand: texture_2d<f32>, x: i32, y: i32) -> vec2f {
  var near = array<vec2i, 4>(vec2i(-1, 0), vec2i(1, 0), vec2i(0, -1), vec2i(0, 1));
  let here = ahdAt(tex, cand, x, y);
  let c = array<vec3f, 2>(cielab(here[0]), cielab(here[1]));
  var ld: array<array<f32, 4>, 2>;
  var abd: array<array<f32, 4>, 2>;
  for (var k = 0; k < 4; k++) {
    let there = ahdAt(tex, cand, x + near[k].x, y + near[k].y);
    for (var d = 0; d < 2; d++) {
      let n = cielab(there[d]);
      ld[d][k] = abs(c[d].x - n.x);
      abd[d][k] = (c[d].y - n.y) * (c[d].y - n.y) + (c[d].z - n.z) * (c[d].z - n.z);
    }
  }
  let epsL = min(max(ld[0][0], ld[0][1]), max(ld[1][2], ld[1][3]));
  let epsAB = min(max(abd[0][0], abd[0][1]), max(abd[1][2], abd[1][3]));
  var count = vec2f(0.0);
  for (var d = 0; d < 2; d++) {
    for (var k = 0; k < 4; k++) {
      if (ld[d][k] <= epsL && abd[d][k] <= epsAB) {
        count[d] += 1.0;
      }
    }
  }
  return count;
}

// The AHD demosaic at (x, y): the candidate of the larger homogeneity summed over the 3 by 3 neighborhood (channels at homo of homoTex), or the mean of the two on a tie, as demosaicAt in core/response.js.
fn demosaicAhd(tex: texture_2d<f32>, cand: texture_2d<f32>, homo: u32, x: i32, y: i32) -> vec3f {
  var sums = vec2f(0.0);
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let h = textureLoad(homoTex, vec2i(reflect101(x + i, i32(rp.cols)), reflect101(y + j, i32(rp.rows))), 0);
      sums += vec2f(h[homo], h[homo + 1u]);
    }
  }
  let c = ahdAt(tex, cand, x, y);
  if (sums.x > sums.y) {
    return c[0];
  }
  if (sums.y > sums.x) {
    return c[1];
  }
  return 0.5 * (c[0] + c[1]);
}

fn ahdPack(tex: texture_2d<f32>, x: i32, y: i32) -> vec4f {
  let k = ahdMissing(siteChannel(x, y));
  let h = ahdCandidate(tex, x, y, 0u);
  let v = ahdCandidate(tex, x, y, 1u);
  return vec4f(h[k.x], h[k.y], v[k.x], v[k.y]);
}

@compute @workgroup_size(8, 8)
fn csAhdCandidates(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= rp.cols || id.y >= rp.rows) {
    return;
  }
  let p = vec2i(id.xy);
  textureStore(ahdCleanOut, p, ahdPack(cleanTex, p.x, p.y));
  if (has(FLAG_NOISE)) {
    textureStore(ahdNoisyOut, p, ahdPack(noisyTex, p.x, p.y));
  }
}

@compute @workgroup_size(8, 8)
fn csAhdHomogeneity(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= rp.cols || id.y >= rp.rows) {
    return;
  }
  let p = vec2i(id.xy);
  let clean = ahdHomogeneity(cleanTex, ahdCleanTex, p.x, p.y);
  var noisy = clean;
  if (has(FLAG_NOISE)) {
    noisy = ahdHomogeneity(noisyTex, ahdNoisyTex, p.x, p.y);
  }
  textureStore(homoOut, p, vec4f(clean, noisy));
}

fn desaturateHighlights(rgb: vec3f) -> vec3f {
  if (!has(FLAG_HIGHLIGHTS) || !(rp.desaturation > 0.0)) {
    return rgb;
  }
  let top = max(rgb.x, max(rgb.y, rgb.z));
  let x = clamp((top / rp.clipValue - rp.desaturationStart) / (1.0 - rp.desaturationStart), 0.0, 1.0);
  let w = rp.desaturation * x * x * (3.0 - 2.0 * x);
  return rgb + w * (vec3f(top) - rgb);
}

fn shoulder(v: f32) -> f32 {
  if (!has(FLAG_SHOULDER) || !(v > rp.shoulderStart)) {
    return v;
  }
  let span = rp.shoulderWhite - rp.shoulderStart;
  return rp.shoulderStart + span * (1.0 - exp(-(v - rp.shoulderStart) / span));
}

fn grainDensity(v: f32) -> f32 {
  return rp.grainFog + rp.grainGamma * log(1.0 + max(v, 0.0) / rp.grainToe) * INV_LN10;
}

fn grainLookup(c: u32, D: f32) -> vec2f {
  let x = clamp(D / GRAIN_MAX_DENSITY, 0.0, 1.0) * f32(GRAIN_TABLE_SIZE - 1u);
  let i = min(GRAIN_TABLE_SIZE - 2u, u32(floor(x)));
  let w = x - f32(i);
  let o = 2u * (c * GRAIN_TABLE_SIZE + i);
  return vec2f(grainTable[o] + w * (grainTable[o + 2u] - grainTable[o]), grainTable[o + 1u] + w * (grainTable[o + 3u] - grainTable[o + 1u]));
}

// Unit grain field of layer c at pixel (x, y) for kernel tap t, as grainField in core/response.js.
fn grainField(c: u32, x: i32, y: i32, t: f32) -> f32 {
  var a = array<f32, 3>(t, 1.0, t);
  var sum = 0.0;
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      sum += a[i + 1] * a[j + 1] * rngNormal(rp.grainSeed, rp.frame, STREAM_GRAIN + c, STREAM_GRAIN_NORMAL + c, bitcast<u32>(x + i), bitcast<u32>(y + j));
    }
  }
  return sum / (1.0 + 2.0 * t * t);
}

@compute @workgroup_size(8, 8)
fn csFinal(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= rp.cols || id.y >= rp.rows) {
    return;
  }
  let p = vec2i(id.xy);
  let ahd = has(FLAG_MOSAIC) && has(FLAG_AHD);
  var A: vec3f;
  if (ahd) {
    A = desaturateHighlights(demosaicAhd(cleanTex, ahdCleanTex, 0u, p.x, p.y));
  } else {
    A = desaturateHighlights(demosaic(cleanTex, p.x, p.y));
  }
  var B = A;
  if (has(FLAG_NOISE)) {
    if (ahd) {
      B = desaturateHighlights(demosaicAhd(noisyTex, ahdNoisyTex, 2u, p.x, p.y));
    } else {
      B = desaturateHighlights(demosaic(noisyTex, p.x, p.y));
    }
  }
  var C = B;
  if (has(FLAG_GRAIN)) {
    for (var c = 0u; c < 3u; c++) {
      let v = max(B[c], 0.0);
      let ft = grainLookup(c, grainDensity(v));
      C[c] = B[c] + (rp.grainGain * (rp.grainToe + v) * ft.x / rp.grainGamma) * grainField(c, p.x, p.y, ft.y);
    }
  }
  var a = vec3f(0.0);
  var b = vec3f(0.0);
  var d = vec3f(0.0);
  // The recorded values are clipped at 0, as a sensor's converter cannot output less, which also removes the undershoot of the demosaic next to bright edges (sensorResponse in core/response.js).
  for (var c = 0u; c < 3u; c++) {
    a[c] = max(shoulder(A[c]), 0.0);
    b[c] = max(shoulder(B[c]), 0.0);
    d[c] = max(shoulder(C[c]), 0.0);
  }
  let source = textureLoad(sourceTex, p, 0).rgb;
  textureStore(imageOut, p, vec4f(d, 1.0));
  textureStore(responseOut, p, vec4f(a - source, 1.0));
  textureStore(noiseOut, p, vec4f(b - a, 1.0));
  textureStore(grainOut, p, vec4f(d - b, 1.0));
}

struct DisplayParams {
  // 2 to the power of render.exposure times any view gain.
  gain: f32,
  // View transform: 0 clips each channel to [0, 1], 1 rolls highlights off to white (rolloff), as CompositeParams.display of kernels/composite.wgsl.
  display: f32,
  // Fraction of the target covered by the image on each axis, at most 1.
  fit: vec2f,
};

@group(0) @binding(15) var displayImage: texture_2d<f32>;
@group(0) @binding(16) var<uniform> dp: DisplayParams;

struct DisplayOut {
  @builtin(position) position: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn vsDisplay(@builtin(vertex_index) index: u32) -> DisplayOut {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  let p = corners[index];
  var out: DisplayOut;
  out.position = vec4f(p, 0.0, 1.0);
  out.uv = vec2f(0.5 * p.x + 0.5, 0.5 - 0.5 * p.y);
  return out;
}

// Largest channel up to which the highlight rolloff leaves a color unchanged.
const ROLLOFF_SHOULDER: f32 = 0.8;

// Highlight rolloff of the display (display mode 1), on linear Rec. 709.
// A color with a negative channel is first moved toward its luminance (Rec. 709 weights, ITU-R BT.709) until no channel is negative; a color whose luminance is not positive is black.
// A color whose largest channel m is at most ROLLOFF_SHOULDER is otherwise unchanged.
// Above it, m is compressed to s + (1 - s) (1 - exp(-(m - s) / (1 - s))) with s = ROLLOFF_SHOULDER, which approaches 1 with a continuous slope at s, the channel ratios are kept, and the color is mixed toward white of that level by 1 - s / m, so light far over the top goes white as a saturated sensor records it.
fn rolloff(linear: vec3f) -> vec3f {
  var c = linear;
  let lo = min(c.r, min(c.g, c.b));
  if (lo < 0.0) {
    let y = dot(c, vec3f(0.2126, 0.7152, 0.0722));
    if (y <= 0.0) {
      return vec3f(0.0);
    }
    c = mix(c, vec3f(y), -lo / (y - lo));
  }
  let m = max(c.r, max(c.g, c.b));
  if (m <= ROLLOFF_SHOULDER) {
    return c;
  }
  let s = ROLLOFF_SHOULDER;
  let t = s + (1.0 - s) * (1.0 - exp(-(m - s) / (1.0 - s)));
  return mix(c * (t / m), vec3f(t), 1.0 - s / m);
}

// Integer hash of one 32 bit value (lowbias32, Chris Wellons), the source of the display dither.
fn ditherHash(x: u32) -> u32 {
  var h = x;
  h = h ^ (h >> 16u);
  h = h * 0x7feb352du;
  h = h ^ (h >> 15u);
  h = h * 0x846ca68bu;
  h = h ^ (h >> 16u);
  return h;
}

// Adds triangular dither of one 8 bit code value peak to an sRGB encoded color before the target rounds it to 8 bits, so smooth falloffs do not band.
// The noise is fixed per display pixel, the same on the three channels, and has zero mean, so the average level is unchanged.
// It fades out within one code value of 0 and 1, so black and white stay exact.
fn dither8(encoded: vec3f, pixel: vec2f) -> vec3f {
  let p = vec2u(pixel);
  let seed = ditherHash(p.x ^ ditherHash(p.y));
  let a = f32(ditherHash(seed) >> 8u) / 16777216.0;
  let b = f32(ditherHash(seed ^ 0x9e3779b9u) >> 8u) / 16777216.0;
  let amplitude = clamp(min(encoded, vec3f(1.0) - encoded) * 255.0, vec3f(0.0), vec3f(1.0));
  return encoded + (a - b) * amplitude / 255.0;
}

fn srgbEncode(linear: vec3f) -> vec3f {
  let c = clamp(linear, vec3f(0.0), vec3f(1.0));
  let low = c * 12.92;
  let high = 1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055;
  return select(high, low, c <= vec3f(0.0031308));
}

@fragment
fn fsDisplay(in: DisplayOut) -> @location(0) vec4f {
  let image = (in.uv - 0.5) / dp.fit + 0.5;
  if (any(image < vec2f(0.0)) || any(image > vec2f(1.0))) {
    return vec4f(0.0, 0.0, 0.0, 1.0);
  }
  var linear = layerBilinear(displayImage, image) * dp.gain;
  if (dp.display > 0.5) {
    linear = rolloff(linear);
  }
  return vec4f(dither8(srgbEncode(linear), in.position.xy), 1.0);
}
