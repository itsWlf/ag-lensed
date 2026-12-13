import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  fft, fft2d, rasterIris, irisEdgeRadius, starburstTexture, starburstTexelMm, starburstAnamorphicRatio, chiefRayImage, STARBURST_PADDING, STARBURST_SIZE,
  starburstFieldFold, starburstAzimuthCount, starburstBucketAzimuth, starburstFieldPlace, starburstCutGrid, starburstCutMask,
} from '../core/starburst.js';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { wavelengthSamples } from '../core/color.js';
import { readJSON, near } from './fixtures/helpers.js';

function rigWithIris(patch) {
  const r = defaultRig();
  Object.assign(r.iris, patch);
  return normalizeRig(r);
}

// Bilinear sample of one channel of a texture at texel coordinates.
function sample(tex, x, y, ch) {
  const n = tex.size;
  const x0 = Math.floor(x);
  const y0 = Math.floor(y);
  const fx = x - x0;
  const fy = y - y0;
  const at = (i, j) => tex.data[(j * n + i) * 3 + ch];
  return (1 - fy) * ((1 - fx) * at(x0, y0) + fx * at(x0 + 1, y0)) + fy * ((1 - fx) * at(x0, y0 + 1) + fx * at(x0 + 1, y0 + 1));
}

// Sum of one channel in one degree bins of polar angle (counterclockwise from +u) over an annulus of texel radii.
function angularProfile(tex, r0, r1, ch) {
  const n = tex.size;
  const h = tex.center;
  const bins = new Float64Array(360);
  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      const dx = x - h;
      const dy = h - y;
      const r = Math.hypot(dx, dy);
      if (r < r0 || r > r1) continue;
      let a = (Math.atan2(dy, dx) * 180) / Math.PI;
      if (a < 0) a += 360;
      bins[Math.floor(a) % 360] += tex.data[(y * n + x) * 3 + ch];
    }
  }
  return bins;
}

// Local maxima of a circular profile, after a moving sum over +-3 bins, that exceed three times the median.
function rayMaxima(bins) {
  const s = new Float64Array(360);
  for (let i = 0; i < 360; i++) for (let k = -3; k <= 3; k++) s[i] += bins[(i + k + 360) % 360];
  const median = [...s].sort((a, b) => a - b)[180];
  const out = [];
  for (let i = 0; i < 360; i++) if (s[i] > s[(i + 359) % 360] && s[i] >= s[(i + 1) % 360] && s[i] > 3 * median) out.push(i);
  return out;
}

test('fft matches a direct DFT', () => {
  const n = 16;
  const re = Array.from({ length: n }, (_, i) => Math.sin(i * 1.7) + 0.3 * i);
  const im = Array.from({ length: n }, (_, i) => Math.cos(i * 0.9));
  const fr = Float64Array.from(re);
  const fi = Float64Array.from(im);
  fft(fr, fi);
  for (let k = 0; k < n; k++) {
    let sr = 0;
    let si = 0;
    for (let t = 0; t < n; t++) {
      const a = (-2 * Math.PI * k * t) / n;
      sr += re[t] * Math.cos(a) - im[t] * Math.sin(a);
      si += re[t] * Math.sin(a) + im[t] * Math.cos(a);
    }
    near(fr[k], sr, 1e-9, `re[${k}]`);
    near(fi[k], si, 1e-9, `im[${k}]`);
  }
  assert.throws(() => fft(new Float64Array(12), new Float64Array(12)));
});

test('fft2d of a centered delta has a flat power spectrum', () => {
  const n = 8;
  const re = new Float64Array(n * n);
  const im = new Float64Array(n * n);
  re[3 * n + 5] = 1;
  fft2d(re, im, n);
  for (let i = 0; i < n * n; i++) near(re[i] * re[i] + im[i] * im[i], 1, 1e-12, `texel ${i}`);
});

