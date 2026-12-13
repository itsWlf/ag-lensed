// Edge flaring on the Double Gauss: what survives as an emitter moves to and past the frame edge (docs/EDGE.md).
// Every setting comes from lenses/dgauss.50mm.json through core/cutoff.js fieldContext.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { traceRay, propagateToZ } from '../core/trace.js';
import { fieldContext, rigPaths, createFieldTable, fieldReach } from '../core/cutoff.js';
import { readJSON } from './fixtures/helpers.js';

const DEG = Math.PI / 180;

// Largest relative change of total ghost throughput on the sensor between field angles 0.5 degrees apart, from 12 to 34 degrees.
// The largest measured step is 17 percent, at 24 degrees, where the compact ghost 6-8 crosses the sensor edge (docs/EDGE.md).
const MAX_STEP = 0.25;

const rig = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
const lens = rig.lens;
const ctx = fieldContext(rig);
const { paths, ids } = rigPaths(rig);
const efl = paraxialTrace(lens, 550).efl;
const halfFovX = Math.atan(0.5 * rig.sensor.width / efl);

// Unit direction toward an emitter at field angle theta along the azimuth phi of the ray slope (phi = 0 is a ray traveling toward +x).
function dirAt(theta, phi = 0) {
  const t = Math.tan(theta);
  const l = Math.hypot(t, 1);
  return [-t * Math.cos(phi) / l, -t * Math.sin(phi) / l, -1 / l];
}

// Traces a pupil grid of parallel rays at field angle theta (slope along +x) through one path.
// The grid covers every ray that can clear the first surface with nr by nt samples, or with upper only its upper tangential half, each cell counted twice, since the lens is rotationally symmetric.
// Returns per sample {x, y, throughput, sx, sy}, keeping rays that pass the iris, and the cell area.
function pupilGrid(path, theta, nr, nt, phi = 0, upper = false) {
  const tan = Math.tan(theta);
  const sd0 = lens.surfaces[0].semiDiameter;
  const half = sd0 + 3 * tan;
  const c = ctx.entranceZ * tan;
  const dr = (2 * half) / nr;
  const t0 = upper ? 0 : -sd0;
  const dt = (sd0 - t0) / nt;
  const back = ctx.startZ - ctx.entranceZ;
  const ax = Math.cos(phi);
  const ay = Math.sin(phi);
  const dir = [tan * ax, tan * ay, 1];
  const out = [];
  for (let j = 0; j < nt; j++) {
    for (let i = 0; i < nr; i++) {
      const r = c - half + (i + 0.5) * dr;
      const t = t0 + (j + 0.5) * dt;
      const x = ax * r - ay * t;
      const y = ay * r + ax * t;
      const res = traceRay(lens, [x + back * dir[0], y + back * dir[1], ctx.startZ], dir, ctx.lambdaNm, path);
      if (!res.alive || !res.stopUV || Math.hypot(res.stopUV[0], res.stopUV[1]) > ctx.irisRadius) continue;
      const s = propagateToZ(res.pos, res.dir, ctx.sensorZ);
      if (!s) continue;
      out.push({ x, y, throughput: res.throughput, sx: s[0], sy: s[1] });
    }
  }
  return { samples: out, cell: (upper ? 2 : 1) * dr * dt };
}

function onSensor(s) {
  return Math.abs(s.sx) <= 0.5 * rig.sensor.width && Math.abs(s.sy) <= 0.5 * rig.sensor.height;
}

// Throughput times pupil area reaching the sensor, per path, for a field along +x, from a 40 by 20 grid over the upper half of the pupil.
function sensorThroughput(theta) {
  return planeThroughput(theta, 40, 20).sensor;
}

// Throughput times pupil area per path, landing on the sensor and landing anywhere on the image plane, from an nr by nt grid over the upper half of the pupil.
function planeThroughput(theta, nr, nt) {
  const sensor = [];
  const image = [];
  for (const p of paths) {
    const g = pupilGrid(p, theta, nr, nt, 0, true);
    sensor.push(g.samples.reduce((a, s) => a + (onSensor(s) ? s.throughput : 0), 0) * g.cell);
    image.push(g.samples.reduce((a, s) => a + s.throughput, 0) * g.cell);
  }
  return { sensor, image };
}

test('at 1.2 times the half field of view the primary is off the sensor and ghosts still reach it', () => {
  const theta = 1.2 * halfFovX;
  const direct = pupilGrid(null, theta, 48, 48);
  assert.ok(direct.samples.length > 0, 'part of the pupil still passes on the direct path');
  assert.ok(direct.samples.every((s) => !onSensor(s)), 'the primary image is off the sensor');
  const reaching = [];
  paths.forEach((p, i) => {
    if (!p) return;
    const g = pupilGrid(p, theta, 32, 32);
    if (g.samples.some(onSensor)) reaching.push(ids[i]);
  });
  assert.ok(reaching.length >= 1, 'at least one ghost reaches the sensor');
  const table = createFieldTable(lens, paths, ctx);
  const reach = fieldReach(table, dirAt(theta), { irisRadius: ctx.irisRadius });
  assert.equal(reach.onSensor, true);
  assert.equal(reach.vignetted, false);
  for (const id of reaching) assert.ok(reach.paths[ids.indexOf(id)].onSensor, `fieldReach sees ghost ${id} on the sensor`);
});

