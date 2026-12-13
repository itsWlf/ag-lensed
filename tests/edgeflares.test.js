// Iris face reflection paths (iris.faceReflectance) and specular wall paths (lens.walls): docs/schema/iris.md and docs/schema/walls.md.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { enumerateGhosts, ghostPath, ghostGroups, ghostIrisBlur } from '../core/ghosts.js';
import { normalizeRig, validateRig, defaultRig, wallsAreBarrels } from '../core/rig.js';
import { traceRay, encounterSequence } from '../core/trace.js';
import { irisEdgeRadius } from '../core/iris.js';
import { predictGhosts } from '../core/ghostpredict.js';
import { readJSON } from './fixtures/helpers.js';
import { WALL_SURFACE_DEFAULTS } from '../core/wallsurface.js';

const dgauss = () => readJSON('lenses/dgauss.50mm.json');

function faceRig(fNumber, reflectance = 0.05, barrelRadius = 'auto') {
  const raw = dgauss();
  raw.iris = { ...raw.iris, fNumber, faceReflectance: reflectance, barrelRadius };
  return normalizeRig(raw);
}

test('iris face ghosts: none at the default face reflectance, one per surface in front of the stop after every other ghost otherwise', () => {
  const plain = normalizeRig(dgauss());
  assert.equal(plain.iris.faceReflectance, 0);
  assert.equal(plain.iris.barrelRadius, 'auto');
  assert.equal(plain.lens.irisFace, undefined);
  const before = enumerateGhosts(plain.lens, 2);
  assert.equal(before.filter((g) => g.id.startsWith('f-')).length, 0);
  const rig = faceRig(5.6);
  const stop = rig.lens.surfaces.findIndex((s) => s.type === 'stop');
  const after = enumerateGhosts(rig.lens, 2);
  // The other ghosts keep their ids and order.
  assert.deepEqual(after.slice(0, before.length).map((g) => g.id), before.map((g) => g.id));
  const face = after.slice(before.length);
  assert.deepEqual(face.map((g) => g.id), Array.from({ length: stop }, (_, i) => `f-${i}`));
  for (const g of face) {
    assert.deepEqual(g.reflectAt, [stop, Number(g.id.slice(2))]);
    assert.deepEqual(ghostPath(g.id, rig.lens), { reflectAt: g.reflectAt });
  }
  assert.throws(() => ghostPath('f-1'), /needs the lens/);
  const groups = ghostGroups(after.map((g) => g.id), rig.lens);
  assert.deepEqual(groups[groups.length - 1].ids, face.map((g) => g.id));
  // The id forms never collide.
  assert.equal(new Set(after.map((g) => g.id)).size, after.length);
  // Without a face the stop never reflects.
  assert.throws(() => encounterSequence(plain.lens, { reflectAt: [stop, 1] }), /stop/);
});

test('iris face: validation of faceReflectance and barrelRadius', () => {
  const raw = dgauss();
  const stopSd = raw.lens.surfaces.find((s) => s.type === 'stop').semiDiameter;
  const bad = (iris) => validateRig({ ...raw, iris: { ...raw.iris, ...iris } }).errors.join('; ');
  assert.match(bad({ faceReflectance: 1.2 }), /iris.faceReflectance/);
  assert.match(bad({ faceReflectance: -0.1 }), /iris.faceReflectance/);
  assert.match(bad({ barrelRadius: 'x' }), /iris.barrelRadius/);
  assert.match(bad({ barrelRadius: stopSd - 0.1 }), /at least the stop/);
  assert.equal(validateRig({ ...raw, iris: { ...raw.iris, faceReflectance: 1, barrelRadius: stopSd + 2 } }).ok, true);
  const rig = faceRig(4, 0.1, stopSd + 2);
  assert.equal(rig.lens.irisFace.barrelRadius, stopSd + 2);
  assert.equal(faceRig(4).lens.irisFace.barrelRadius, stopSd);
  // The face never serializes.
  assert.equal(JSON.parse(JSON.stringify(rig)).lens.irisFace, undefined);
});