test('rasterIris matches the iris.wgsl polygon: inside the apothem is open, outside the vertex radius is closed', () => {
  const iris = { blades: 6, rotation: 0.2, roundness: 0, fNumber: 2.8 };
  const scale = 0.5;
  near(irisEdgeRadius(iris, scale, 0.2), scale, 1e-12, 'vertex radius');
  near(irisEdgeRadius(iris, scale, 0.2 + Math.PI / 6), scale * Math.cos(Math.PI / 6), 1e-12, 'apothem');
  const size = 64;
  const m = rasterIris(iris, scale, size, 1);
  const at = (u, v) => m[Math.floor((1 - v) / 2 * size) * size + Math.floor((u + 1) / 2 * size)];
  assert.equal(at(0, 0), 1);
  assert.equal(at(0.38, 0.05), 1);
  assert.equal(at(0.6, 0), 0);
  assert.equal(at(0, -0.6), 0);
});

// Relative standard deviation of one channel around a ring of texel radius `radius`.
function ringSpread(tex, radius, ch) {
  const ring = [];
  for (let a = 0; a < 360; a += 2) {
    const t = (a * Math.PI) / 180;
    ring.push(sample(tex, tex.center + radius * Math.cos(t), tex.center - radius * Math.sin(t), ch));
  }
  const mean = ring.reduce((s, v) => s + v, 0) / ring.length;
  const sd = Math.sqrt(ring.reduce((s, v) => s + (v - mean) * (v - mean), 0) / ring.length);
  return sd / mean;
}

// The residual spread of the circular pattern comes from rasterizing the edge on a square grid.
test('a circular iris gives a radially symmetric pattern', () => {
  const circle = starburstTexture(rigWithIris({ blades: 0 }), wavelengthSamples(5), 512);
  const blades = starburstTexture(rigWithIris({ blades: 8, roundness: 0 }), wavelengthSamples(5), 512);
  for (const radius of [10, 30, 60, 120]) {
    for (let ch = 0; ch < 3; ch++) {
      const round = ringSpread(circle, radius, ch);
      assert.ok(round < 0.25, `radius ${radius} channel ${ch}: relative spread ${round}`);
      if (radius >= 30) assert.ok(ringSpread(blades, radius, ch) > 4 * round, `radius ${radius} channel ${ch}: 8 blades are not clearly less symmetric`);
    }
  }
});

// A regular polygon's rays run along the normals of its edges, and each edge gives a ray on both sides of the center.
// With an even blade count opposite edges are parallel and share a ray pair, so n blades give n rays; with an odd count every edge has its own pair, so n blades give 2n rays.
test('an 8 blade iris gives 8 rays along the edge normals, a 5 blade iris gives 10', () => {
  const eight = starburstTexture(rigWithIris({ blades: 8, roundness: 0, rotation: 0 }), [550], 512);
  const peaks8 = rayMaxima(angularProfile(eight, 30, 200, 1));
  assert.equal(peaks8.length, 8, `maxima at ${peaks8}`);
  // Vertices sit at multiples of 45 degrees from +u, so edge normals sit at 22.5 + 45 k degrees.
  peaks8.forEach((a, k) => assert.ok(Math.abs(a + 0.5 - (22.5 + 45 * k)) <= 2, `ray ${k} at ${a}`));
  const five = starburstTexture(rigWithIris({ blades: 5, roundness: 0, rotation: 0 }), [550], 512);
  const peaks5 = rayMaxima(angularProfile(five, 30, 200, 1));
  assert.equal(peaks5.length, 10, `maxima at ${peaks5}`);
});

