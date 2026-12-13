// imageDirection of core/starburst.js against engine/lensed-pack/tests/fixtures/image_direction.json, the cases engine/lensed-pack/tests/image_direction.rs checks image_direction of lensed-pack against.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig } from '../core/rig.js';
import { chiefRayImage, imageDirection } from '../core/starburst.js';
import { readJSON } from './fixtures/helpers.js';

const fixture = readJSON('engine/lensed-pack/tests/fixtures/image_direction.json');
// The fixture's directions were drawn with the sensor on the paraxial image (sensor.focusPlane "paraxial").
for (const r of fixture.rigs) r.rig.sensor.focusPlane = 'paraxial';

test('imageDirection gives the directions of the image direction fixture', () => {
  for (const { path, focusDistanceMm, rig: doc, cases } of fixture.rigs) {
    const rig = normalizeRig(doc);
    for (const { x, y, dir } of cases) {
      const got = imageDirection(rig, x, y);
      for (let c = 0; c < 3; c++) assert.ok(Math.abs(got[c] - dir[c]) < 1e-12, `${path} at ${focusDistanceMm} mm, point ${x}, ${y}: dir ${c} ${got[c]} against ${dir[c]}`);
    }
  }
});

test('the direct path image of imageDirection lands on its sensor point at infinity and close focus', () => {
  for (const { path, focusDistanceMm, rig: doc, cases } of fixture.rigs) {
    const rig = normalizeRig(doc);
    const pixel = rig.sensor.width / rig.sensor.cols;
    for (const { x, y, dir } of cases) {
      const hit = chiefRayImage(rig, { dir, distanceMm: rig.sources.assumedDistanceMm });
      if (!hit) continue;
      assert.ok(Math.hypot(hit.x - x, hit.y - y) < 1e-3 * pixel, `${path} at ${focusDistanceMm} mm, point ${x}, ${y}: image ${hit.x}, ${hit.y}`);
    }
  }
});
