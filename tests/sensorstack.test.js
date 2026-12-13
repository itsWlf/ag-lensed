// Sensor stack plates (sensor.stack) join the lens surfaces in front of the sensor, and the active area (sensor.activeArea) cuts the sensor plane.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { normalizeRig, validateRig, defaultPlate } from '../core/rig.js';
import { enumerateGhosts, ghostPath } from '../core/ghosts.js';
import { focusZ, paraxialTrace } from '../core/sensor.js';
import { indexAt } from '../core/glass.js';
import { traceRay } from '../core/trace.js';

const raw = JSON.parse(readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8'));
const withStack = (stack, extra = {}) => ({ ...raw, sensor: { ...raw.sensor, stack, ...extra } });
const TWO = [
  { thicknessMm: 1.45, glass: 'N-BK7', coating: { type: 'preset', name: 'broadband-modern' }, gapMm: 0.5, semiDiameterMm: null },
  { thicknessMm: 0.8, glass: 'N-BK7', coating: { type: 'none' }, gapMm: 0.5, semiDiameterMm: null },
];

test('a rig without a stack keeps its surfaces, ghost ids, and enumerator limits', () => {
  const a = normalizeRig(raw);
  const b = normalizeRig(withStack([]));
  assert.equal(a.lens.surfaces.length, b.lens.surfaces.length);
  assert.deepEqual(enumerateGhosts(a.lens, 2).map((g) => g.id), enumerateGhosts(b.lens, 2).map((g) => g.id));
  assert.equal(a.sensor.z, b.sensor.z);
  assert.ok(a.lens.surfaces.every((s) => s.plate === undefined));
});

test('plates are laid out from the sensor toward the lens and move the auto focus by the sum of t (1 - 1 / n)', () => {
  // The shift t (1 - 1 / n) is that of the paraxial image (sensor.focusPlane "paraxial").
  const plain = normalizeRig(withStack([], { focusPlane: 'paraxial' }));
  const r = normalizeRig(withStack(TWO, { focusPlane: 'paraxial' }));
  const n0 = plain.lens.surfaces.length;
  const plates = r.lens.surfaces.slice(n0);
  assert.equal(plates.length, 4);
  assert.deepEqual(plates.map((s) => s.plate), [0, 0, 1, 1]);
  assert.deepEqual(plates.map((s) => s.glass), ['N-BK7', 'air', 'N-BK7', 'air']);
  const z = r.sensor.z;
  assert.ok(Math.abs(plates[3].vertexZ - (z - 0.5)) < 1e-12);
  assert.ok(Math.abs(plates[2].vertexZ - (z - 1.3)) < 1e-12);
  assert.ok(Math.abs(plates[1].vertexZ - (z - 1.8)) < 1e-12);
  assert.ok(Math.abs(plates[0].vertexZ - (z - 3.25)) < 1e-12);
  const n = indexAt('N-BK7', 550);
  const shift = (1.45 + 0.8) * (1 - 1 / n);
  assert.ok(Math.abs(z - plain.sensor.z - shift) < 1e-6, `focus moved ${z - plain.sensor.z} against ${shift}`);
  assert.ok(Math.abs(focusZ(r.lens, r.sensor.focusDistanceMm, 550) - z) < 1e-9, 'the sensor is at the focus of the lens with its plates');
  // The semi diameter defaults to half the sensor diagonal.
  assert.equal(plates[0].semiDiameter, 0.5 * Math.hypot(r.sensor.width, r.sensor.height));
});

test('normalizing a normalized rig with a stack gives it back, through JSON too', () => {
  const r = normalizeRig(withStack(TWO));
  const again = normalizeRig(JSON.parse(JSON.stringify(r)));
  assert.deepEqual(JSON.parse(JSON.stringify(again)), JSON.parse(JSON.stringify(r)));
});

test('ghosts between the plates, the rear group, and the sensor are ordinary paths, and the lens ghosts keep their ids', () => {
  const plain = normalizeRig(raw);
  const r = normalizeRig(withStack(TWO));
  const before = enumerateGhosts(plain.lens, 2).map((g) => g.id);
  const after = enumerateGhosts(r.lens, 2).map((g) => g.id);
  for (const id of before.filter((x) => !x.startsWith('s-'))) assert.ok(after.includes(id), id);
  const n = plain.lens.surfaces.length;
  assert.ok(after.includes(`${n}-${n + 3}`), 'a ghost between the faces of the two plates');
  assert.ok(after.includes(`s-${n + 2}`), 'a sensor ghost off the window plate');
});

test('validation names a bad plate and a stack that does not fit', () => {
  assert.ok(validateRig(withStack([{ ...defaultPlate(), thicknessMm: 0 }])).errors.some((e) => e.includes('sensor.stack[0]') && e.includes('thicknessMm')));
  assert.ok(validateRig(withStack([{ ...defaultPlate(), glass: 'air' }])).errors.some((e) => e.includes('sensor.stack[0].glass')));
  assert.ok(validateRig(withStack([], { activeArea: { enabled: true, widthMm: -1, heightMm: null, offsetXMm: 0, offsetYMm: 0 } })).errors.some((e) => e.includes('sensor.activeArea') && e.includes('widthMm')));
  assert.throws(() => normalizeRig(withStack([{ ...defaultPlate(), thicknessMm: 80 }])), /sensor.stack: the plates and gaps/);
});

test('the active area stops a sensor ghost ray outside it and leaves one inside alone', () => {
  // A 4 mm square active area, so the sensor ghost rays that come back alive (the chief rays of the double Gauss within about 6 degrees) land on both sides of its edge.
  const on = normalizeRig(withStack([], { activeArea: { enabled: true, widthMm: 4, heightMm: 4, offsetXMm: 0, offsetYMm: 0 } }));
  const off = normalizeRig(raw);
  const path = ghostPath('s-3', on.lens);
  const ep = paraxialTrace(on.lens, 550).entrancePupilZ;
  let cut = 0;
  let kept = 0;
  for (let k = 0; k < 60; k++) {
    const a = (k / 60) * 0.12;
    // A chief ray, through the center of the entrance pupil.
    const origin = [-(100 + ep) * Math.tan(a), 0, -100];
    const dir = [Math.tan(a), 0, 1];
    const r1 = traceRay(on.lens, origin, dir, 550, path);
    const r0 = traceRay(off.lens, origin, dir, 550, path);
    if (!r0.alive) continue;
    // Where the ray meets the sensor plane on the way out decides; the direct trace to the plane gives that point.
    const hit = traceRay(off.lens, origin, dir, 550, null);
    if (!hit.alive) continue;
    const t = (on.sensor.z - hit.pos[2]) / hit.dir[2];
    const x = hit.pos[0] + t * hit.dir[0];
    if (Math.abs(x) > 2) {
      assert.equal(r1.alive, false, `ray at ${a} lands at x ${x}, outside`);
      cut++;
    } else {
      assert.equal(r1.alive, true);
      assert.equal(r1.throughput, r0.throughput);
      kept++;
    }
  }
  assert.ok(cut > 0 && kept > 0, `cut ${cut}, kept ${kept}`);
});
