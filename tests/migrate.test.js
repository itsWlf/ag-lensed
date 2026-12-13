// Checks core/migrate.js against one fixture per version 0 rig schema state (tests/fixtures/rigs/) and against every rig in lenses/, which must also load through migration.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, lstatSync } from 'node:fs';
import { join } from 'node:path';
import { migrateRig } from '../core/migrate.js';
import { normalizeRig, validateRig, withWrittenBy, defaultRig, RIG_VERSION, PRIMARY_SOURCES } from '../core/rig.js';
import { LENSED_VERSION } from '../core/version.js';
import { ROOT, readJSON } from './fixtures/helpers.js';

const FIXTURE_DIR = join(ROOT, 'tests', 'fixtures', 'rigs');
const fixtureFiles = readdirSync(FIXTURE_DIR).filter((f) => f.endsWith('.json')).sort();

test('tests/fixtures/rigs holds at least five historical fixtures', () => {
  assert.ok(fixtureFiles.length >= 5, fixtureFiles.join(', '));
});

for (const file of fixtureFiles) {
  const raw = readJSON(`tests/fixtures/rigs/${file}`);

  test(`${file}: migrates to the current schema version and round trips through JSON`, () => {
    const migrated = migrateRig(raw);
    assert.equal(migrated.lensed, RIG_VERSION);
    assert.deepEqual(JSON.parse(JSON.stringify(migrated)), migrated);
    // normalizeRig calls migrateRig itself, so a document that migrates on its own also normalizes.
    const normalized = normalizeRig(raw);
    assert.equal(normalized.lensed, RIG_VERSION);
    assert.ok(PRIMARY_SOURCES.includes(normalized.render.primarySource));
    assert.ok(!('sourceSamples' in normalized.render));
  });

  test(`${file}: migrating twice is the same as migrating once (idempotent)`, () => {
    const once = migrateRig(raw);
    const twice = migrateRig(once);
    assert.deepEqual(twice, once);
  });

  test(`${file}: does not mutate the fixture it reads`, () => {
    const before = JSON.stringify(raw);
    migrateRig(raw);
    assert.equal(JSON.stringify(raw), before);
  });
}

test('v0-1-doc-draft-rows-1080.json: sensor.rows 1080 becomes 1280 with a migration note', () => {
  const raw = readJSON('tests/fixtures/rigs/v0-1-doc-draft-rows-1080.json');
  const n = normalizeRig(raw);
  assert.equal(n.sensor.rows, 1280);
  assert.ok(n.meta.migrations.some((m) => m.includes('sensor.rows')));
  // This fixture is also still in the ghosts.minEnergy ratio era (no render.primarySource at all).
  assert.equal(n.ghosts.minEnergy, 1e-5);
  assert.ok(n.meta.migrations.some((m) => m.includes('ghosts.minEnergy')));
});

test('v0-2-first-rig.json: the ratio era ghosts.minEnergy is reset to the current default', () => {
  const raw = readJSON('tests/fixtures/rigs/v0-2-first-rig.json');
  assert.equal(raw.ghosts.minEnergy, 1e-4);
  const n = normalizeRig(raw);
  assert.equal(n.ghosts.minEnergy, 1e-5);
  assert.equal(n.sensor.rows, 1280);
  assert.ok(n.meta.migrations.some((m) => m.includes('ghosts.minEnergy')));
  assert.ok(!n.meta.migrations.some((m) => m.includes('sensor.rows')), 'rows was already 1280, no note expected');
});

test('v0-3-sequences-tracking.json: still ratio era, but bloom, halation, glare, and ghostScale already exist and are untouched', () => {
  const raw = readJSON('tests/fixtures/rigs/v0-3-sequences-tracking.json');
  const n = normalizeRig(raw);
  assert.equal(n.ghosts.minEnergy, 1e-5);
  assert.equal(n.sensor.bloom.gain, 0.1);
  assert.equal(n.glare.fraction, 0.01);
  assert.equal(n.render.ghostScale, 0.25);
  const added = n.meta.migrations.find((m) => m.startsWith('Fields filled'));
  assert.ok(added, 'expected a "fields filled" note');
  assert.ok(!added.includes('sensor.bloom'), added);
  assert.ok(!added.includes('glare'), added);
  assert.ok(added.includes('sensor.dust'), added);
  assert.ok(added.includes('render.colorspace'), added);
});

