import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig, validateRig, hoodPassFraction, hoodScaledEmitters, HOOD_DEFAULTS } from '../core/rig.js';
import { traceRay } from '../core/trace.js';
import { paraxialTrace } from '../core/sensor.js';
import { BARREL_PRESETS, barrelPresetOf, withBarrelPreset } from '../core/barrels.js';
import { readJSON } from './fixtures/helpers.js';

const dirAt = (xDeg, yDeg) => {
  const tx = Math.tan((xDeg * Math.PI) / 180);
  const ty = Math.tan((yDeg * Math.PI) / 180);
  const l = Math.hypot(tx, ty, 1);
  return [tx / l, ty / l, -1 / l];
};

test('lens hood: defaults, validation, and the attached opening', () => {
  const doc = readJSON('lenses/nikon-e-tele-1979.135mm.json');
  assert.equal(normalizeRig(doc).lens.hoodAperture, undefined, 'no hood without lens.hood');
  doc.lens.hood = { enabled: true };
  const rig = normalizeRig(doc);
  assert.deepEqual(rig.lens.hood, HOOD_DEFAULTS.enabled ? HOOD_DEFAULTS : { ...HOOD_DEFAULTS, enabled: true });
  const h = rig.lens.hoodAperture;
  assert.equal(h.z, rig.lens.surfaces[0].vertexZ - HOOD_DEFAULTS.lengthMm);
  // The auto opening clears the frame corner by the margin from the front rim.
  const para = paraxialTrace(rig.lens, 550);
  const corner = Math.atan(Math.hypot(rig.sensor.width / 2 / Math.abs(para.eflX), rig.sensor.height / 2 / Math.abs(para.efl)));
  const want = rig.lens.surfaces[0].semiDiameter + HOOD_DEFAULTS.lengthMm * Math.tan(corner + (HOOD_DEFAULTS.marginDeg * Math.PI) / 180);
  assert.ok(Math.abs(h.radius - want) < 1e-9);
  assert.ok(Object.keys(rig.lens).every((k) => k !== 'hoodAperture'), 'the opening is not enumerable');
  const bad = structuredClone(doc);
  bad.lens.hood = { enabled: 'yes', lengthMm: -1, openingRadiusMm: 'wide', marginDeg: 60 };
  const errors = validateRig(bad).errors;
  for (const f of ['enabled', 'lengthMm', 'openingRadiusMm', 'marginDeg']) assert.ok(errors.some((e) => e.includes(`lens.hood.${f}`)), f);
});

test('lens hood: in frame light passes untouched, light from far outside is cut', () => {
  const doc = readJSON('lenses/nikon-e-tele-1979.135mm.json');
  doc.lens.hood = { enabled: true };
  const rig = normalizeRig(doc);
  // The frame corner of the 135 on 36 by 24 mm is at about 9.1 degrees.
  for (const [x, y] of [[0, 0], [6, 4], [9, 0], [-5, -5]]) assert.equal(hoodPassFraction(rig.lens, dirAt(x, y)), 1, `${x}, ${y}`);
  assert.ok(hoodPassFraction(rig.lens, dirAt(20, 0)) < 1);
  assert.equal(hoodPassFraction(rig.lens, dirAt(40, 0)), 0);
  assert.equal(hoodPassFraction(rig.lens, dirAt(80, 10)), 0, 'a source the rim alone would vignette fully is cut by the hood too');
  const plain = normalizeRig(readJSON('lenses/nikon-e-tele-1979.135mm.json'));
  assert.equal(hoodPassFraction(plain.lens, dirAt(40, 0)), 1, 'no hood, no cut');
  const emitters = [{ dir: dirAt(0, 0), radiance: [1, 2, 3] }, { dir: dirAt(40, 0), radiance: [1, 1, 1] }];
  const scaled = hoodScaledEmitters(rig.lens, emitters);
  assert.equal(scaled[0], emitters[0], 'an emitter the hood passes is the same object');
  assert.deepEqual(scaled[1].radiance, [0, 0, 0]);
  assert.equal(hoodScaledEmitters(plain.lens, emitters), emitters);
});

test('lens hood: the trace cuts a ray outside the opening and leaves one inside alone', () => {
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.lens.hood = { enabled: true, lengthMm: 30, openingRadiusMm: 14 };
  const hooded = normalizeRig(doc);
  const plain = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  const z0 = hooded.lens.surfaces[0].vertexZ - 40;
  // On axis through the middle: alive with and without the hood, the same result.
  const a = traceRay(hooded.lens, [0, 0, z0], [0, 0, 1], 550);
  const b = traceRay(plain.lens, [0, 0, z0], [0, 0, 1], 550);
  assert.ok(a.alive && b.alive);
  assert.deepEqual(a.pos, b.pos);
  // A ray 15 mm off axis at the opening plane dies at the hood.
  const off = traceRay(hooded.lens, [15, 0, hooded.lens.hoodAperture.z - 1], [0, 0, 1], 550);
  assert.equal(off.alive, false);
});

test('barrel presets: each applies, reads back as itself, and an edit after it reads as custom', () => {
  assert.equal(barrelPresetOf(undefined), 'off');
  assert.equal(barrelPresetOf({ enabled: false }), 'off');
  for (const name of Object.keys(BARREL_PRESETS)) {
    const b = withBarrelPreset({ seed: 7, finish: 'inked' }, name);
    assert.equal(b.seed, 7, 'the seed stays');
    assert.equal(b.finish, 'inked', 'the finish stays');
    assert.equal(barrelPresetOf(b), name);
    // Every preset validates on a lens.
    const doc = readJSON('lenses/dgauss.50mm.json');
    doc.lens.barrel = b;
    assert.deepEqual(validateRig(doc).errors, [], name);
  }
  const custom = { ...withBarrelPreset({}, 'anodized'), clearanceMm: 0.25 };
  assert.equal(barrelPresetOf(custom), 'custom');
});

test('walls derived from the barrel are marked as the barrel\'s, and an explicit wall list is not', () => {
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.lens.barrel = withBarrelPreset({}, 'rough');
  const derived = normalizeRig(doc);
  assert.ok(derived.lens.walls.length > 0);
  assert.equal(derived.lens.wallsFromBarrel, true);
  assert.ok(!Object.keys(derived.lens).includes('wallsFromBarrel'), 'the mark is not enumerable');
  const own = structuredClone(doc);
  own.lens.walls = derived.lens.walls.map((w) => ({ ...w }));
  assert.equal(normalizeRig(own).lens.wallsFromBarrel, undefined);
});

test('a barrel switched off switches every wall off, its own and a list of the rig\'s own; a list with no barrel is drawn', () => {
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.lens.barrel = withBarrelPreset({}, 'rough');
  const walls = normalizeRig(doc).lens.walls.map((w) => ({ ...w }));
  const off = structuredClone(doc);
  off.lens.barrel.enabled = false;
  off.lens.walls = walls;
  assert.equal(normalizeRig(off).lens.walls, undefined);
  const measured = readJSON('lenses/dgauss.50mm.json');
  measured.lens.walls = walls;
  assert.equal(normalizeRig(measured).lens.walls.length, walls.length);
});