test('each channel carries about the energy of a flat spectrum before the falloff', () => {
  const rig = rigWithIris({ blades: 8 });
  rig.starburst.falloff = 0;
  const tex = starburstTexture(rig, wavelengthSamples(5), 256);
  const sum = [0, 0, 0];
  for (let i = 0; i < tex.data.length; i++) sum[i % 3] += tex.data[i];
  for (const s of sum) near(s, 1, 0.06, 'channel sum');
  const tapered = starburstTexture(rigWithIris({ blades: 8 }), wavelengthSamples(5), 256);
  const n = tapered.size;
  for (const [x, y] of [[0, 0], [n - 1, n - 1], [n / 2, 0], [0, n / 2]]) assert.equal(tapered.data[(y * n + x) * 3], 0);
});

test('the pattern grows with wavelength: red spreads wider than blue', () => {
  const tex = starburstTexture(rigWithIris({ blades: 6, roundness: 0 }), wavelengthSamples(8), 256);
  const n = tex.size;
  const moment = [0, 0, 0];
  const total = [0, 0, 0];
  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      const r = Math.hypot(x - tex.center, y - tex.center);
      if (r < 4 || r > 80) continue;
      for (let c = 0; c < 3; c++) {
        const v = Math.max(0, tex.data[(y * n + x) * 3 + c]);
        moment[c] += v * r;
        total[c] += v;
      }
    }
  }
  const red = moment[0] / total[0];
  const blue = moment[2] / total[2];
  // The spectral weights are non-negative, so each channel takes in some of its neighbors' bands, as a camera's channels do, and the two means differ by a few percent.
  assert.ok(red > blue * 1.02, `mean radius red ${red}, blue ${blue}`);
});

test('texel pitch on the sensor is lambda N / padding at the reference wavelength', () => {
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.iris.fNumber = 8;
  const rig = normalizeRig(doc);
  const para = paraxialTrace(rig.lens, 550);
  const openF = Math.abs(para.efl) / (2 * para.entrancePupilRadius);
  assert.ok(openF < rig.iris.fNumber, 'the iris is stopped down, so its f-number is iris.fNumber');
  near(starburstTexelMm(rig, 400), (400e-6 * rig.iris.fNumber) / STARBURST_PADDING, 1e-9, 'pitch');
});

test('chiefRayImage lands on axis for an axial emitter and near efl tan(theta) off axis', () => {
  const rig = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  const efl = Math.abs(paraxialTrace(rig.lens, 550).efl);
  const axial = chiefRayImage(rig, { dir: [0, 0, -1], distanceMm: 1e9 });
  near(axial.x, 0, 1e-9, 'x');
  near(axial.y, 0, 1e-9, 'y');
  assert.ok(axial.throughput > 0.5 && axial.throughput <= 1);
  const t = Math.tan((5 * Math.PI) / 180);
  const l = Math.hypot(t, 1);
  const off = chiefRayImage(rig, { dir: [t / l, 0, -1 / l], distanceMm: 1e9 });
  // The image is inverted, and distortion of a double Gauss at 5 degrees is well under 1 percent.
  near(off.x, -efl * t, 0.01 * efl * t, 'x');
  near(off.y, 0, 1e-9, 'y');
  assert.equal(chiefRayImage(rig, { dir: [0, 0, 1] }), null);
});

test('starburst defaults fill old rigs, and size and falloff are validated', () => {
  const old = defaultRig();
  old.starburst = { enabled: true, gain: 2 };
  const n = normalizeRig(old);
  assert.deepEqual(n.starburst, { enabled: true, gain: 2, size: 1, falloff: 5.3, fieldDependent: false });
  const bad = defaultRig();
  bad.starburst.size = 0;
  assert.equal(validateRig(bad).ok, false);
  bad.starburst.size = 1;
  bad.starburst.falloff = -1;
  assert.equal(validateRig(bad).ok, false);
});

test('starburstAnamorphicRatio is |eflX / efl|: 0.5 on a 2x anamorphic 50mm and 1 on a spherical lens', () => {
  const anamorphic = normalizeRig(readJSON('lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json'));
  near(starburstAnamorphicRatio(anamorphic), 0.5, 0.01, '2x anamorphic');
  assert.equal(starburstAnamorphicRatio(normalizeRig(readJSON('lenses/dgauss.50mm.json'))), 1);
  assert.equal(starburstAnamorphicRatio(normalizeRig(defaultRig())), 1);
});

