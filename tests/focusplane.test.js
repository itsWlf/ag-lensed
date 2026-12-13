// sensor.focusPlane: sensor.z "auto" on the least RMS spot of the axial point ("best") or on its paraxial image ("paraxial"), docs/schema/sensor.md, Auto focus.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig, validateRig, defaultRig } from '../core/rig.js';
import { bestFocusZ, focusZ } from '../core/sensor.js';
import { readJSON } from './fixtures/helpers.js';

const masterPrime = (focusMm, fNumber, plane, blades) => {
  const doc = readJSON('lenses/masterprime-2004.50mm.json');
  doc.sensor.focusDistanceMm = focusMm;
  doc.sensor.focusPlane = plane;
  doc.iris.fNumber = fNumber;
  if (blades !== undefined) doc.iris.blades = blades;
  return normalizeRig(doc);
};

test('focusPlane defaults to best and takes best or paraxial', () => {
  assert.equal(defaultRig().sensor.focusPlane, 'best');
  assert.equal(normalizeRig(defaultRig()).sensor.focusPlane, 'best');
  const bad = defaultRig();
  bad.sensor.focusPlane = 'marginal';
  assert.ok(validateRig(bad).errors.some((e) => e.startsWith('sensor.focusPlane')));
});

test('paraxial puts the sensor on focusZ and best on bestFocusZ with the stop wide open', () => {
  const paraxial = masterPrime(355, 1.3, 'paraxial');
  assert.equal(paraxial.sensor.z, focusZ(paraxial.lens, 355, 550));
  // An f-number below the lens's and a circular iris leave the stop wide open, the aperture of bestFocusZ.
  const wide = masterPrime(355, 0.5, 'best', 0);
  assert.ok(Math.abs(wide.sensor.z - bestFocusZ(wide.lens, 355, 550)) < 1e-9);
  // The Master Prime at 355 mm and T1.3 has its least spot 0.25 mm in front of the paraxial image.
  const best = masterPrime(355, 1.3, 'best');
  assert.ok(Math.abs(best.sensor.z - paraxial.sensor.z + 0.25) < 0.02, `best ${best.sensor.z}, paraxial ${paraxial.sensor.z}`);
  // Stopped down, the plane of best focus moves toward the paraxial image.
  const stopped = masterPrime(355, 4, 'best');
  assert.ok(stopped.sensor.z > best.sensor.z + 0.2 && stopped.sensor.z < paraxial.sensor.z);
});

test('bestFocusZ refuses a distance that is not positive', () => {
  const rig = masterPrime(1000, 1.3, 'best');
  assert.throws(() => bestFocusZ(rig.lens, 0, 550), /distanceMm must be positive/);
});
