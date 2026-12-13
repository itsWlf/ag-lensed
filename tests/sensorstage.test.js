import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import { enumerateGhosts } from '../core/ghosts.js';
import { encounterSequence, traceRay, propagateToZ } from '../core/trace.js';
import { paraxialTrace } from '../core/sensor.js';
import {
  sensorStageSplats, splatDensity, emitterFactor, sensorStageGeometry, bloomLayer, bloomTiles, bloomExtent, bloomCoreScale,
  bloomCoreDensity, bloomTailDensity, bloomDensity, BLOOM_CORE_SCALES, BLOOM_CORE_REACH, BLOOM_TAIL_REACH,
} from '../core/sensorstage.js';
import { deliveredShare } from '../core/starburst.js';
import { readJSON, near } from './fixtures/helpers.js';

const dgauss = () => normalizeRig(readJSON('lenses/dgauss.50mm.json'));

test('sensor reflection ghosts: one per refractive surface, none at the stop', () => {
  for (const raw of [readJSON('lenses/dgauss.50mm.json'), defaultRig()]) {
    const lens = normalizeRig(raw).lens;
    const count = lens.surfaces.length;
    const refractive = lens.surfaces.map((s, k) => (s.type === 'stop' ? -1 : k)).filter((k) => k >= 0);
    const sensor = enumerateGhosts(lens).filter((g) => g.id.startsWith('s-'));
    assert.equal(sensor.length, refractive.length);
    assert.deepEqual(sensor.map((g) => g.reflectAt[1]), refractive);
    for (const g of sensor) {
      assert.equal(g.reflectAt[0], count);
      assert.equal(g.id, `s-${g.reflectAt[1]}`);
      assert.notEqual(lens.surfaces[g.reflectAt[1]].type, 'stop');
    }
  }
});

test('a sensor reflection path passes the lens, reflects at the sensor, returns to surface i, and comes back', () => {
  const lens = dgauss().lens;
  const n = lens.surfaces.length;
  const seq = encounterSequence(lens, { reflectAt: [n, 8] });
  assert.deepEqual(seq.map((e) => e.surface), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 10, 9, 8, 9, 10]);
  assert.deepEqual(seq.map((e) => e.reflect), seq.map((e) => e.surface === 11 || (e.surface === 8 && !e.forward)));
  assert.throws(() => encounterSequence(lens, { reflectAt: [n, 5] }), /stop/);
  assert.throws(() => encounterSequence(lens, { reflectAt: [n + 1, 3] }));
  assert.throws(() => encounterSequence({ surfaces: lens.surfaces }, { reflectAt: [n, 3] }));
});

test('sensor reflection ghosts of the double Gauss land on the sensor and scale with sensor.reflectance', () => {
  const rig = dgauss();
  const lens = rig.lens;
  const para = paraxialTrace(lens, 550);
  const hw = 0.5 * rig.sensor.width;
  const hh = 0.5 * rig.sensor.height;
  const doubled = normalizeRig({ ...readJSON('lenses/dgauss.50mm.json'), sensor: { ...rig.sensor, z: rig.sensor.z, reflectance: 0.08 } });
  for (const g of enumerateGhosts(lens).filter((x) => x.id.startsWith('s-'))) {
    let landed = 0;
    for (const f of [0.1, 0.4, 0.7]) {
      const origin = [f * para.entrancePupilRadius, 0.3 * f * para.entrancePupilRadius, -10];
      const dir = [0.02, -0.01, 1];
      const r = traceRay(lens, origin, dir, 550, { reflectAt: g.reflectAt });
      if (!r.alive) continue;
      assert.ok(r.dir[2] > 0, `${g.id} ends traveling toward the sensor`);
      const hit = propagateToZ(r.pos, r.dir, rig.sensor.z);
      assert.ok(hit, `${g.id} reaches the sensor plane`);
      if (Math.abs(hit[0]) <= hw && Math.abs(hit[1]) <= hh) landed++;
      const r2 = traceRay(doubled.lens, origin, dir, 550, { reflectAt: g.reflectAt });
      near(r2.throughput / r.throughput, 2, 1e-9, `${g.id} throughput ratio`);
      assert.ok(r.throughput > 0 && r.throughput <= 0.04);
    }
    assert.ok(landed > 0, `ghost ${g.id} lands on the sensor`);
  }
});

