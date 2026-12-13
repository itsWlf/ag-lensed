// Sensor and film response (core/response.js): noise statistics against the Poissonian Gaussian model, determinism by seed and frame, grain statistics against the Boolean model, demosaic of flat fields and of edges, the optical low pass filter, and the highlight response.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import {
  sensorResponse, responseParams, grainTable, grainSigma, grainMoments, grainLookup, grainDensity, demosaicAt, packPattern, siteChannel,
  MOSAIC_PATTERNS, DEMOSAIC_METHODS, FLAG, lowbias32, hashUniform, rngHash, poissonSample, shoulder, desaturateHighlights, diskOverlap,
} from '../core/response.js';

// Returns a normalized rig with the given sensor response sections merged over the defaults, every section off unless given.
function rigWith(sections = {}, sensor = {}) {
  const raw = defaultRig();
  for (const [name, value] of Object.entries(sections)) raw.sensor[name] = { ...raw.sensor[name], ...value };
  Object.assign(raw.sensor, sensor);
  return normalizeRig(raw);
}

function flat(width, height, rgb) {
  const data = new Float32Array(width * height * 3);
  for (let i = 0; i < width * height; i++) data.set(rgb, i * 3);
  return { width, height, data };
}

function stats(values) {
  let s = 0;
  for (const v of values) s += v;
  const mean = s / values.length;
  let q = 0;
  for (const v of values) q += (v - mean) ** 2;
  return { mean, variance: q / (values.length - 1) };
}

// Values of channel c of an RGB array.
function channel(data, c) {
  const out = new Float64Array(data.length / 3);
  for (let i = 0; i < out.length; i++) out[i] = data[i * 3 + c];
  return out;
}

const SIZE = 128;

test('the response sections validate with their defaults and reject bad values', () => {
  assert.equal(validateRig(defaultRig()).ok, true);
  const bad = defaultRig();
  bad.sensor.mosaic.pattern = 'rgbg';
  bad.sensor.highlights.shoulderWhite = 1;
  bad.sensor.noise.prnu = 1;
  const v = validateRig(bad);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => e.startsWith('sensor.mosaic')));
  assert.ok(v.errors.some((e) => e.startsWith('sensor.highlights')));
  assert.ok(v.errors.some((e) => e.startsWith('sensor.noise')));
});

test('lowbias32 is a bijection on a sample and uniforms lie in (0, 1)', () => {
  const seen = new Set();
  for (let i = 0; i < 4096; i++) seen.add(lowbias32(i));
  assert.equal(seen.size, 4096);
  assert.ok(hashUniform(0) > 0 && hashUniform(0xffffffff) < 1);
});

test('Poisson draws have mean and variance mu in both branches', () => {
  for (const mu of [0.5, 4, 20, 32, 33, 400]) {
    const values = [];
    for (let i = 0; i < 40000; i++) {
      const u = hashUniform(rngHash(7, 0, 0, i, 0));
      const u2 = hashUniform(rngHash(7, 0, 3, i, 0));
      const z = Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * u2);
      values.push(poissonSample(mu, u, z));
    }
    const s = stats(values);
    assert.ok(Math.abs(s.mean - mu) < 4 * Math.sqrt(mu / values.length), `mean ${s.mean} for mu ${mu}`);
    assert.ok(Math.abs(s.variance / mu - 1) < 0.04, `variance ${s.variance} for mu ${mu}`);
  }
});

