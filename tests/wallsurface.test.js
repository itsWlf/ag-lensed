import { test } from 'node:test';
import assert from 'node:assert/strict';
import { besselJ, grooveOrder, latticeValue, NOISE_SLOPE_RMS, wallCells, wallNoise, wallSlopes, wallTiltedNormal, WALL_SURFACE_DEFAULTS } from '../core/wallsurface.js';
import { enumerateGhosts, ghostPath, ghostPathOf, remapGhostOverrides, wallGhostId } from '../core/ghosts.js';
import { normalizeRig, validateRig } from '../core/rig.js';
import { encounterSequence, traceRay } from '../core/trace.js';
import { encodeEncounters } from '../host/web/gpu/lensBuffers.js';
import { readJSON } from './fixtures/helpers.js';
import { paraxialTrace } from '../core/sensor.js';

test('wall surface: besselJ matches the tables and the order shares sum to 1', () => {
  // Abramowitz and Stegun, table 9.1.
  assert.ok(Math.abs(besselJ(0, 1) - 0.7651976866) < 1e-9);
  assert.ok(Math.abs(besselJ(1, 1) - 0.4400505857) < 1e-9);
  assert.ok(Math.abs(besselJ(5, 3) - 0.0430284348) < 1e-9);
  assert.ok(Math.abs(besselJ(-1, 1) + 0.4400505857) < 1e-9);
  let s = 0;
  for (let m = -30; m <= 30; m++) s += besselJ(m, 7.3) ** 2;
  assert.ok(Math.abs(s - 1) < 1e-12, `${s}`);
});

test('wall surface: the lattice values are those engine/lensed-core/src/wallsurface.rs checks', () => {
  assert.equal(latticeValue(0, 0, 1), -0.07215380668640137);
  assert.equal(latticeValue(-3, 7, 9), 0.27350473403930664);
  assert.deepEqual(wallNoise(1.3, 2.7, 5, 4), [-0.0769985687446594, 0.4878105099678039, -0.009174913930892939]);
});

test('wall surface: the noise is periodic around the wall and its u derivative has the rms NOISE_SLOPE_RMS', () => {
  const cells = 7;
  for (const u of [0.2, 3.9, -2.4]) {
    const a = wallNoise(u, 0.31, cells, 5);
    const b = wallNoise(u, 0.31 + cells, cells, 5);
    for (let k = 0; k < 3; k++) assert.ok(Math.abs(a[k] - b[k]) < 1e-12);
  }
  // A deterministic grid over many cells.
  let q = 0;
  let n = 0;
  for (let i = 0; i < 600; i++) {
    for (let j = 0; j < 600; j++) {
      const [, hu] = wallNoise(i * 0.137 + 0.01, j * 0.211 + 0.02, 97, 3);
      q += hu * hu;
      n++;
    }
  }
  const rms = Math.sqrt(q / n);
  assert.ok(Math.abs(rms / NOISE_SLOPE_RMS - 1) < 0.03, `${rms} against ${NOISE_SLOPE_RMS}`);
});