test('old rigs normalize with the new sensor defaults', () => {
  const old = defaultRig();
  old.sensor = { width: 36, height: 24, cols: 1920, rows: 1280, z: 'auto', focusDistanceMm: 1e9 };
  assert.deepEqual(validateRig(old), { ok: true, errors: [], warnings: [] });
  const r = normalizeRig(old);
  assert.equal(r.sensor.reflectance, 0.04);
  assert.deepEqual(r.sensor.bloom, { enabled: true, gain: 0.02, radiusPx: 3, threshold: 1, tailFraction: 0.3, tailExponent: 3 });
  assert.equal(r.render.primarySource, 'none');
  assert.deepEqual(r.sensor.halation, { enabled: false, gain: 0.01, radiusPx: 12, tint: [1, 0.25, 0.1] });
  const partial = defaultRig();
  partial.sensor.bloom = { radiusPx: 5 };
  assert.equal(normalizeRig(partial).sensor.bloom.radiusPx, 5);
  assert.equal(normalizeRig(partial).sensor.bloom.gain, 0.02);
  assert.deepEqual(validateRig(readJSON('lenses/dgauss.50mm.json')), { ok: true, errors: [], warnings: [] });
});

test('the sensor plane is attached to the normalized lens and never serialized', () => {
  const r = dgauss();
  assert.deepEqual(r.lens.sensorPlane, { z: r.sensor.z, reflectance: 0.04, irCut: r.sensor.irCut, activeArea: null });
  assert.equal(Object.keys(r.lens).includes('sensorPlane'), false);
  assert.equal(JSON.stringify(r).includes('sensorPlane'), false);
});

test('sensor validation rejects bad values and accepts sensor ghost overrides', () => {
  const cases = [
    (s) => { s.reflectance = -0.1; },
    (s) => { s.reflectance = 1.5; },
    (s) => { s.bloom.enabled = 'yes'; },
    (s) => { s.bloom.radiusPx = 0; },
    (s) => { s.bloom.threshold = -1; },
    (s) => { s.bloom.gain = -1; },
    (s) => { s.bloom.tailFraction = 1.5; },
    (s) => { s.bloom.tailExponent = 2; },
    (s) => { s.halation.radiusPx = 1; },
    (s) => { s.halation.tint = [1, 1]; },
    (s) => { s.halation.tint = [1, -1, 0]; },
  ];
  for (const mutate of cases) {
    const rig = defaultRig();
    mutate(rig.sensor);
    const v = validateRig(rig);
    assert.equal(v.ok, false, mutate.toString());
    assert.ok(v.errors.some((e) => e.startsWith('sensor.')), v.errors.join('; '));
  }
  const ok = defaultRig();
  ok.ghosts.overrides = { 's-1': { enabled: false } };
  assert.equal(validateRig(ok).ok, true);
  ok.ghosts.overrides = { 's-x': { enabled: false } };
  assert.equal(validateRig(ok).ok, false);
  for (const source of ['none', 'emitters', 'relensed']) {
    const rig = defaultRig();
    rig.render.primarySource = source;
    assert.equal(validateRig(rig).ok, true, source);
  }
  const bad = defaultRig();
  bad.render.primarySource = 'disks';
  assert.ok(validateRig(bad).errors.some((e) => e.startsWith('render.primarySource')));
});