test('shot noise variance in electrons equals the signal, plus the read noise floor (photon transfer, EMVA 1288)', () => {
  const k = 2000;
  // The response clips at 0, so read noise is measured on a signal that keeps every sample above 0; Poisson samples are never negative.
  for (const [mu, read] of [[60, 3], [2, 0], [10, 0], [30, 0], [100, 0], [5000, 0], [100, 5], [5000, 12]]) {
    const rig = rigWith({ photosite: { electronsPerUnit: k, fullWellElectrons: 1e6 }, noise: { enabled: true, readElectrons: read, seed: 11 } });
    const out = sensorResponse(flat(SIZE, SIZE, [mu / k, mu / k, mu / k]), rig, 3);
    for (let c = 0; c < 3; c++) {
      const s = stats(channel(out.noise, c).map((v) => v * k));
      const expected = mu + read * read;
      assert.ok(Math.abs(s.variance / expected - 1) < 0.04, `mu ${mu} read ${read} channel ${c}: variance ${s.variance} e^2, expected ${expected}`);
      assert.ok(Math.abs(s.mean) < 4 * Math.sqrt(expected / (SIZE * SIZE)) + 1e-3, `mu ${mu} read ${read}: mean noise ${s.mean} e`);
    }
  }
});

test('the noise gain scales the noise standard deviation and the shot switch removes shot noise', () => {
  const rig = rigWith({ noise: { enabled: true, readElectrons: 0, gain: 2, seed: 4 } });
  const k = rig.sensor.photosite.electronsPerUnit;
  const mu = 400;
  const out = sensorResponse(flat(SIZE, SIZE, [mu / k, mu / k, mu / k]), rig, 0);
  const s = stats(channel(out.noise, 1).map((v) => v * k));
  assert.ok(Math.abs(s.variance / (4 * mu) - 1) < 0.04);
  const off = sensorResponse(flat(16, 16, [0.2, 0.2, 0.2]), rigWith({ noise: { enabled: true, shot: false, readElectrons: 0 } }), 0);
  assert.ok(off.noise.every((v) => v === 0));
});

test('fixed pattern noise is the same in every frame and has the set row, column, and gain spreads', () => {
  const rig = rigWith({ noise: { enabled: true, shot: false, readElectrons: 0, rowElectrons: 4, columnElectrons: 2, seed: 21 } });
  const k = rig.sensor.photosite.electronsPerUnit;
  // A pedestal of 500 electrons keeps the offsets above the clip at 0.
  const pedestal = 500 / k;
  const a = sensorResponse(flat(256, 256, [pedestal, pedestal, pedestal]), rig, 1);
  const b = sensorResponse(flat(256, 256, [pedestal, pedestal, pedestal]), rig, 2);
  assert.deepEqual(a.noise, b.noise);
  const rowMeans = [];
  for (let y = 0; y < 256; y++) {
    let s = 0;
    for (let x = 0; x < 256; x++) s += a.noise[(y * 256 + x) * 3] * k;
    rowMeans.push(s / 256);
  }
  // A row mean holds the row offset plus the mean of 256 column offsets, whose variance is 4 / 256.
  assert.ok(Math.abs(stats(rowMeans).variance / 16 - 1) < 0.2);
  const prnu = rigWith({ noise: { enabled: true, shot: false, readElectrons: 0, prnu: 0.01, seed: 5 } });
  const mu = 10000;
  const p = sensorResponse(flat(SIZE, SIZE, [mu / k, mu / k, mu / k]), prnu, 9);
  assert.ok(Math.abs(stats(channel(p.noise, 0).map((v) => v * k)).variance / (0.01 * mu) ** 2 - 1) < 0.05);
});

test('the response is deterministic by seed and frame', () => {
  const rig = rigWith({ noise: { enabled: true, seed: 3 }, grain: { enabled: true, seed: 8 }, mosaic: { enabled: true } });
  const image = flat(24, 16, [0.2, 0.3, 0.1]);
  const a = sensorResponse(image, rig, 12);
  const b = sensorResponse(image, rig, 12);
  assert.deepEqual(a.image, b.image);
  const c = sensorResponse(image, rig, 13);
  assert.notDeepEqual(a.noise, c.noise);
  assert.notDeepEqual(a.grain, c.grain);
  const d = sensorResponse(image, rigWith({ noise: { enabled: true, seed: 4 }, grain: { enabled: true, seed: 8 }, mosaic: { enabled: true } }), 12);
  assert.notDeepEqual(a.noise, d.noise);
  assert.deepEqual(a.response, d.response);
});