test('wall surface: a tilted normal leans by the slopes, the field gives slopes of rms wavinessRad, and the trace takes a tilt or the facets', () => {
  const hit = [12, 0, 5];
  const n0 = [-1, 0, 0];
  assert.deepEqual(wallTiltedNormal(hit, n0, 0, 0), n0);
  // e_theta at (12, 0) is (0, 1, 0): the normal leans by -tz along z and by -ts along e_theta.
  const n = wallTiltedNormal(hit, n0, 0.03, -0.02);
  const l = Math.hypot(1, 0.03, 0.02);
  assert.ok(Math.abs(n[0] + 1 / l) < 1e-15 && Math.abs(n[1] - 0.02 / l) < 1e-15 && Math.abs(n[2] + 0.03 / l) < 1e-15, `${n}`);
  // The field's slopes: a smooth wall gives none, and a wavy wall's rms slope along the axis is wavinessRad.
  assert.deepEqual(wallSlopes({ radiusMm: 12, wavinessRad: 0, wavinessMm: 2, seed: 1 }, [12, 0, 5]), [0, 0]);
  let q = 0;
  let count = 0;
  for (let k = 0; k < 4000; k++) {
    const theta = (k * 2.39996) % (2 * Math.PI);
    const [hz] = wallSlopes({ radiusMm: 12, wavinessRad: 0.01, wavinessMm: 2, seed: 1 }, [12 * Math.cos(theta), 12 * Math.sin(theta), (k * 0.0137) % 30]);
    q += hz * hz;
    count++;
  }
  const rms = Math.sqrt(q / count);
  assert.ok(rms > 0.007 && rms < 0.013, `${rms}`);
  // A ray off a wavy wall: the smooth normal without a tilt, with wallTilt (0.01, 0) a reflection turned by about twice the slope, and with wallFacets the field's slopes at its own hit.
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.lens.walls = [{ radiusMm: 13, zStartMm: 33, zEndMm: 60, wavinessRad: 0.01, wavinessMm: 2, seed: 1 }];
  const rig = normalizeRig(doc);
  const dir = [Math.tan((17 * Math.PI) / 180), Math.tan((5 * Math.PI) / 180), 1];
  const para = paraxialTrace(rig.lens, 550);
  const startZ = rig.lens.surfaces[0].vertexZ - 2 * rig.lens.surfaces[0].semiDiameter;
  const back = startZ - para.entrancePupilZ;
  const step = (1.4 * para.entrancePupilRadius) / 20;
  let found = 0;
  for (let i = -20; i <= 20 && found < 20; i++) {
    for (let j = -20; j <= 20 && found < 20; j++) {
      const o = [i * step + back * dir[0], j * step + back * dir[1], startZ];
      const a = traceRay(rig.lens, o, dir, 550, { wallAt: 0 });
      const smooth = traceRay(normalizeRig({ ...doc, lens: { ...doc.lens, walls: [{ ...doc.lens.walls[0], wavinessRad: 0 }] } }).lens, o, dir, 550, { wallAt: 0 });
      if (!a.alive || !smooth.alive) continue;
      assert.deepEqual(a.dir, smooth.dir, 'without a tilt the waviness leaves the reflection alone');
      const t = traceRay(rig.lens, o, dir, 550, { wallAt: 0 }, { wallTilt: [0.01, 0] });
      if (!t.alive) continue;
      // The wall's z is the axis, so the tilt turns the reflection in the plane of incidence by twice the slope, before the surfaces behind the wall bend it.
      const angle = Math.acos(Math.min(1, a.dir[0] * t.dir[0] + a.dir[1] * t.dir[1] + a.dir[2] * t.dir[2]));
      assert.ok(angle > 0.002 && angle < 0.2, `${angle}`);
      // The facets: the ray is turned as its own hit's slopes turn it, and the same hit gives the same reflection.
      const f = traceRay(rig.lens, o, dir, 550, { wallAt: 0 }, { wallFacets: true });
      const f2 = traceRay(rig.lens, o, dir, 550, { wallAt: 0 }, { wallFacets: true });
      if (f.alive) assert.deepEqual(f.dir, f2.dir);
      found++;
    }
  }
  assert.ok(found > 0, 'some rays reach the wall');
});

test('wall surface: groove order m moves the axial direction component by m lambda / pitch and takes J_m(phi)^2', () => {
  const wall = { grooveMm: 0.1, grooveDepthUm: 0.5 };
  const hit = [10, 0, 3];
  // A grazing specular direction moving along +z and inward.
  const spec = [-0.05, 0, Math.sqrt(1 - 0.0025)];
  const cosI = 0.05;
  const lam = 550;
  const phi = (4 * Math.PI * 0.5e-3 * cosI) / (lam * 1e-6);
  let total = 0;
  for (let m = -12; m <= 12; m++) {
    const g = grooveOrder(wall, spec, cosI, hit, lam, m);
    if (!g) continue;
    assert.ok(Math.abs(g.dir[2] - (spec[2] + (m * lam * 1e-6) / 0.1)) < 1e-12);
    assert.ok(Math.abs(Math.hypot(...g.dir) - 1) < 1e-12);
    assert.ok(g.dir[0] < 0, 'the order leaves the wall inward');
    assert.ok(Math.abs(g.weight - besselJ(m, phi) ** 2) < 1e-15);
    total += g.weight;
  }
  // An order whose axial component would pass 1 is evanescent and lost.
  assert.equal(grooveOrder(wall, spec, cosI, hit, lam, 400), null);
  assert.ok(total > 0.9 && total <= 1 + 1e-12, `${total}`);
});