// Sums color times the kernel at every pixel center of the sensor near a splat, times the pixel area.
function pixelEnergy(rig, sp) {
  const s = rig.sensor;
  const pw = s.width / s.cols;
  const ph = s.height / s.rows;
  const sum = [0, 0, 0];
  const c0 = Math.floor((0.5 - (sp.x + sp.support) / s.width) * s.cols) - 1;
  const c1 = Math.ceil((0.5 - (sp.x - sp.support) / s.width) * s.cols) + 1;
  const r0 = Math.floor((0.5 + (sp.y - sp.support) / s.height) * s.rows) - 1;
  const r1 = Math.ceil((0.5 + (sp.y + sp.support) / s.height) * s.rows) + 1;
  for (let row = r0; row <= r1; row++) {
    for (let col = c0; col <= c1; col++) {
      const x = (0.5 - (col + 0.5) / s.cols) * s.width;
      const y = ((row + 0.5) / s.rows - 0.5) * s.height;
      const v = splatDensity(sp, Math.hypot(x - sp.x, y - sp.y)) * pw * ph;
      for (let c = 0; c < 3; c++) sum[c] += sp.color[c] * v;
    }
  }
  return sum;
}

test('halation integrates to its documented energy within 1 percent', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  raw.sensor.halation = { enabled: true, gain: 0.05, radiusPx: 12, tint: [1, 0.25, 0.1] };
  const rig = normalizeRig(raw);
  const { efl } = sensorStageGeometry(rig);
  const radiance = [20000, 10000, 5000];
  for (const angularRadius of [0, 0.0005, 0.004]) {
    const e = { dir: [0.05, -0.03, -1], distanceMm: 1e9, radiance, angularRadius };
    const k = emitterFactor(rig, e, efl);
    const { halation } = sensorStageSplats(rig, [e]);
    assert.equal(halation.length, 1);
    const ha = rig.sensor.halation;
    const gotH = pixelEnergy(rig, halation[0]);
    for (let c = 0; c < 3; c++) {
      // The splat carries the share of the source's light its direct path delivers.
      const wantH = ha.gain * ha.tint[c] * deliveredShare(rig, e, new Map()) * k * radiance[c];
      near(gotH[c], wantH, 0.01 * wantH, `halation channel ${c} at angular radius ${angularRadius}`);
    }
  }
});

test('halation radius is h in sensor pixels, and splats follow the enable and the sensor', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  raw.sensor.halation = { enabled: true, gain: 0.05, radiusPx: 12, tint: [1, 0.25, 0.1] };
  const rig = normalizeRig(raw);
  const geo = sensorStageGeometry(rig);
  near(geo.halationScale, rig.sensor.halation.radiusPx * geo.pixelMm, 1e-12, 'halation scale');
  const dim = { dir: [0, 0, -1], radiance: [0.5, 2, 0.5], angularRadius: 0 };
  assert.equal(sensorStageSplats(rig, [dim]).halation.length, 1);
  // An emitter at 60 degrees images far outside the frame.
  const off = { dir: [Math.sin(Math.PI / 3), 0, -Math.cos(Math.PI / 3)], radiance: [100, 100, 100], angularRadius: 0 };
  assert.equal(sensorStageSplats(rig, [off]).halation.length, 0);
  assert.equal(sensorStageSplats(dgauss(), [dim]).halation.length, 0);
});

// Integrates a radial density over the plane by the midpoint rule in r.
function radialIntegral(density, reach, steps = 200000) {
  let sum = 0;
  const dr = reach / steps;
  for (let i = 0; i < steps; i++) {
    const r = (i + 0.5) * dr;
    sum += 2 * Math.PI * r * density(r) * dr;
  }
  return sum;
}