test('source plus response plus noise plus grain equals the image', () => {
  const rig = rigWith({
    olpf: { enabled: true }, mosaic: { enabled: true }, noise: { enabled: true, seed: 1 }, grain: { enabled: true, seed: 2 },
    highlights: { enabled: true, shoulder: true },
  });
  const image = flat(32, 24, [0.4, 0.5, 0.6]);
  for (let i = 0; i < 20; i++) image.data.set([20, 12, 3], (300 + i) * 3);
  const out = sensorResponse(image, rig, 5);
  for (let i = 0; i < image.data.length; i++) {
    const sum = image.data[i] + out.response[i] + out.noise[i] + out.grain[i];
    assert.ok(Math.abs(sum - out.image[i]) <= 1e-5 * Math.max(1, Math.abs(out.image[i])));
  }
});

test('demosaic of a flat field returns the flat field for every pattern and method, edges included', () => {
  const rgb = [0.3, 0.6, 0.9];
  for (const pattern of MOSAIC_PATTERNS) {
    for (const demosaic of DEMOSAIC_METHODS) {
      for (const [w, h] of [[17, 13], [8, 6], [3, 3]]) {
        const rig = rigWith({ mosaic: { enabled: true, pattern, demosaic } });
        const out = sensorResponse(flat(w, h, rgb), rig, 0);
        let worst = 0;
        for (let i = 0; i < out.image.length; i++) worst = Math.max(worst, Math.abs(out.image[i] - rgb[i % 3]));
        assert.ok(worst < 1e-6, `${pattern} ${demosaic} ${w} by ${h}: ${worst}`);
      }
    }
  }
});

test('the mosaic records one channel per photosite in the pattern order', () => {
  const p = packPattern('grbg');
  assert.deepEqual([siteChannel(p, 0, 0), siteChannel(p, 1, 0), siteChannel(p, 0, 1), siteChannel(p, 1, 1)], [1, 0, 2, 1]);
  // A pure red edge gives partial red at the edge with bilinear interpolation, and none away from it.
  const rig = rigWith({ mosaic: { enabled: true, demosaic: 'bilinear' } });
  const P = responseParams(rig, 0, 16, 16);
  const data = new Float32Array(16 * 16 * 3);
  for (let y = 0; y < 16; y++) for (let x = 8; x < 16; x++) data[(y * 16 + x) * 3] = siteChannel(P.pattern, x, y) === 0 ? 1 : 0;
  const mosaic = { width: 16, height: 16, data };
  assert.deepEqual(demosaicAt(mosaic, 2, 4, P), [0, 0, 0]);
  // Column 7 is a green photosite whose right neighbor is red.
  assert.deepEqual(demosaicAt(mosaic, 7, 4, P), [0.5, 0, 0]);
});

// The largest departure of a channel from the pixel's channel mean over the image, and the mean of that departure over the pixel's mean (at least floor), for a gray scene.
function chroma(out, width, height, margin, floor) {
  let worst = 0;
  let sum = 0;
  let n = 0;
  for (let y = margin; y < height - margin; y++) {
    for (let x = margin; x < width - margin; x++) {
      const p = (y * width + x) * 3;
      const c = [out[p], out[p + 1], out[p + 2]];
      const m = (c[0] + c[1] + c[2]) / 3;
      const e = Math.max(...c.map((v) => Math.abs(v - m)));
      worst = Math.max(worst, e);
      sum += e / Math.max(m, floor);
      n++;
    }
  }
  return { worst, mean: sum / n };
}