test('wall surface: defaults, validation, barrel copying, and one wall path per groove order', () => {
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.lens.barrel = { enabled: true, clearanceMm: 0.25, wavinessRad: 0.004, grooveDepthUm: 0.5, grooveOrders: 2, seed: 10 };
  const rig = normalizeRig(doc);
  assert.ok(rig.lens.walls.length > 1);
  rig.lens.walls.forEach((w, n) => {
    assert.equal(w.wavinessRad, 0.004);
    assert.equal(w.grooveDepthUm, 0.5);
    assert.equal(w.wavinessMm, WALL_SURFACE_DEFAULTS.wavinessMm);
    assert.equal(w.seed, 10 + n, 'each derived wall gets its own seed');
  });
  assert.deepEqual(validateRig(doc).errors, []);
  const walls = enumerateGhosts(rig.lens, 2).filter((g) => g.wallAt !== undefined);
  assert.equal(walls.length, rig.lens.walls.length * 5);
  assert.deepEqual(walls.slice(0, 5).map((g) => g.id), ['w-0:-2', 'w-0:-1', 'w-0', 'w-0:+1', 'w-0:+2']);
  assert.deepEqual(ghostPath('w-0:+2'), { wallAt: 0, order: 2 });
  assert.deepEqual(ghostPath('w-3:-1'), { wallAt: 3, order: -1 });
  assert.deepEqual(ghostPath('w-0'), { wallAt: 0 });
  assert.equal(wallGhostId(1, -3), 'w-1:-3');
  assert.deepEqual(ghostPathOf(walls[0]), { wallAt: 0, order: -2 });
  // Overrides of a groove order follow their wall when walls move.
  assert.deepEqual(remapGhostOverrides({ 'w-1:+2': { gain: 2 }, 'w-0': { gain: 3 } }, { wall: (n) => (n === 1 ? 0 : null) }), { 'w-0:+2': { gain: 2 } });
  // The order rides on the wall encounter and in bits 20 to 30 of its code, two's complement.
  const seq = encounterSequence(rig.lens, { wallAt: 0, order: -2 });
  const wallEncounter = seq.find((e) => e.surface > rig.lens.surfaces.length);
  assert.equal(wallEncounter.order, -2);
  const code = encodeEncounters([wallEncounter])[0];
  assert.equal((((code >>> 20) & 0x7ff) << 21) >> 21, -2);
  assert.equal(encodeEncounters([{ surface: 3, reflect: true, forward: true }])[0], (3 | 0x80000000) >>> 0, 'other codes are unchanged');
  // Overrides of groove order paths validate (the layer panel writes them for every drawn ghost); a zero or unsigned order does not.
  const withOverrides = structuredClone(doc);
  withOverrides.ghosts = { ...(withOverrides.ghosts || {}), overrides: { 'w-0:+2': { enabled: false }, 'w-1:-1': { gain: 0.5 } } };
  assert.deepEqual(validateRig(withOverrides).errors, []);
  for (const id of ['w-0:0', 'w-0:2', 'w-0:+02']) {
    const o = structuredClone(doc);
    o.ghosts = { ...(o.ghosts || {}), overrides: { [id]: {} } };
    assert.ok(validateRig(o).errors.some((e) => e.includes(id)), id);
  }
  const bad = structuredClone(doc);
  bad.lens.barrel.grooveOrders = 1.5;
  assert.ok(validateRig(bad).errors.some((e) => e.includes('lens.barrel.grooveOrders')));
  const bad2 = structuredClone(doc);
  delete bad2.lens.barrel;
  bad2.lens.walls = [{ radiusMm: 9.5, zStartMm: 11.5, zEndMm: 16.5, wavinessRad: 2 }];
  assert.ok(validateRig(bad2).errors.some((e) => e.includes('wavinessRad (in [0, 0.5])')));
});

test('wall surface: a wall without a surface traces as before, and the groove orders share its light', () => {
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.lens.walls = [{ radiusMm: 13, zStartMm: 33, zEndMm: 60 }];
  const smooth = normalizeRig(doc);
  const grooved = normalizeRig({ ...doc, lens: { ...doc.lens, walls: [{ ...doc.lens.walls[0], grooveDepthUm: 0.5, grooveOrders: 4 }] } });
  const dir = [Math.tan((17 * Math.PI) / 180), Math.tan((5 * Math.PI) / 180), 1];
  // Rays through the entrance pupil, as the engine places them, from a plane in front of the first surface.
  const para = paraxialTrace(smooth.lens, 550);
  const startZ = smooth.lens.surfaces[0].vertexZ - 2 * smooth.lens.surfaces[0].semiDiameter;
  const back = startZ - para.entrancePupilZ;
  const step = (1.4 * para.entrancePupilRadius) / 20;
  let found = 0;
  for (let i = -20; i <= 20; i++) {
    for (let j = -20; j <= 20; j++) {
      const o = [i * step + back * dir[0], j * step + back * dir[1], startZ];
      const a = traceRay(smooth.lens, o, dir, 550, { wallAt: 0 });
      if (!a.alive) continue;
      // The sum over orders of the grooved wall's throughput is at most the smooth wall's, and order 0 leaves in the smooth direction.
      let sum = 0;
      for (let m = -4; m <= 4; m++) {
        const b = traceRay(grooved.lens, o, dir, 550, m ? { wallAt: 0, order: m } : { wallAt: 0 });
        if (b.alive) sum += b.throughput;
        if (m === 0 && b.alive) for (let k = 0; k < 3; k++) assert.ok(Math.abs(b.dir[k] - a.dir[k]) < 1e-12);
      }
      assert.ok(sum <= a.throughput * (1 + 1e-9), `${sum} > ${a.throughput}`);
      found++;
    }
  }
  assert.ok(found > 0, 'some rays reach the throat');
});