test('v0-4-source-samples.json: primarySource "plate" renames to "none", sourceSamples is removed, and minEnergy is left alone', () => {
  const raw = readJSON('tests/fixtures/rigs/v0-4-source-samples.json');
  assert.equal(raw.render.primarySource, 'plate');
  assert.equal(raw.render.sourceSamples, 'auto');
  const n = normalizeRig(raw);
  assert.equal(n.render.primarySource, 'none');
  assert.ok(!('sourceSamples' in n.render));
  // render.primarySource was already present in the source document, so the ratio era test does not apply.
  assert.equal(n.ghosts.minEnergy, 1e-5);
  assert.ok(!n.meta.migrations.some((m) => m.includes('ghosts.minEnergy')));
  assert.ok(n.meta.migrations.some((m) => m.includes('primarySource')));
  assert.ok(n.meta.migrations.some((m) => m.includes('sourceSamples')));
});

test('v0-5-pre-versioning.json: a document already shaped like the current schema only gets the version bump and render.colorspace', () => {
  const raw = readJSON('tests/fixtures/rigs/v0-5-pre-versioning.json');
  assert.equal(raw.lensed, undefined);
  const n = normalizeRig(raw);
  assert.equal(n.lensed, RIG_VERSION);
  assert.equal(n.render.colorspace, 'rec709');
  assert.deepEqual(n.meta.migrations, ['Fields filled with their current defaults: render.colorspace.']);
});

test('migrateRig rejects a document whose version is newer than this build knows', () => {
  assert.throws(() => migrateRig({ lensed: RIG_VERSION + 1 }), /newer than this build supports/);
});

test('migrateRig on a document already at the current version is a no-op clone', () => {
  const raw = readJSON('tests/fixtures/rigs/v0-5-pre-versioning.json');
  const once = migrateRig(raw);
  const twice = migrateRig(once);
  assert.deepEqual(twice, once);
  assert.notEqual(twice, once);
});

// Every rig under lenses/ (lenses.test.js owns checking their content) must also load through migration.
// Dot folders and linked folders are skipped, the same as lenses.test.js, so only rigs stored in the repo are checked.
function rigFiles(dir, prefix = '') {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.name.startsWith('.') || lstatSync(full).isSymbolicLink()) continue;
    if (entry.isDirectory()) out.push(...rigFiles(full, `${prefix}${entry.name}/`));
    else if (entry.name.endsWith('.json')) out.push(`${prefix}${entry.name}`);
  }
  return out;
}

test('every rig under lenses/ loads through migrateRig and normalizeRig', () => {
  const files = rigFiles(join(ROOT, 'lenses'));
  assert.ok(files.length > 0);
  for (const file of files) {
    const raw = readJSON(`lenses/${file}`);
    const migrated = migrateRig(raw);
    assert.equal(migrated.lensed, RIG_VERSION, file);
    assert.doesNotThrow(() => normalizeRig(raw), file);
    assert.deepEqual(validateRig(migrated).warnings, [], file);
  }
});

// The schema version rule (docs/ARCHITECTURE.md, Schema version), one test per case.

test('rule: a field added with a default keeps the version, and a document without it takes the default with no migration note', () => {
  // lensBlur.edge is such a field: a version 1 document written before it existed has no edge.
  const old = defaultRig();
  delete old.lensBlur.edge;
  assert.equal(old.lensed, RIG_VERSION);
  const migrated = migrateRig(old);
  assert.deepEqual(migrated, old);
  const n = normalizeRig(old);
  assert.equal(n.lensed, RIG_VERSION);
  assert.equal(n.lensBlur.edge, defaultRig().lensBlur.edge);
  assert.equal(n.meta, undefined);
  assert.deepEqual(validateRig(old), { ok: true, errors: [], warnings: [] });
});

