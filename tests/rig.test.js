import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defaultRig, normalizeRig, validateRig, ghostId, RIG_VERSION, COLORSPACES } from '../core/rig.js';
import { focusZ } from '../core/sensor.js';
import { readJSON } from './fixtures/helpers.js';

test('defaultRig carries the current schema version and rec709 as the default working space', () => {
  const r = defaultRig();
  assert.equal(r.lensed, RIG_VERSION);
  assert.equal(r.render.colorspace, 'rec709');
  assert.deepEqual(COLORSPACES, ['rec709', 'acescg']);
});

test('normalizeRig migrates an older document (no lensed field) before validating it', () => {
  const old = defaultRig();
  delete old.lensed;
  old.render.primarySource = 'plate';
  const n = normalizeRig(old);
  assert.equal(n.lensed, RIG_VERSION);
  assert.equal(n.render.primarySource, 'none');
  assert.ok(n.meta.migrations.some((m) => m.includes('primarySource')));
});

test('a schema version newer than this build knows is rejected with a clear message', () => {
  const r = defaultRig();
  r.lensed = RIG_VERSION + 1;
  const v = validateRig(r);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => /newer than this build supports/.test(e)));
  assert.throws(() => normalizeRig(r), /newer than this build supports/);
});

test('per source settings of sources.usd.lights are validated', () => {
  const ok = defaultRig();
  ok.sources.usd.lights['/World/wall'] = { enabled: true, gain: 2, color: [1, 0.5, 0], intensity: 4, exposure: -1, shape: 'point', radius: 0.5, subset: 'MGRP_backLight' };
  assert.deepEqual(validateRig(ok), { ok: true, errors: [], warnings: [] });
  const bad = defaultRig();
  bad.sources.usd.lights['/a'] = { color: [1, 2] };
  bad.sources.usd.lights['/b'] = { intensity: -1, radius: 'big' };
  bad.sources.usd.lights['/c'] = { exposure: 'x', shape: 'disk', subset: 3 };
  const { errors } = validateRig(bad);
  for (const field of ['/a.color', '/b.intensity', '/b.radius', '/c.exposure', '/c.shape', '/c.subset']) {
    assert.ok(errors.some((e) => e.includes(`sources.usd.lights.${field}`)), field);
  }
});

test('normalizeRig(defaultRig()) round trips through JSON unchanged', () => {
  const n = normalizeRig(defaultRig());
  assert.deepEqual(JSON.parse(JSON.stringify(n)), n);
});

test('normalizeRig is idempotent and does not mutate its input', () => {
  const raw = defaultRig();
  const copy = structuredClone(raw);
  const once = normalizeRig(raw);
  assert.deepEqual(raw, copy);
  assert.deepEqual(normalizeRig(once), once);
});

test('normalizeRig lays out vertexZ and resolves sensor.z', () => {
  const paraxial = defaultRig();
  paraxial.sensor.focusPlane = 'paraxial';
  const n = normalizeRig(paraxial);
  assert.deepEqual(n.lens.surfaces.map((s) => s.vertexZ), [0, 2, 7]);
  assert.equal(typeof n.sensor.z, 'number');
  assert.equal(n.sensor.z, focusZ(n.lens, n.sensor.focusDistanceMm, 550));
  assert.ok(n.sensor.z > 7);
  const fixed = defaultRig();
  fixed.sensor.z = 60;
  assert.equal(normalizeRig(fixed).sensor.z, 60);
});

test('defaultRig and the double Gauss rig validate', () => {
  assert.deepEqual(validateRig(defaultRig()), { ok: true, errors: [], warnings: [] });
  assert.deepEqual(validateRig(readJSON('lenses/dgauss.50mm.json')), { ok: true, errors: [], warnings: [] });
});