test('the bloom core and tail each integrate to 1 over their support', () => {
  const bloom = dgauss().sensor.bloom;
  for (const a of [0.5, 1, 7.3]) {
    near(radialIntegral((r) => bloomCoreDensity(r, a), BLOOM_CORE_REACH * a * 1.01), 1, 1e-4, `core at a = ${a}`);
    for (const n of [2.5, 3, 4.5]) {
      near(radialIntegral((r) => bloomTailDensity(r, a, n), BLOOM_TAIL_REACH * a * 1.01), 1, 1e-4, `tail at a = ${a}, n = ${n}`);
    }
    near(radialIntegral((r) => bloomDensity(r, a, bloom), BLOOM_TAIL_REACH * a * 1.01), 1, 1e-4, `bloom at a = ${a}`);
  }
});

test('the bloom extent grows with the log of the excess', () => {
  near(bloomExtent(0, 1), 1, 1e-12, 'at the threshold');
  near(bloomExtent(1, 1), 2, 1e-12, 'one stop over');
  near(bloomExtent(1023, 1), 11, 1e-12, 'ten stops over');
  near(bloomExtent(3, 0), 3, 1e-12, 'a threshold of 0 is taken as 1');
  near(bloomCoreScale(3, 1), 3 / BLOOM_CORE_SCALES, 1e-12, 'radiusPx is BLOOM_CORE_SCALES core scales at the threshold');
});

// A dark sensor image with one square source of side `size` at (cx, cy) and value v.
function sourceImage(width, height, cx, cy, size, v) {
  const data = new Float32Array(width * height * 3);
  for (let y = cy; y < cy + size; y++) for (let x = cx; x < cx + size; x++) data.fill(v, (y * width + x) * 3, (y * width + x) * 3 + 3);
  return { width, height, data };
}

test('bloom integrates to gain times the summed excess within 1 percent and falls off with distance', () => {
  const bloom = { ...dgauss().sensor.bloom, threshold: 1 };
  const W = 800;
  const profiles = {};
  for (const stops of [1, 10]) {
    const v = 2 ** stops;
    const image = sourceImage(W, W, 399, 399, 2, v);
    const { data } = bloomLayer(image, bloom);
    const got = [0, 0, 0];
    for (let i = 0; i < data.length; i += 3) for (let c = 0; c < 3; c++) got[c] += data[i + c];
    const want = bloom.gain * 4 * (v - bloom.threshold);
    for (let c = 0; c < 3; c++) near(got[c], want, 0.01 * want, `energy at ${stops} stops, channel ${c}`);
    const at = (dx) => data[(400 * W + 400 + dx) * 3 + 1];
    const p = [0, 10, 40].map((dx) => at(dx) / at(0));
    assert.ok(p[0] > p[1] && p[1] > p[2] && p[2] > 0, `profile at ${stops} stops falls off: ${p.join(', ')}`);
    profiles[stops] = p;
  }
  assert.ok(profiles[10][1] > 5 * profiles[1][1], 'a source 10 stops over bleeds further at 10 px');
  assert.ok(profiles[10][2] > 5 * profiles[1][2], 'a source 10 stops over bleeds further at 40 px');
});

test('bloom tiles take only the excess over the threshold, per channel', () => {
  const bloom = { ...dgauss().sensor.bloom, threshold: 1 };
  const image = { width: 4, height: 2, data: new Float32Array([0.5, 2, 0.5, 0.5, 0.5, 0.5, 0, 0, 0, 0, 0, 0, 0.5, 3, 0.5, 0, 0, 0, 0, 0, 0, 0.9, 0.9, 0.9]) };
  const tiles = bloomTiles(image, bloom);
  assert.equal(tiles.length, 1);
  near(tiles[0].energy[1], bloom.gain * 3, 1e-12, 'green excess');
  assert.deepEqual([tiles[0].energy[0], tiles[0].energy[2]], [0, 0]);
  near(tiles[0].y, (0.5 * 1 + 1.5 * 2) / 3, 1e-12, 'centroid weighted by excess luminance');
  assert.equal(bloomTiles(sourceImage(8, 8, 2, 2, 2, 0.99), bloom).length, 0);
});