test('AHD interpolates along a straight edge, so a gray step keeps no color', () => {
  // A gray step of 12 to 0.4 across columns, then across rows: bilinear and Malvar interpolate across it and leave color at the edge, AHD none.
  for (const across of [true, false]) {
    const image = flat(24, 24, [0.4, 0.4, 0.4]);
    for (let y = 0; y < 24; y++) for (let x = 0; x < 24; x++) if ((across ? x : y) < 11) image.data.set([12, 12, 12], (y * 24 + x) * 3);
    const errors = {};
    for (const demosaic of DEMOSAIC_METHODS) errors[demosaic] = chroma(sensorResponse(image, rigWith({ mosaic: { enabled: true, demosaic } }), 0).image, 24, 24, 3, 0.4).worst;
    assert.ok(errors.ahd < 1e-6, `AHD leaves ${errors.ahd} of color at the edge`);
    assert.ok(errors.malvar > 1 && errors.bilinear > 1, `bilinear ${errors.bilinear}, Malvar ${errors.malvar}`);
  }
});

test('behind the low pass filter AHD keeps a clipped disc gray where Malvar colors its edge', () => {
  // A gray disc at 15 on 0.3, through the low pass filter and the mosaic: the mean color error of AHD is under a quarter of Malvar's, and no channel of a lit pixel is clipped to 0.
  const image = flat(48, 48, [0.3, 0.3, 0.3]);
  for (let y = 0; y < 48; y++) for (let x = 0; x < 48; x++) if (Math.hypot(x + 0.5 - 24.3, y + 0.5 - 23.7) < 9) image.data.set([15, 15, 15], (y * 48 + x) * 3);
  const run = (demosaic) => sensorResponse(image, rigWith({ olpf: { enabled: true }, mosaic: { enabled: true, demosaic } }), 0).image;
  const ahd = run('ahd');
  const malvar = run('malvar');
  const [a, m] = [chroma(ahd, 48, 48, 0, 0.3), chroma(malvar, 48, 48, 0, 0.3)];
  assert.ok(a.mean < 0.25 * m.mean, `AHD mean color error ${a.mean}, Malvar ${m.mean}`);
  for (let p = 0; p < 48 * 48; p++) assert.ok(Math.min(ahd[p * 3], ahd[p * 3 + 1], ahd[p * 3 + 2]) > 0, `pixel ${p} has a channel at 0`);
});

test('the optical low pass filter spreads a point into four spots and removes the Nyquist frequency', () => {
  const rig = rigWith({ olpf: { enabled: true, spacingPx: 1 } });
  const image = flat(9, 9, [0, 0, 0]);
  image.data.set([16, 16, 16], (4 * 9 + 4) * 3);
  const out = sensorResponse(image, rig, 0);
  const weights = [1, 2, 1, 2, 4, 2, 1, 2, 1];
  let total = 0;
  for (let j = -1; j <= 1; j++) {
    for (let i = -1; i <= 1; i++) {
      const v = out.image[((4 + j) * 9 + 4 + i) * 3];
      assert.ok(Math.abs(v - weights[(j + 1) * 3 + i + 1]) < 1e-5);
      total += v;
    }
  }
  assert.ok(Math.abs(total - 16) < 1e-4);
  const stripes = flat(12, 6, [0, 0, 0]);
  for (let y = 0; y < 6; y++) for (let x = 0; x < 12; x += 2) stripes.data.set([1, 1, 1], (y * 12 + x) * 3);
  const s = sensorResponse(stripes, rig, 0);
  for (let x = 1; x < 11; x++) assert.ok(Math.abs(s.image[(3 * 12 + x) * 3] - 0.5) < 1e-6);
});

