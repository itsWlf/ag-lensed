// Checks surfacesFromAnamorphicTable in core/prescription.js on synthetic rows and on the Cooke anamorphic zoom table (US 9,239,449 B2, Table 1 at Z1, F1).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { surfacesFromAnamorphicTable } from '../core/prescription.js';
import { normalizeRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { LINES } from '../core/glass.js';
import { readJSON, near } from './fixtures/helpers.js';

function row(fields) {
  return { rY: null, rX: null, thickness: 2, nd: null, vd: null, glassName: null, semiDiameter: 10, stop: false, kind: 'flat', patentLabel: '', ...fields };
}

test('rows map to the surface type their radii give', () => {
  const { surfaces, warnings } = surfacesFromAnamorphicTable({ meta: {}, surfaces: [
    row({ patentLabel: 'Object', thickness: 1e9 }),
    row({ rY: 80, rX: 'same', nd: 1.5168, vd: 64.17, kind: 'sphere', patentLabel: 'S1' }),
    row({ rY: null, rX: -60, kind: 'cylX', patentLabel: 'S2' }),
    row({ rY: 70, rX: null, nd: 1.497, vd: 81.54, glassName: 'SFPL51', kind: 'cylX', patentLabel: 'S3' }),
    row({ rY: -90, rX: -45, kind: 'toroid', patentLabel: 'S4' }),
    row({ rY: 50, rX: 'same', stop: true, patentLabel: 'S6', nd: 1.6, vd: 40 }),
    row({ rY: -50, rX: 'same', kind: 'asphere', conic: -1, coefficients: [1e-6], patentLabel: 'S7' }),
    row({ rY: 40, rX: null, kind: 'sphere', patentLabel: 'S8' }),
    row({ rY: -400, rX: -500, patentLabel: 'Image' }),
  ] });
  assert.deepEqual(surfaces.map((s) => s.type), ['sphere', 'cylinder', 'cylinder', 'biconic', 'stop', 'sphere', 'asphere', 'sphere']);
  assert.equal(surfaces[0].glass, 'N-BK7');
  assert.deepEqual([surfaces[1].radius, surfaces[1].axis], [-60, 0]);
  assert.deepEqual([surfaces[2].radius, surfaces[2].axis, surfaces[2].glass], [70, Math.PI / 2, 'S-FPL51']);
  assert.deepEqual([surfaces[3].radiusX, surfaces[3].radiusY, surfaces[3].radius], [-45, -90, 0]);
  // A stop on a curved row is a stop of thickness 0 in the medium in front, then the surface.
  assert.deepEqual([surfaces[4].thickness, surfaces[4].glass, surfaces[5].radius], [0, 'air', 50]);
  assert.deepEqual([surfaces[6].conic, surfaces[6].coefficients], [-1, [1e-6]]);
  assert.equal(surfaces[7].radius, 40);
  assert.ok(warnings.some((w) => /object row dropped/.test(w)));
  assert.ok(warnings.some((w) => /image row dropped/.test(w)));
  assert.ok(warnings.some((w) => /S3.*kind cylX but the radii give cylinder:y/.test(w)));
  assert.ok(warnings.some((w) => /S8.*read as rotationally symmetric/.test(w)));
});

test('rows the rig cannot represent are rejected, and a table without a stop gets one in front', () => {
  const base = [row({ rY: 80, rX: 'same', kind: 'sphere' }), row({ stop: true })];
  assert.throws(() => surfacesFromAnamorphicTable({ surfaces: [...base, row({ rY: 50, rX: 60, kind: 'anamorphicAsphere' })] }), /anamorphic aspheres/);
  assert.throws(() => surfacesFromAnamorphicTable({ surfaces: [...base, row({ rY: 50, rX: 60, coefficients: [1e-6] })] }), /aspheric terms/);
  assert.throws(() => surfacesFromAnamorphicTable({ surfaces: [...base, row({ rY: 'x' })] }), /rY must be a number/);
  const { surfaces, warnings } = surfacesFromAnamorphicTable({ surfaces: [row({ rY: 80, rX: 'same', kind: 'sphere' })] });
  assert.deepEqual(surfaces.map((s) => s.type), ['stop', 'sphere']);
  assert.ok(warnings.some((w) => /no stop row/.test(w)));
});

test('the Cooke anamorphic zoom table traces to the stated focal lengths and squeeze in both sections', () => {
  const json = readJSON('tests/fixtures/anamorphic/US9239449_Z1F1.json');
  const { surfaces, warnings } = surfacesFromAnamorphicTable(json);
  assert.deepEqual(warnings, []);
  assert.equal(surfaces.filter((s) => s.type === 'cylinder' && s.axis === 0).length, 5);
  assert.equal(surfaces.filter((s) => s.type === 'cylinder' && s.axis !== 0).length, 8);
  const rig = normalizeRig({ lensed: 0, name: 'Cooke zoom', lens: { surfaces } });
  const p = paraxialTrace(rig.lens, LINES.d);
  // The table is read to three decimals and the glass codes to three digits of nd, so the focal lengths agree within 0.3 percent.
  near(p.eflY, json.meta.eflY, 0.003 * json.meta.eflY, 'eflY');
  near(p.eflX, json.meta.eflX, 0.003 * json.meta.eflX, 'eflX');
  near(p.eflY / p.eflX, json.meta.squeeze, 0.003 * json.meta.squeeze, 'squeeze');
});