test('iris face: a ray reflects only between the iris edge and the barrel, with the face reflectance', () => {
  const rig = faceRig(5.6, 0.25);
  const lens = rig.lens;
  const stop = lens.surfaces.findIndex((s) => s.type === 'stop');
  const sd = lens.surfaces[stop].semiDiameter;
  const face = lens.irisFace;
  const path = { reflectAt: [stop, 0] };
  // Axial rays at a range of heights reach the stop plane at a range of radii; each hit is checked against the rule.
  let reflected = 0;
  let blocked = 0;
  for (let k = 0; k <= 40; k++) {
    const h = (k / 40) * lens.surfaces[0].semiDiameter * 0.95;
    const geo = traceRay(lens, [h, 0, -20], [0, 0, 1], 550, null, { geometryOnly: true, sequence: encounterSequence(lens, null).slice(0, stop + 1) });
    const r = traceRay(lens, [h, 0, -20], [0, 0, 1], 550, path);
    if (!geo.alive) continue;
    const at = Math.hypot(geo.pos[0], geo.pos[1]);
    const edge = irisEdgeRadius(face, face.scale, Math.atan2(geo.pos[1], geo.pos[0])) * sd;
    if (at <= edge || at > face.barrelRadius) {
      assert.equal(r.alive, false, `ray at the stop radius ${at} inside the opening or past the barrel must not reflect`);
      blocked++;
    } else if (r.alive) {
      reflected++;
      const g = traceRay(lens, [h, 0, -20], [0, 0, 1], 550, path, { geometryOnly: true });
      assert.ok(g.alive);
    }
  }
  assert.ok(reflected > 0 && blocked > 0, `reflected ${reflected}, blocked ${blocked}`);
  // The throughput scales with the face reflectance.
  const half = faceRig(5.6, 0.125).lens;
  for (let k = 0; k <= 40; k++) {
    const h = (k / 40) * lens.surfaces[0].semiDiameter * 0.95;
    const a = traceRay(lens, [h, 0, -20], [0, 0, 1], 600, path);
    const b = traceRay(half, [h, 0, -20], [0, 0, 1], 600, path);
    assert.equal(a.alive, b.alive);
    if (a.alive) assert.ok(Math.abs(b.throughput / a.throughput - 0.5) < 1e-12);
  }
});

test('iris face: the stop UV and the iris edge blur come from the crossing through the opening', () => {
  const rig = faceRig(8, 0.1);
  const lens = rig.lens;
  const stop = lens.surfaces.findIndex((s) => s.type === 'stop');
  const seq = encounterSequence(lens, { reflectAt: [stop, 2] });
  assert.equal(seq.filter((e) => e.surface === stop).length, 2);
  assert.equal(seq.find((e) => e.surface === stop).reflect, true);
  const b = ghostIrisBlur(lens, { reflectAt: [stop, 2] }, 550);
  assert.ok(b > 0 && b <= 1);
});

test('iris face ghosts grow as the iris closes', () => {
  const dir = [Math.sin(0.1), 0, -Math.cos(0.1)];
  const total = (f) => {
    const rig = faceRig(f, 0.05);
    const ids = enumerateGhosts(rig.lens, 2).filter((g) => g.id.startsWith('f-')).map((g) => g.id);
    return predictGhosts(rig, dir, { paths: ids }).ghosts.reduce((a, g) => a + g.lumRatio, 0);
  };
  const open = total(2.8);
  const mid = total(5.6);
  const closed = total(11);
  assert.ok(open < mid && mid < closed, `${open} ${mid} ${closed}`);
});

test('defaultRig has no iris face', () => {
  assert.equal(normalizeRig(defaultRig()).lens.irisFace, undefined);
});

// The double Gauss with a wall in the air gap after surface 4 and a mount throat behind the last surface.
function wallRig(walls) {
  const raw = dgauss();
  raw.lens.walls = walls;
  return normalizeRig(raw);
}
const GAP_WALL = { radiusMm: 9.5, zStartMm: 11.5, zEndMm: 16.5 };
const THROAT = { radiusMm: 13, zStartMm: 33, zEndMm: 60 };

test('walls: validation, defaults, and one wall path per wall after every other ghost', () => {
  const rig = wallRig([GAP_WALL, THROAT]);
  assert.deepEqual(rig.lens.walls[0], { reflectance: 0.053, roughnessNm: 55, ...WALL_SURFACE_DEFAULTS, ...GAP_WALL });
  const ids = enumerateGhosts(rig.lens, 2).map((g) => g.id);
  assert.deepEqual(ids.slice(-2), ['w-0', 'w-1']);
  assert.deepEqual(ghostPath('w-1'), { wallAt: 1 });
  assert.equal(ghostGroups(ids, rig.lens).at(-1).label, 'wall reflections');
  const bad = (walls) => validateRig({ ...dgauss(), lens: { ...dgauss().lens, walls } }).errors.join('; ');
  assert.match(bad([{ ...GAP_WALL, radiusMm: 8 }]), /exceed the semi diameters/);
  assert.match(bad([{ ...GAP_WALL, zEndMm: 18 }]), /reaches past the end of its gap/);
  assert.match(bad([{ radiusMm: 15, zStartMm: 1, zEndMm: 3 }]), /not air/);
  assert.match(bad([{ ...GAP_WALL, reflectance: 1 }]), /reflectance/);
  assert.match(bad([{ ...GAP_WALL, zEndMm: 11 }]), /zEndMm/);
  assert.throws(() => wallRig([{ ...THROAT, zEndMm: 80 }]), /past the end of its gap/);
  // A rig without walls enumerates as before.
  assert.equal(enumerateGhosts(normalizeRig(dgauss()).lens, 2).some((g) => g.id.startsWith('w-')), false);
});

