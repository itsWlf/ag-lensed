// lens.zoom and lens.focus (docs/schema/motion.md) through normalizeRig, on the Zoom-Nikkor of US 4,452,513, whose Table 1 prints the variable spacings and the focal length at the two ends of the range.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { normalizeRig, validateRig } from '../core/rig.js';
import { paraxialTrace, focusZ } from '../core/sensor.js';
import { irisScaleOf } from '../core/starburst.js';

const file = () => JSON.parse(readFileSync(new URL('../lenses/zoom-nikkor-1981.80mm.json', import.meta.url), 'utf8'));
const last = (rig) => rig.lens.surfaces.filter((s) => s.plate === undefined).at(-1).vertexZ;

test('the zoom position moves the groups to the focal length the patent prints and holds the image in place', () => {
  const raw = file();
  const wide = normalizeRig(raw);
  raw.lens.zoom.position = 1;
  const tele = normalizeRig(raw);
  assert.ok(Math.abs(Math.abs(paraxialTrace(wide.lens, 550).efl) - 80) < 0.2);
  assert.ok(Math.abs(Math.abs(paraxialTrace(tele.lens, 550).efl) - 195.2) < 0.5);
  // The file's focus distance of 1e9 mm adds a travel far below a micrometer to the first gap.
  assert.ok(Math.abs(tele.lens.surfaces[4].thickness - 43.15) < 1e-4);
  assert.ok(Math.abs(tele.lens.surfaces[10].thickness - 1.366) < 0.05);
  assert.ok(Math.abs(tele.sensor.z - last(tele) - (wide.sensor.z - last(wide))) < 1e-6);
  // The surface list is the state as set: the vertices behind the first group lie where the gaps put them.
  assert.ok(Math.abs(tele.lens.surfaces[5].vertexZ - wide.lens.surfaces[5].vertexZ - (tele.lens.surfaces[4].thickness - wide.lens.surfaces[4].thickness)) < 1e-9);
});

test('the focus distance moves the first group and leaves the sensor behind the last surface', () => {
  const raw = file();
  raw.sensor.focusPlane = 'paraxial';
  const far = normalizeRig(raw);
  raw.sensor.focusDistanceMm = 2000;
  const near = normalizeRig(raw);
  assert.ok(near.lens.focus.travel > 1 && near.lens.focus.travel < 20);
  assert.ok(Math.abs(near.sensor.z - last(near) - (far.sensor.z - last(far))) < 1e-4);
  assert.ok(Math.abs(focusZ(near.lens, 2000, 550) - near.sensor.z) < 1e-6);
  // The stop keeps its opening while the first group moves, though the focal length changes.
  raw.iris.fNumber = 5.6;
  const nearStopped = normalizeRig(raw);
  raw.sensor.focusDistanceMm = 1e9;
  assert.equal(irisScaleOf(nearStopped), irisScaleOf(normalizeRig(raw)));
  assert.ok(irisScaleOf(nearStopped) < 1);
  // Normalizing the moved rig again changes nothing.
  assert.deepEqual(normalizeRig(near), near);
});

test('a lens without lens.focus focuses by its sensor plane', () => {
  const raw = file();
  delete raw.lens.focus;
  const far = normalizeRig(raw);
  raw.sensor.focusDistanceMm = 2000;
  const near = normalizeRig(raw);
  assert.equal(near.lens.surfaces[4].thickness, far.lens.surfaces[4].thickness);
  assert.ok(near.sensor.z > far.sensor.z + 1);
});

test('the focus travel stops where the moving element meets its neighbor at the edge', () => {
  const raw = JSON.parse(readFileSync(new URL('../lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json', import.meta.url), 'utf8'));
  raw.sensor.focusDistanceMm = 440;
  assert.ok(normalizeRig(raw).lens.focus.travel > 0);
  raw.sensor.focusDistanceMm = 420;
  // A distance past the edges' contact renders at the closest focus and warns.
  const clamped = normalizeRig(raw);
  const closest = clamped.lens.focus.clamp.closestMm;
  assert.equal(clamped.lens.focus.clamp.requestedMm, 420);
  assert.ok(closest > 420 && closest < 440);
  assert.equal(clamped.sensor.focusDistanceMm, closest);
  const { warnings } = validateRig(clamped);
  assert.equal(warnings.length, 1);
  assert.match(warnings[0], /^sensor\.focusDistanceMm: 420 mm is closer than the closest focus; rendered at [0-9.]+ mm$/);
});