// ---- Field dependent starburst (starburst.fieldDependent) ----

function dgauss(fNumber) {
  const raw = readJSON('lenses/dgauss.50mm.json');
  if (fNumber) raw.iris.fNumber = fNumber;
  return normalizeRig(raw);
}

// Direction toward an emitter at field angle theta (degrees) whose probe tilt points along azimuth phi (radians).
function fieldDir(thetaDeg, phi) {
  const t = (thetaDeg * Math.PI) / 180;
  return [-Math.sin(t) * Math.cos(phi), -Math.sin(t) * Math.sin(phi), -Math.cos(t)];
}

test('the azimuth folds into pi / blades and a radial bucket has 1 + ceil(fold k) azimuth buckets', () => {
  const iris = { blades: 8, rotation: 0.2, roundness: 0.1 };
  assert.equal(starburstFieldFold(iris), Math.PI / 8);
  assert.equal(starburstFieldFold({ ...iris, roundness: 1 }), 0);
  assert.equal(starburstFieldFold({ ...iris, blades: 0 }), 0);
  assert.equal(starburstAzimuthCount(iris, 0), 1);
  assert.equal(starburstAzimuthCount(iris, 10), 1 + Math.ceil((Math.PI / 8) * 10));
  assert.equal(starburstAzimuthCount({ ...iris, blades: 0 }, 10), 1);
  assert.equal(starburstBucketAzimuth(iris, 10, 0), 0.2);
  near(starburstBucketAzimuth(iris, 10, starburstAzimuthCount(iris, 10) - 1), 0.2 + Math.PI / 8, 1e-12);
  // Neighboring azimuth buckets lie at most one field step apart on the sky.
  for (const k of [1, 5, 20, 40]) assert.ok((k * (Math.PI / 8)) / (starburstAzimuthCount(iris, k) - 1) <= 1 + 1e-12);
});

test('an emitter blends the buckets around it bilinearly with an orthogonal transform', () => {
  const iris = { blades: 7, rotation: 0.3, roundness: 0 };
  for (const [theta, phi] of [[12.2, 0.1], [12.8, 2.5], [5.7, -1.3], [0.4, 0]]) {
    const p = starburstFieldPlace(iris, fieldDir(theta, phi));
    const k0 = Math.floor(theta);
    const w = theta - k0;
    near(p.buckets.reduce((s, q) => s + q.weight, 0), 1, 1e-12);
    near(p.buckets.filter((q) => q.k === k0 + 1).reduce((s, q) => s + q.weight, 0), w, 1e-9);
    for (const q of p.buckets) {
      assert.ok(q.k === k0 || q.k === k0 + 1);
      assert.ok(q.b >= 0 && q.b < starburstAzimuthCount(iris, q.k));
      // The two azimuth buckets of a radial bucket bracket the folded azimuth.
      const psiB = starburstBucketAzimuth(iris, q.k, q.b) - iris.rotation;
      assert.ok(Math.abs(psiB - p.psi) <= Math.PI / 7 / Math.max(1, starburstAzimuthCount(iris, q.k) - 1) + 1e-12);
    }
    const [a, b, c, d] = p.transform;
    near(a * a + c * c, 1, 1e-12);
    near(b * b + d * d, 1, 1e-12);
    near(a * b + c * d, 0, 1e-12);
  }
  assert.equal(starburstFieldPlace(iris, [0, 0, 1]), null);
});