test('walls: the reflectance follows Fresnel with the roughness attenuation, low near normal incidence and rising toward grazing', async () => {
  const { wallReflectanceSP } = await import('../core/trace.js');
  const w = { reflectance: 0.053, roughnessNm: 55 };
  const mean = (c) => 0.5 * wallReflectanceSP(w, c, 550).reduce((a, b) => a + b, 0);
  const r0 = mean(1);
  assert.ok(Math.abs(r0 - 0.053 * Math.exp(-(((4 * Math.PI * 55) / 550) ** 2))) < 1e-9);
  assert.ok(mean(0.5) > r0 && mean(0.1) > mean(0.5) && mean(0.02) > 0.5);
  const smooth = { reflectance: 0.04, roughnessNm: 0 };
  assert.ok(Math.abs(0.5 * wallReflectanceSP(smooth, 1, 500).reduce((a, b) => a + b, 0) - 0.04) < 1e-12);
});

test('walls: a wall path reflects off the cylinder within its z range and the throat blocks light outside it on every path', async () => {
  const { wallLegRatio } = await import('../core/trace.js');
  const rig = wallRig([THROAT]);
  const lens = rig.lens;
  // A leg that leaves the throat radius inside its range is blocked; one inside it is not.
  assert.ok(wallLegRatio(lens.walls[0], [0, 0, 34], [20, 0, 59]) > 1);
  assert.ok(wallLegRatio(lens.walls[0], [0, 0, 34], [5, 0, 59]) < 1);
  assert.equal(wallLegRatio(lens.walls[0], [0, 0, 10], [50, 0, 20]), 0);
  let reflected = 0;
  let direct = 0;
  let blockedDirect = 0;
  const plain = normalizeRig(dgauss()).lens;
  for (const deg of [10, 15, 20, 24]) {
    const a = (deg * Math.PI) / 180;
    for (let k = -10; k <= 10; k++) {
      const origin = [k * 1.1 - 2 * 12.6 * Math.tan(a), 0, -2 * 12.6];
      const dir = [Math.sin(a), 0, Math.cos(a)];
      const w = traceRay(lens, origin, dir, 550, { wallAt: 0 });
      if (w.alive) {
        reflected++;
        assert.ok(w.throughput > 0);
      }
      const d0 = traceRay(plain, origin, dir, 550, null);
      const d1 = traceRay(lens, origin, dir, 550, null);
      if (d0.alive) direct++;
      if (d0.alive && !d1.alive) blockedDirect++;
      assert.ok(!(d1.alive && !d0.alive));
    }
  }
  assert.ok(reflected > 0 && blockedDirect > 0 && direct > blockedDirect, `${reflected} ${blockedDirect} ${direct}`);
  // A wall inside the barrel between two surfaces blocks no direct ray.
  const gap = wallRig([GAP_WALL]).lens;
  for (let k = -10; k <= 10; k++) {
    const origin = [k * 1.1, 0.3 * k, -25];
    for (const tx of [0, 0.2, 0.35]) {
      const a = traceRay(plain, origin, [tx, 0, 1], 550, null);
      const b = traceRay(gap, origin, [tx, 0, 1], 550, null);
      assert.equal(a.alive, b.alive);
    }
  }
});

test('tools/walls.mjs writes a wall per air gap and a mount throat that the rig validates', async () => {
  const { wallsFor } = await import('../tools/walls.mjs');
  const raw = dgauss();
  assert.throws(() => wallsFor(raw, Number.NaN), /clearance/);
  const throat = { throatDiameterMm: 54, flangeMm: 52 };
  const walls = wallsFor(raw, 0.5, throat);
  assert.ok(walls.length >= 2);
  assert.equal(walls.at(-1).radiusMm, 27);
  const rig = normalizeRig({ ...raw, lens: { ...raw.lens, walls } });
  assert.equal(rig.lens.walls.length, walls.length);
  // The tool never writes the rig: the file on disk has no walls.
  assert.equal(dgauss().lens.walls, undefined);
});