test('the surviving pupil fraction decreases monotonically with field angle up to the mechanical cutoff', () => {
  const table = createFieldTable(lens, paths, ctx);
  const area = (theta) => {
    const g = pupilGrid(null, theta, 96, 48, 0, true);
    return g.samples.length * g.cell;
  };
  const a0 = area(0);
  let prev = 1;
  let reachedZero = false;
  for (let deg = 2; deg <= 34; deg += 2) {
    const f = area(deg * DEG) / a0;
    assert.ok(f < prev || (f === 0 && prev === 0), `pupil fraction at ${deg} deg (${f}) is below the one at ${deg - 2} deg (${prev})`);
    const core = fieldReach(table, dirAt(deg * DEG), { irisRadius: ctx.irisRadius }).pupilFraction;
    assert.ok(Math.abs(core - f) <= 0.03, `fieldReach pupil fraction ${core} matches ${f} at ${deg} deg`);
    if (f === 0) reachedZero = true;
    prev = f;
  }
  assert.ok(reachedZero, 'the direct path is fully vignetted by 34 degrees');
});

test('total ghost throughput on the sensor changes smoothly as the emitter crosses the frame edge', () => {
  const total = (deg) => sensorThroughput(deg * DEG).slice(1).reduce((a, b) => a + b, 0);
  let prev = total(12);
  let worst = { step: 0, deg: 12 };
  for (let deg = 12.5; deg <= 34; deg += 0.5) {
    const v = total(deg);
    const step = Math.abs(v - prev) / Math.max(v, prev);
    if (step > worst.step) worst = { step, deg };
    prev = v;
  }
  assert.ok(worst.step <= MAX_STEP, `largest step ${worst.step} at ${worst.deg} deg`);
  // A jump stays whole in one half of the interval; a steep continuous change splits between the halves.
  const a = total(worst.deg - 0.5);
  const m = total(worst.deg - 0.25);
  const b = total(worst.deg);
  const full = Math.abs(b - a);
  assert.ok(Math.max(Math.abs(m - a), Math.abs(b - m)) <= 0.8 * full, 'the largest step splits when the angle step halves');
});

test('the primary leaving the sensor does not change any ghost', () => {
  // Find the 0.25 degree interval where the primary image leaves the sensor.
  const step = 0.25 * DEG;
  let inside = 18 * DEG;
  while (sensorThroughput(inside + step)[0] > 0) inside += step;
  const outside = inside + step;
  const angles = [inside - step, inside, outside, outside + step];
  const planes = angles.map((a) => planeThroughput(a, 80, 40));
  const sensor = planes.map((v) => v.sensor);
  const image = planes.map((v) => v.image);
  assert.ok(sensor[1][0] > 0 && sensor[2][0] === 0, 'the primary leaves the sensor in this interval');
  // No ghost's throughput changes across that interval by more than twice its change across the neighboring intervals, so nothing jumps with the primary.
  // On the sensor this is checked for ghosts that land wholly on it at all four angles; a ghost that spills past the sensor edge, such as 1-2, is checked on the image plane only.
  // The tolerance of 3 percent of the ghost's own value covers the sampling noise of the 80 by 40 pupil grid.
  const jumps = (v, i) => Math.abs(v[2][i] - v[1][i]) <= 2 * Math.max(Math.abs(v[1][i] - v[0][i]), Math.abs(v[3][i] - v[2][i])) + 0.03 * Math.max(v[1][i], v[2][i]);
  for (let i = 1; i < paths.length; i++) {
    assert.ok(jumps(image, i), `ghost ${ids[i]} throughput on the image plane jumps across the primary exit`);
    const whole = angles.every((_, k) => sensor[k][i] >= 0.999 * image[k][i]);
    if (whole) assert.ok(jumps(sensor, i), `ghost ${ids[i]} throughput on the sensor jumps across the primary exit`);
  }
});

test('cullFade: 0 below the threshold, 1 a fade range above it, linear in stops between, and a hard switch at 0 stops', async () => {
  const { cullFade } = await import('../core/ghosts.js');
  assert.equal(cullFade(0.5e-5, 1e-5, 1), 0);
  assert.equal(cullFade(NaN, 1e-5, 1), 0);
  assert.equal(cullFade(1e-5, 1e-5, 1), 0);
  assert.ok(Math.abs(cullFade(Math.SQRT2 * 1e-5, 1e-5, 1) - 0.5) < 1e-12);
  assert.ok(Math.abs(cullFade(2e-5, 1e-5, 2) - 0.5) < 1e-12);
  assert.equal(cullFade(4e-5, 1e-5, 1), 1);
  assert.equal(cullFade(Infinity, 1e-5, 1), 1);
  assert.equal(cullFade(1e-5, 1e-5, 0), 1);
});