test('stopped down, the double Gauss pupil is not cut inside the frame; wide open the cut keeps the measured share', () => {
  const closed = dgauss(8);
  for (const k of [0, 10, 20]) {
    const m = starburstCutMask(closed, starburstCutGrid(closed, k), 0);
    assert.equal(m.cut, false, `f/8, ${k} degrees`);
    assert.equal(m.share, 1);
    assert.equal(m.mask, null);
  }
  const open = dgauss();
  const m10 = starburstCutMask(open, starburstCutGrid(open, 10), 0);
  const m20 = starburstCutMask(open, starburstCutGrid(open, 20), 0);
  assert.ok(m10.cut && m20.cut);
  // Pupil kept: 0.798 at 10 degrees and 0.390 at 20 degrees.
  near(m10.share, 0.797, 0.005);
  near(m20.share, 0.389, 0.005);
  assert.equal(starburstCutMask(open, starburstCutGrid(open, 35), 0).share, 0);
});

test('the cut mask at an azimuth is the bucket mask sampled through the transform', () => {
  const rig = dgauss();
  rig.iris.rotation = 0.3;
  const grid = starburstCutGrid(rig, 15);
  const size = STARBURST_SIZE;
  const scale = 1;
  const hw = STARBURST_PADDING * scale;
  const texel = (2 * hw) / size;
  const psiB = starburstBucketAzimuth(rig.iris, 15, 2) - 0.3;
  // Unmirrored by whole sectors, and mirrored, both exactly at the bucket's own folded azimuth.
  for (const phi of [0.3 + psiB + 6 * (Math.PI / 8), 0.3 - psiB - 10 * (Math.PI / 8)]) {
    const p = starburstFieldPlace(rig.iris, fieldDir(15, phi));
    const top = p.buckets.reduce((m, q) => (q.weight > m.weight ? q : m));
    assert.equal(top.k, 15);
    assert.equal(top.b, 2);
    near(top.weight, 1, 1e-6);
    const exact = starburstCutMask(rig, grid, phi);
    const bucket = starburstCutMask(rig, grid, starburstBucketAzimuth(rig.iris, 15, 2));
    const T = p.transform;
    let diff = 0;
    let sum = 0;
    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const u = (x + 0.5) * texel - hw;
        const v = hw - (y + 0.5) * texel;
        const xi = Math.round((T[0] * u + T[1] * v + hw) / texel - 0.5);
        const yi = Math.round((hw - (T[2] * u + T[3] * v)) / texel - 0.5);
        const b = xi < 0 || yi < 0 || xi >= size || yi >= size ? 0 : bucket.mask[yi * size + xi];
        diff += Math.abs(exact.mask[y * size + x] - b);
        sum += exact.mask[y * size + x];
      }
    }
    assert.ok(diff / sum < 0.01, `phi ${phi}: relative difference ${diff / sum}`);
    near(exact.share, bucket.share, 1e-3);
  }
});

test('the pattern of a cut pupil sums to the flat spectrum energy and differs from the iris pattern', () => {
  const rig = dgauss();
  const lambdas = wavelengthSamples(3);
  const m = starburstCutMask(rig, starburstCutGrid(rig, 20), 0, 256);
  const cut = starburstTexture(rig, lambdas, 256, m.mask);
  const iris = starburstTexture({ ...rig, starburst: { ...rig.starburst, falloff: 0 } }, lambdas, 256);
  const flat = starburstTexture({ ...rig, starburst: { ...rig.starburst, falloff: 0 } }, lambdas, 256, m.mask);
  let s = 0;
  let si = 0;
  let tv = 0;
  for (let i = 1; i < flat.data.length; i += 3) {
    s += flat.data[i];
    si += iris.data[i];
  }
  for (let i = 1; i < flat.data.length; i += 3) tv += Math.abs(flat.data[i] / s - iris.data[i] / si);
  near(s, si, 0.05 * si);
  assert.ok(tv / 2 > 0.2, `total variation ${tv / 2}`);
  assert.equal(cut.size, 256);
  assert.throws(() => starburstTexture(rig, lambdas, 128, m.mask), /mask/);
});