test('lens.barrel: a wall list that copies the walls of the barrel is recognized, seed aside, and an edited or empty list is the rig own list', () => {
  const raw = dgauss();
  const barrel = { enabled: true, clearanceMm: 0.3, wavinessRad: 0.02 };
  const derived = normalizeRig({ ...raw, lens: { ...raw.lens, barrel } }).lens.walls;
  const withList = (walls, b = barrel) => ({ ...raw, lens: { ...raw.lens, barrel: b, walls } });
  assert.equal(wallsAreBarrels(withList(structuredClone(derived))), true);
  // A copy written with the barrel off still belongs to the barrel.
  assert.equal(wallsAreBarrels(withList(structuredClone(derived), { ...barrel, enabled: false })), true);
  // Earlier versions wrote the barrel's seed on every wall, and left out fields that had their defaults.
  const old = derived.map(({ seed, wavinessMm, ...w }) => ({ ...w, seed: 1 }));
  assert.equal(wallsAreBarrels(withList(old)), true);
  assert.equal(wallsAreBarrels(withList(derived.slice(1))), false);
  assert.equal(wallsAreBarrels(withList(derived.map((w, n) => (n ? w : { ...w, radiusMm: w.radiusMm + 0.1 })))), false);
  assert.equal(wallsAreBarrels(withList([])), false);
  assert.equal(wallsAreBarrels({ ...raw, lens: { ...raw.lens, walls: derived } }), false);
});

test('lens.barrel: off by default, validated, and when enabled it stands for the walls tools/walls.mjs prints, unless the rig lists its own', async () => {
  const { wallsFor } = await import('../tools/walls.mjs');
  const raw = dgauss();
  assert.equal(normalizeRig(raw).lens.walls, undefined);
  assert.equal(normalizeRig({ ...raw, lens: { ...raw.lens, barrel: { enabled: false } } }).lens.walls, undefined);
  const bad = (barrel) => validateRig({ ...raw, lens: { ...raw.lens, barrel } }).errors.join('; ');
  assert.match(bad({ enabled: 'yes' }), /lens.barrel.enabled/);
  assert.match(bad({ enabled: true, clearanceMm: 0 }), /lens.barrel.clearanceMm/);
  assert.match(bad({ enabled: true, reflectance: 1 }), /lens.barrel.reflectance/);
  assert.match(bad({ enabled: true, roughnessNm: -1 }), /lens.barrel.roughnessNm/);
  assert.match(bad({ enabled: true, finish: 'gold' }), /lens.barrel.finish/);
  const on = normalizeRig({ ...raw, lens: { ...raw.lens, barrel: { enabled: true, clearanceMm: 0.5, reflectance: 0.04, roughnessNm: 20, finish: 'anodized' } } });
  const printed = wallsFor({ ...raw, lens: { ...raw.lens, barrel: { reflectance: 0.04, roughnessNm: 20, finish: 'anodized' } } }, 0.5);
  assert.deepEqual(on.lens.walls, printed);
  assert.ok(on.lens.walls.length >= 2);
  for (const w of on.lens.walls) assert.deepEqual([w.reflectance, w.roughnessNm, w.finish], [0.04, 20, 'anodized']);
  // The throat clears the frame's half diagonal.
  const throat = on.lens.walls.at(-1);
  assert.ok(throat.radiusMm >= Math.hypot(on.sensor.width, on.sensor.height) / 2 + 0.5 - 1e-4);
  assert.ok(throat.zEndMm <= on.sensor.z);
  // Each derived wall adds its wall path, and the rig normalizes to itself.
  assert.equal(enumerateGhosts(on.lens).filter((g) => g.id.startsWith('w-')).length, on.lens.walls.length);
  assert.deepEqual(normalizeRig(on), on);
  // An explicit list, even an empty one, overrides the barrel.
  const own = [{ radiusMm: 13, zStartMm: 33, zEndMm: 60 }];
  assert.equal(normalizeRig({ ...raw, lens: { ...raw.lens, walls: own, barrel: { enabled: true } } }).lens.walls.length, 1);
  assert.deepEqual(normalizeRig({ ...raw, lens: { ...raw.lens, walls: [], barrel: { enabled: true } } }).lens.walls, []);
});