test('rule: a change of meaning has a migration step, so every version below the current one migrates and records a note', () => {
  for (let v = 0; v < RIG_VERSION; v++) {
    const doc = { ...defaultRig(), lensed: v };
    assert.equal(migrateRig(doc).lensed, RIG_VERSION, `version ${v}`);
  }
  // Version 0 to 1: ghosts.minEnergy changed from an energy ratio to a rendered value, and the step says so in meta.migrations.
  const v0 = defaultRig();
  delete v0.lensed;
  delete v0.render.primarySource;
  v0.ghosts.minEnergy = 0.05;
  const m = migrateRig(v0);
  assert.equal(m.lensed, 1);
  assert.equal(m.ghosts.minEnergy, 1e-5);
  assert.ok(m.meta.migrations.some((line) => line.startsWith('ghosts.minEnergy')));
});

test('rule: a document records the build that wrote it in meta.writtenBy, and migration and normalization keep it', () => {
  const doc = defaultRig();
  doc.meta = { source: 'test' };
  const written = withWrittenBy(doc, 'lensed-app');
  assert.equal(written.meta.writtenBy, `lensed-app ${LENSED_VERSION}`);
  assert.equal(written.meta.source, 'test');
  // The input is not changed.
  assert.deepEqual(doc.meta, { source: 'test' });
  assert.equal(migrateRig(written).meta.writtenBy, written.meta.writtenBy);
  assert.equal(normalizeRig(written).meta.writtenBy, written.meta.writtenBy);
  assert.deepEqual(validateRig(written).warnings, []);
  // A document with no meta gets one, and a later writer replaces the record.
  assert.deepEqual(withWrittenBy(defaultRig(), 'lensed-nuke').meta, { writtenBy: `lensed-nuke ${LENSED_VERSION}` });
  assert.equal(withWrittenBy(written, 'lensed-ae').meta.writtenBy, `lensed-ae ${LENSED_VERSION}`);
});

test('rule: a field this build does not know is a warning that names it and the writer, not an error, and the field is kept', () => {
  const doc = defaultRig();
  doc.meta = { writtenBy: 'lensed-app 9.0.0' };
  doc.lensBlur.futureField = 3;
  doc.lens.surfaces[1].futureSurfaceField = true;
  doc.ghosts.overrides = { '1-2': { gain: 2, futureOverrideField: 1 } };
  doc.futureSection = { a: 1 };
  const v = validateRig(doc);
  assert.equal(v.ok, true);
  assert.deepEqual(v.errors, []);
  assert.deepEqual(v.warnings, [
    'lens.surfaces[1].futureSurfaceField: unknown field',
    'ghosts.overrides["1-2"].futureOverrideField: unknown field',
    'lensBlur.futureField: unknown field',
    'futureSection: unknown field',
    'meta.writtenBy: written by lensed-app 9.0.0',
  ]);
  const n = normalizeRig(doc);
  assert.equal(n.lensBlur.futureField, 3);
  assert.deepEqual(n.futureSection, { a: 1 });
  // Without a recorded writer the unknown fields are listed alone, and meta is never inspected.
  delete doc.meta.writtenBy;
  doc.meta.anything = { nested: 1 };
  assert.equal(validateRig(doc).warnings.length, 4);
});

test('rule: every migrated fixture and the default rig have no unknown fields', () => {
  assert.deepEqual(validateRig(defaultRig()).warnings, []);
  for (const file of fixtureFiles) {
    assert.deepEqual(validateRig(migrateRig(readJSON(`tests/fixtures/rigs/${file}`))).warnings, [], file);
  }
  // A normalized rig, with its derived surface fields, a barrel, a hood, walls, and sensor plates, has none either.
  const full = defaultRig();
  full.lens.barrel = { enabled: true, throat: { enabled: true } };
  full.lens.hood = { enabled: true };
  full.lens.edgeFinish = 'ground';
  full.sensor.stack = [{ thicknessMm: 1, glass: 'N-BK7', gapMm: 0.5 }];
  full.sources.usd.lights = { '/World/Key': { enabled: true, gain: 2 } };
  const n = JSON.parse(JSON.stringify(normalizeRig(full)));
  assert.ok(n.lens.walls.length > 0);
  assert.deepEqual(validateRig(n).warnings, []);
});