test('photosites clip at full well, clipped highlights desaturate to white, and the shoulder rolls off with slope 1', () => {
  const rig = rigWith({ photosite: { fullWellElectrons: 20000, electronsPerUnit: 2000 }, highlights: { enabled: true, desaturation: 1, desaturationStart: 0.8, shoulder: false } });
  const out = sensorResponse(flat(4, 4, [30, 12, 2]), rig, 0);
  // Red clips at 10; the pixel is at the clip value, so it blends fully to white.
  for (let c = 0; c < 3; c++) assert.ok(Math.abs(out.image[c] - 10) < 1e-5);
  const below = sensorResponse(flat(4, 4, [5, 2, 1]), rig, 0);
  assert.ok(Math.abs(below.image[0] - 5) < 1e-6 && Math.abs(below.image[1] - 2) < 1e-6);
  const P = responseParams(rigWith({ highlights: { enabled: true, shoulder: true, shoulderStart: 4, shoulderWhite: 16 } }), 0);
  assert.equal(shoulder(3, P), 3);
  const h = 1e-4;
  assert.ok(Math.abs((shoulder(4 + h, P) - shoulder(4, P)) / h - 1) < 1e-3);
  assert.ok(shoulder(1000, P) <= 16 && shoulder(1000, P) > 15.9);
  assert.ok(shoulder(10, P) < 10);
  const rgb = desaturateHighlights([1, 0.5, 0.2], responseParams(rig, 0));
  assert.deepEqual(rgb, [1, 0.5, 0.2]);
});

test('grain has zero mean and the standard deviation and adjacent correlation of its table at every exposure', () => {
  const rig = rigWith({ grain: { enabled: true, seed: 17 } }, { width: 6, height: 4.5, cols: 128, rows: 96 });
  const table = grainTable(rig);
  const P = responseParams(rig, 0);
  let previous = 0;
  // From 0.18 up the grain never reaches the clip at 0.
  for (const v of [0.18, 1, 8, 50]) {
    const out = sensorResponse(flat(128, 96, [v, v, v]), rig, 2, table);
    for (let c = 0; c < 3; c++) {
      const g = channel(out.grain, c);
      const s = stats(g);
      const sigma = grainSigma(table.data, c, v, P);
      assert.ok(Math.abs(Math.sqrt(s.variance) / sigma - 1) < 0.03, `v ${v} channel ${c}: std ${Math.sqrt(s.variance)}, model ${sigma}`);
      assert.ok(Math.abs(s.mean) < 5 * sigma / Math.sqrt(g.length));
      const [, t] = grainLookup(table.data, c, grainDensity(v, P));
      let cov = 0;
      let n = 0;
      for (let y = 0; y < 96; y++) for (let x = 0; x < 127; x++) { cov += (g[y * 128 + x] - s.mean) * (g[y * 128 + x + 1] - s.mean); n++; }
      const rho = cov / n / s.variance;
      assert.ok(Math.abs(rho - (2 * t) / (1 + 2 * t * t)) < 0.03, `v ${v} channel ${c}: adjacent correlation ${rho}`);
    }
    const sigmaG = grainSigma(table.data, 1, v, P);
    assert.ok(sigmaG > previous, 'grain grows with exposure');
    previous = sigmaG;
  }
});

test('grain is set in micrometers on the film, so a larger format at the same pixel count has less grain per pixel', () => {
  const small = rigWith({ grain: { enabled: true } }, { width: 12, height: 9, cols: 64, rows: 48 });
  const large = rigWith({ grain: { enabled: true } }, { width: 24, height: 18, cols: 64, rows: 48 });
  const P = responseParams(small, 0);
  const ratio = grainSigma(grainTable(small).data, 1, 0.18, P) / grainSigma(grainTable(large).data, 1, 0.18, P);
  assert.ok(Math.abs(ratio - 2) < 0.02, `ratio ${ratio}`);
});

