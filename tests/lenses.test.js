// Checks every JSON rig in lenses/ and its subfolders against its own metadata.
// Each rig must normalize, trace, focus behind its last surface, and match the focal length and f number its source states.
// No rig of lenses/ comes from a lens pack (meta.pack), which is licensed separately and never stored in the repository.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, lstatSync } from 'node:fs';
import { join } from 'node:path';
import { ROOT, readJSON } from './fixtures/helpers.js';
import { tracesAndFocuses, metaComplete, matchesNominal, coatingsAndGlasses, notFromAPack } from '../tools/lensrules.mjs';

// Rigs that predate the preset library and carry no meta object.
const LEGACY = new Set(['dgauss.50mm.json']);

// Rigs in subfolders (lenses/lookalike/<set>/, lenses/patents/photo/) are checked by the same rules.
// Dot folders (the stored previews and the static listing) and linked folders (symbolic links and Windows junctions, such as a local link to imported rigs outside the repo) are skipped, so only rigs stored in the repo are checked.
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
const files = rigFiles(join(ROOT, 'lenses')).sort();

test('lenses/ holds at least twelve rigs with metadata', () => {
  assert.ok(files.filter((f) => !LEGACY.has(f)).length >= 12);
});

test('no rig of lenses/ carries meta.pack', () => {
  const stamped = files.filter((f) => readJSON(`lenses/${f}`)?.meta?.pack !== undefined);
  assert.deepEqual(stamped, []);
  assert.throws(() => notFromAPack({ meta: { pack: { id: 'x.y.z' } } }), /meta\.pack/);
});

for (const file of files) {
  const raw = readJSON(`lenses/${file}`);

  test(`${file}: normalizes, traces, and focuses behind its last surface`, () => tracesAndFocuses(raw));

  if (LEGACY.has(file)) continue;

  test(`${file}: meta is complete and passes through normalizeRig unchanged`, () => metaComplete(raw));

  test(`${file}: efl and entrance pupil match the stated focal length and f number`, () => matchesNominal(raw));

  test(`${file}: coatings follow the era and glasses use catalog names where one matches`, () => coatingsAndGlasses(raw));
}
