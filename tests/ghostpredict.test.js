// Checks core/ghostpredict.js on the double Gauss preset.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { predictGhosts, hullArea, levelRadius, sourceSamples } from '../core/ghostpredict.js';
import { normalizeRig } from '../core/rig.js';
import { stmapSetup, chiefSensorPointFromDirection } from '../core/stmap.js';
import { readRepo, near } from './fixtures/helpers.js';

const base = JSON.parse(readRepo('lenses/dgauss.50mm.json'));

function rigWith(iris) {
  const rig = structuredClone(base);
  rig.iris = { ...rig.iris, ...iris };
  return rig;
}

function dirAt(xDeg, yDeg) {
  const tx = Math.tan((xDeg * Math.PI) / 180);
  const ty = Math.tan((yDeg * Math.PI) / 180);
  const l = Math.hypot(tx, ty, 1);
  return [tx / l, ty / l, -1 / l];
}

test('hullArea of a unit square with interior points is 1', () => {
  near(hullArea([[0, 0], [1, 0], [1, 1], [0, 1], [0.5, 0.5], [0.2, 0.7]]), 1, 1e-12, 'area');
});

test('with a round iris every ghost center lies on the line through the source image, for a source off both axes', () => {
  const rig = rigWith({ blades: 0, fNumber: 4 });
  const p = predictGhosts(rig, dirAt(-9, 6), { grid: 24, coarseGrid: 32, energyGrid: 6 });
  assert.ok(p.ghosts.length > 10);
  for (const g of p.ghosts) assert.ok(Math.abs(g.offset) < 1e-6, `${g.id} offset ${g.offset}`);
});

test('the source center is the chief ray image within the spread of a small aperture', () => {
  const rig = rigWith({ blades: 0, fNumber: 8 });
  const d = dirAt(5, -3);
  const p = predictGhosts(rig, d, { paths: [], grid: 32, coarseGrid: 32, energyGrid: 6 });
  const r = normalizeRig(rig);
  const chief = chiefSensorPointFromDirection(r.lens, stmapSetup(r), d, 550);
  near(p.source.center[0], chief[0], 0.02, 'x');
  near(p.source.center[1], chief[1], 0.02, 'y');
});

test('a ghost footprint shrinks as the iris closes, and its energy ratio is positive and below 1', () => {
  const d = dirAt(0, 8);
  const open = predictGhosts(rigWith({ blades: 0, fNumber: 2.8 }), d, { grid: 24, coarseGrid: 32, energyGrid: 6 });
  const closed = predictGhosts(rigWith({ blades: 0, fNumber: 8 }), d, { grid: 24, coarseGrid: 32, energyGrid: 6 });
  const id = open.ghosts.slice().sort((a, b) => b.lumRatio - a.lumRatio)[0].id;
  const a = open.ghosts.find((g) => g.id === id);
  const b = closed.ghosts.find((g) => g.id === id);
  assert.ok(b && b.radius < a.radius, `${id}: ${b?.radius} vs ${a.radius}`);
  for (const g of open.ghosts) assert.ok(g.lumRatio > 0 && g.lumRatio < 1, `${g.id} ${g.lumRatio}`);
});

test('levelRadius of a uniformly filled disc of radius 2 is 2 within one profile bin', () => {
  const hits = [];
  for (let i = 0; i < 200; i++) for (let j = 0; j < 200; j++) {
    const x = -2 + (i + 0.5) * 0.02;
    const y = -2 + (j + 0.5) * 0.02;
    if (x * x + y * y <= 4) hits.push({ x: x + 1, y: y - 3, weight: 1 });
  }
  near(levelRadius(hits, [1, -3], 2), 2, 2 / 24, 'level radius');
});

test('sourceSamples spreads seven directions over the source disc', () => {
  const d = dirAt(3, -4);
  const s = sourceSamples(d, 0.01);
  assert.equal(s.length, 7);
  for (const v of s.slice(1)) near(Math.acos(v[0] * d[0] + v[1] * d[1] + v[2] * d[2]), 0.007, 1e-6, 'ring angle');
  assert.deepEqual(sourceSamples(d, 0), [d]);
});