test('the grain table matches a direct simulation of the Boolean model of disks', () => {
  // Disks of radius R pixels with centers from a Poisson process of intensity lambda = D ln(10) / (pi R^2); each pixel takes the covered fraction of a 16 by 16 lattice of points.
  const R = 0.35;
  const D = 0.8;
  const W = 48;
  const S = 16;
  const lambda = (D * Math.LN10) / (Math.PI * R * R);
  let state = 12345;
  const rand = () => {
    state = lowbias32(state + 0x9e3779b9);
    return hashUniform(state);
  };
  const poisson = (mu) => {
    let k = 0;
    let p = Math.exp(-mu);
    let F = p;
    const u = rand();
    while (u > F) { k++; p *= mu / k; F += p; }
    return k;
  };
  const coverage = [];
  const pairs = [];
  for (let run = 0; run < 4; run++) {
    const cell = 2 * R;
    const nCells = Math.ceil((W + 4 * R) / cell);
    const grid = Array.from({ length: nCells * nCells }, () => []);
    for (let j = 0; j < nCells; j++) {
      for (let i = 0; i < nCells; i++) {
        const k = poisson(lambda * cell * cell);
        for (let n = 0; n < k; n++) grid[j * nCells + i].push([-2 * R + (i + rand()) * cell, -2 * R + (j + rand()) * cell]);
      }
    }
    const covered = (px, py) => {
      const ci = Math.floor((px + 2 * R) / cell);
      const cj = Math.floor((py + 2 * R) / cell);
      for (let j = cj - 1; j <= cj + 1; j++) {
        for (let i = ci - 1; i <= ci + 1; i++) {
          if (i < 0 || j < 0 || i >= nCells || j >= nCells) continue;
          for (const [gx, gy] of grid[j * nCells + i]) if ((gx - px) ** 2 + (gy - py) ** 2 < R * R) return true;
        }
      }
      return false;
    };
    const u = new Float64Array(W * W);
    for (let y = 0; y < W; y++) {
      for (let x = 0; x < W; x++) {
        let c = 0;
        for (let b = 0; b < S; b++) for (let a = 0; a < S; a++) if (covered(x + (a + 0.5) / S, y + (b + 0.5) / S)) c++;
        u[y * W + x] = c / (S * S);
      }
    }
    for (let y = 0; y < W; y++) for (let x = 0; x < W; x++) {
      coverage.push(u[y * W + x]);
      if (x + 1 < W) pairs.push([u[y * W + x], u[y * W + x + 1]]);
    }
  }
  const s = stats(coverage);
  const q = 10 ** -D;
  assert.ok(Math.abs(s.mean - (1 - q)) < 0.005, `mean coverage ${s.mean}, model ${1 - q}`);
  const [m] = grainMoments(R, [D]);
  const model = q * q * m.F * m.F;
  assert.ok(Math.abs(s.variance / model - 1) < 0.08, `variance ${s.variance}, model ${model}`);
  let cov = 0;
  for (const [a, b] of pairs) cov += (a - s.mean) * (b - s.mean);
  const rho = cov / pairs.length / s.variance;
  assert.ok(Math.abs(rho - m.rho) < 0.04, `adjacent correlation ${rho}, model ${m.rho}`);
  assert.ok(diskOverlap(0) === 1 && diskOverlap(2) === 0);
});

test('every flag of the parameters follows its section', () => {
  const P = responseParams(rigWith({ mosaic: { enabled: true, demosaic: 'bilinear' }, highlights: { enabled: true, clip: false } }), 7);
  assert.equal(P.flags & FLAG.mosaic, FLAG.mosaic);
  assert.equal(P.flags & FLAG.malvar, 0);
  assert.equal(P.flags & FLAG.clip, 0);
  assert.equal(P.frame, 7);
  assert.equal(responseParams(rigWith(), -1).frame, 0xffffffff);
});

test('the recorded image is never negative: black with noise, grain, and the mosaic stays at 0 or above', () => {
  const rig = rigWith({ noise: { enabled: true, readElectrons: 12, rowElectrons: 4, columnElectrons: 2, seed: 2 }, grain: { enabled: true, seed: 3 }, mosaic: { enabled: true } });
  for (const v of [0, 1e-4, 0.01]) {
    const out = sensorResponse(flat(64, 48, [v, v, v]), rig, 5);
    assert.ok(out.image.every((x) => x >= 0), `v ${v}: smallest ${Math.min(...out.image)}`);
  }
});