test('the double Gauss rig has one stop, coatings on air to glass surfaces, and focuses behind its last surface', () => {
  const n = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  const s = n.lens.surfaces;
  assert.equal(s.filter((x) => x.type === 'stop').length, 1);
  for (let k = 0; k < s.length; k++) {
    const before = k === 0 ? 'air' : s[k - 1].glass;
    const touchesAirAndGlass = s[k].type !== 'stop' && (before === 'air') !== (s[k].glass === 'air');
    assert.equal(s[k].coating.type, touchesAirAndGlass ? 'quarterwave' : 'none', `surface ${k}`);
  }
  assert.ok(n.sensor.z > s[s.length - 1].vertexZ);
});

test('missing sections are filled with defaults', () => {
  const n = normalizeRig({ lens: defaultRig().lens });
  assert.equal(n.lensed, 1);
  assert.deepEqual(n.iris, defaultRig().iris);
  assert.deepEqual(n.ghosts.overrides, {});
});

test('invalid rigs are rejected with the field named', () => {
  const cases = [
    [(r) => { r.lens.surfaces[1].semiDiameter = -1; }, /lens\.surfaces\[1\]\.semiDiameter/],
    [(r) => { r.lens.surfaces[1].glass = 'UNOBTAINIUM'; }, /lens\.surfaces\[1\]\.glass/],
    [(r) => { r.lens.surfaces[0].type = 'sphere'; }, /lens\.surfaces\[0\]\.radius|exactly one stop/],
    [(r) => { r.lens.surfaces.push({ ...r.lens.surfaces[0] }); }, /exactly one stop/],
    [(r) => { r.iris.fNumber = 0; }, /iris\.fNumber/],
    [(r) => { r.sensor.cols = 1.5; }, /sensor\.cols/],
    [(r) => { r.sources.mode = 'magic'; }, /sources\.mode/],
    [(r) => { r.ghosts.overrides = { '7-3': { enabled: true } }; }, /ghosts\.overrides/],
    [(r) => { r.ghosts.culledGridSize = 1; }, /ghosts\.culledGridSize/],
    [(r) => { r.ghosts.edgeDiffraction = 1; }, /ghosts\.edgeDiffraction/],
    [(r) => { r.starburst.fieldDependent = 1; }, /starburst\.fieldDependent/],
    [(r) => { r.ghosts.cellPixels = -1; }, /ghosts\.cellPixels/],
    [(r) => { r.render.patternScale = 2; }, /render\.patternScale/],
    [(r) => { r.render.wavelengths = 0; }, /render\.wavelengths/],
    [(r) => { r.lensed = 99; }, /lensed/],
    [(r) => { r.render.colorspace = 'rec2020'; }, /render\.colorspace/],
    [(r) => { delete r.lens; }, /lens\.surfaces/],
  ];
  for (const [mutate, pattern] of cases) {
    const r = defaultRig();
    mutate(r);
    const v = validateRig(r);
    assert.equal(v.ok, false);
    assert.ok(v.errors.some((e) => pattern.test(e)), `${pattern} in ${v.errors}`);
    assert.throws(() => normalizeRig(r), pattern);
  }
});

test('ghostId writes the smaller index first', () => {
  assert.equal(ghostId(3, 7), '3-7');
  assert.equal(ghostId(7, 3), '3-7');
});

test('validateRig reports a member that holds undefined as an unknown field when the schema does not name it', () => {
  const rig = readJSON('lenses/dgauss.50mm.json');
  const base = validateRig(rig);
  const doc = { ...rig, extraSection: undefined, iris: { ...rig.iris, bladeCurve: undefined, rotation: undefined } };
  const r = validateRig(doc);
  assert.equal(r.ok, base.ok);
  assert.deepEqual(r.errors, base.errors);
  assert.deepEqual(r.warnings.filter((w) => !base.warnings.includes(w)), ['iris.bladeCurve: unknown field', 'extraSection: unknown field']);
  // A schema field that holds undefined is read as absent, with no warning.
  assert.deepEqual(validateRig({ ...rig, iris: { ...rig.iris, rotation: undefined } }).warnings, base.warnings);
});
