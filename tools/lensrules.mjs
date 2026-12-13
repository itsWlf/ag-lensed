// The rules every library rig meets, as tests/lenses.test.js checks them.
// Each rule throws an assertion error naming what failed and returns nothing when the rig passes.

import assert from 'node:assert/strict';
import { normalizeRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { traceRay } from '../core/trace.js';
import { CATALOG, LINES, isAir } from '../core/glass.js';
import { presetFor } from '../core/coatings.js';

// Tolerances from docs/LENSES.md.
export const EFL_TOLERANCE = 0.03;
export const PUPIL_TOLERANCE = 0.1;
export const CATALOG_ND_TOLERANCE = 0.002;
export const CATALOG_VD_TOLERANCE = 1.0;

export const META_FIELDS = ['source', 'designer', 'year', 'type', 'nominalEflMm', 'nominalFNumber', 'format', 'notes'];

// The rig normalizes, has one stop, focuses behind its last surface, and passes an axial ray at half the entrance pupil radius.
export function tracesAndFocuses(raw) {
  const rig = normalizeRig(raw);
  const surfaces = rig.lens.surfaces;
  assert.equal(surfaces.filter((s) => s.type === 'stop').length, 1);
  const p = paraxialTrace(rig.lens, LINES.d);
  assert.ok(p.efl > 0, `efl ${p.efl}`);
  assert.ok(p.bfl > 0, `bfl ${p.bfl}`);
  assert.ok(rig.sensor.z > surfaces[surfaces.length - 1].vertexZ);
  const r = traceRay(rig.lens, [0, 0.5 * p.entrancePupilRadius, -1], [0, 0, 1], 550, null);
  assert.ok(r.alive, 'axial ray vignetted');
}

// Every field of META_FIELDS is set, the numbers are numbers, and normalizeRig keeps meta unchanged.
export function metaComplete(raw) {
  assert.equal(typeof raw.meta, 'object');
  for (const key of META_FIELDS) assert.ok(raw.meta[key] !== undefined && raw.meta[key] !== '', `meta.${key} missing`);
  assert.equal(typeof raw.meta.nominalEflMm, 'number');
  assert.equal(typeof raw.meta.nominalFNumber, 'number');
  assert.equal(typeof raw.meta.year, 'number');
  assert.deepEqual(normalizeRig(raw).meta, raw.meta);
}

// The paraxial efl and entrance pupil match meta.nominalEflMm and meta.nominalFNumber within the tolerances.
export function matchesNominal(raw) {
  const rig = normalizeRig(raw);
  const p = paraxialTrace(rig.lens, LINES.d);
  const { nominalEflMm, nominalFNumber } = raw.meta;
  const eflError = Math.abs(p.efl / nominalEflMm - 1);
  assert.ok(eflError <= EFL_TOLERANCE, `efl ${p.efl.toFixed(2)} vs nominal ${nominalEflMm}`);
  const wanted = nominalEflMm / nominalFNumber;
  const got = 2 * p.entrancePupilRadius;
  assert.ok(Math.abs(got / wanted - 1) <= PUPIL_TOLERANCE, `entrance pupil diameter ${got.toFixed(2)} vs ${wanted.toFixed(2)}`);
}

// Air to glass surfaces carry the coating preset of the rig's era (core/coatings.js presetFor), a surface for which `override(k)` returns a coating carries that coating, and glasses use catalog names where one matches.
export function coatingsAndGlasses(raw, override = () => undefined) {
  const surfaces = raw.lens.surfaces;
  const preset = presetFor(raw, raw.name);
  for (let k = 0; k < surfaces.length; k++) {
    const s = surfaces[k];
    const before = k === 0 ? 'air' : surfaces[k - 1].glass;
    const airToGlass = isAir(before) !== isAir(s.glass);
    const coatedHere = s.type !== 'stop' && airToGlass && preset && preset !== 'uncoated';
    const want = override(k) ?? (coatedHere ? { type: 'preset', name: preset } : { type: 'none' });
    assert.deepEqual(s.coating || { type: 'none' }, want, `surface ${k} coating`);
    if (s.glass && typeof s.glass === 'object' && 'n' in s.glass && s.glass.v !== undefined) {
      for (const [name, g] of Object.entries(CATALOG)) {
        const match = Math.abs(g.nd - s.glass.n) <= CATALOG_ND_TOLERANCE && Math.abs(g.vd - s.glass.v) <= CATALOG_VD_TOLERANCE;
        assert.ok(!match, `surface ${k} glass {n: ${s.glass.n}, v: ${s.glass.v}} should be catalog ${name}`);
      }
    }
  }
}

// The rig carries no meta.pack, the record of a separately licensed lens pack.
export function notFromAPack(raw) {
  assert.equal(raw?.meta?.pack, undefined, `meta.pack names the lens pack ${JSON.stringify(raw?.meta?.pack)}`);
}

// Every rule of a rig with full metadata, as a list of {rule, message} for the rules it fails; `override` goes to coatingsAndGlasses.
export function ruleFailures(raw, override) {
  const out = [];
  for (const [rule, fn] of Object.entries({ tracesAndFocuses, metaComplete, matchesNominal, coatingsAndGlasses })) {
    try {
      fn(raw, override);
    } catch (err) {
      out.push({ rule, message: err.message.split('\n')[0] });
    }
  }
  return out;
}
