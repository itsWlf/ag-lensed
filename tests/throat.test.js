import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig, validateRig, THROAT_DEFAULTS, THROAT_FIELDS, BARREL_DEFAULTS } from '../core/rig.js';
import { withBarrelPreset, barrelPresetOf } from '../core/barrels.js';
import { readJSON } from './fixtures/helpers.js';

const rigWith = (barrel) => {
  const doc = readJSON('lenses/dgauss.50mm.json');
  doc.lens.barrel = barrel;
  return doc;
};

test('mount throat: off, it takes the barrel fields, so the walls match a barrel without one', () => {
  const plain = normalizeRig(rigWith({ enabled: true, reflectance: 0.3, wavinessRad: 0.01 })).lens.walls;
  const off = normalizeRig(rigWith({ enabled: true, reflectance: 0.3, wavinessRad: 0.01, throat: { enabled: false, reflectance: 0.01, clearanceMm: 4 } })).lens.walls;
  assert.deepEqual(off, plain);
  assert.deepEqual(normalizeRig(rigWith({ enabled: true })).lens.barrel.throat, THROAT_DEFAULTS);
  assert.equal(BARREL_DEFAULTS.throat, undefined, 'the barrel defaults hold no throat, so spreading them writes none');
});

test('mount throat: on, only the wall behind the last surface takes its fields, its clearance included', () => {
  const barrel = { enabled: true, reflectance: 0.3, roughnessNm: 40, wavinessRad: 0.01, clearanceMm: 0.5 };
  const plain = normalizeRig(rigWith(barrel)).lens.walls;
  const throat = { enabled: true, clearanceMm: 3, reflectance: 0.02, roughnessNm: 90, finish: 'inked', wavinessRad: 0.05, wavinessMm: 0.5, grooveMm: 0.4, grooveDepthUm: 1, grooveOrders: 3 };
  const walls = normalizeRig(rigWith({ ...barrel, throat })).lens.walls;
  assert.equal(walls.length, plain.length);
  assert.deepEqual(walls.slice(0, -1), plain.slice(0, -1), 'the other walls keep the barrel fields');
  const last = walls.at(-1);
  for (const k of THROAT_FIELDS) if (k !== 'clearanceMm') assert.equal(last[k], throat[k], k);
  assert.ok(Math.abs(last.radiusMm - (plain.at(-1).radiusMm + 2.5)) < 1e-9, 'the throat radius moves by the clearance difference');
  assert.equal(last.seed, plain.at(-1).seed, 'the throat keeps its seed');
});

test('mount throat: validation names the throat fields that fail', () => {
  const errors = validateRig(rigWith({ enabled: true, throat: { enabled: 'yes', clearanceMm: 0, reflectance: 1, roughnessNm: -1, finish: 'gold', wavinessRad: 1, grooveOrders: 99 } })).errors;
  assert.deepEqual(errors, [
    'lens.barrel.throat.enabled: must be a boolean',
    'lens.barrel.throat.clearanceMm: must be a number > 0',
    'lens.barrel.throat.reflectance: must be in [0, 1)',
    'lens.barrel.throat.roughnessNm: must be a number >= 0',
    'lens.barrel.throat.finish: must be one of none, ground, inked, anodized',
    'lens.barrel.throat.wavinessRad: must be in [0, 0.5]',
    'lens.barrel.throat.grooveOrders: must be an integer in [0, 64]',
  ]);
  assert.deepEqual(validateRig(rigWith({ enabled: true, throat: 3 })).errors, ['lens.barrel.throat: must be an object']);
});

test('mount throat: a barrel preset keeps the throat and still reads as that preset', () => {
  const throat = { enabled: true, reflectance: 0.02 };
  const b = withBarrelPreset({ enabled: true, throat }, 'sweetSpot');
  assert.deepEqual(b.throat, throat);
  assert.equal(barrelPresetOf(b), 'sweetSpot');
});
