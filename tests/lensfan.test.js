// Ray fans of the lens view (host/web/panes/lensFan.js): the direct fan of a rig with every section switch off, as the app starts and as a lens load keeps them.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { normalizeRig, AUTO_FOCUS_LAMBDA_NM } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { switchesOff } from '../host/web/switches.js';
import { rayFan, irisScale } from '../host/web/panes/lensFan.js';

function rigOf(path, edit = () => {}) {
  const doc = JSON.parse(readFileSync(new URL(`../${path}`, import.meta.url), 'utf8'));
  edit(doc);
  return normalizeRig(switchesOff(doc));
}

test('the direct fan of a rig with every switch off reaches the sensor', () => {
  const rig = rigOf('lenses/dgauss.50mm.json');
  assert.equal(rig.render.primary, false);
  const par = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  for (const field of [0, 10]) {
    const rays = rayFan(rig, par, 550, field, 11);
    assert.equal(rays.length, 11);
    const live = rays.filter((r) => r.alive);
    assert.ok(live.length >= 7, `field ${field}: ${live.length} of 11 rays reach the sensor`);
    for (const r of live) assert.ok(Math.abs(r.pts.at(-1)[2] - rig.sensor.z) < 1e-6, 'a live ray ends on the sensor plane');
  }
});

test('the on axis fan spans the entrance pupil at the rig f-number and meets near the axis at the sensor', () => {
  const rig = rigOf('lenses/dgauss.50mm.json', (d) => { d.iris.fNumber = 4; d.sensor.focusDistanceMm = 2000; });
  const par = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  const epr = par.entrancePupilRadius * irisScale(rig, par);
  assert.ok(Math.abs(2 * epr - Math.abs(par.efl) / 4) < 1e-6 * Math.abs(par.efl));
  const rays = rayFan(rig, par, 550, 0, 5);
  assert.ok(rays.every((r) => r.alive));
  for (const r of rays) assert.ok(Math.abs(r.pts.at(-1)[1]) < 0.05, `landing ${r.pts.at(-1)[1]} mm off the axis`);
});

test('a rig with no paraxial trace or no sensor plane draws no fan', () => {
  const rig = rigOf('lenses/dgauss.50mm.json');
  assert.deepEqual(rayFan(rig, null, 550, 10, 11), []);
  assert.deepEqual(rayFan({ ...rig, sensor: { ...rig.sensor, z: 'auto' } }, paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM), 550, 10, 11), []);
});
