// Battery selection of tools/check.mjs --changed: which batteries a changed path runs.

import { test } from 'node:test';
import assert from 'node:assert/strict';

import { BATTERIES, selectedBy } from '../tools/check.mjs';

const picked = (files) => BATTERIES.filter((b) => selectedBy(b, files)).map((b) => b.name);

test('a docs only change runs the quick batteries alone', () => {
  assert.deepEqual(picked(['docs/TESTING.md']), ['docs']);
});

test('a UI change runs the page batteries and not the engine ones', () => {
  assert.deepEqual(picked(['host/web/panes/viewport.js']), ['docs', 'node', 'smoke', 'doccheck', 'ui']);
});

test('a physics change runs parity, the look check, and the Rust parity', () => {
  const names = picked(['core/trace.js']);
  for (const n of ['node', 'parity', 'look', 'rust', 'python']) assert.ok(names.includes(n), n);
  assert.ok(!names.includes('shell'));
});

test('a lens file change runs the look check', () => {
  assert.ok(picked(['lenses/dgauss.50mm.json']).includes('look'));
});

test('an engine change runs rust and the shell', () => {
  const names = picked(['engine/lensed-gpu/src/lib.rs']);
  assert.ok(names.includes('rust') && names.includes('shell'));
  assert.ok(!names.includes('look'));
});

test('a Rust change and a change to a checked JavaScript file run the lint', () => {
  for (const f of ['engine/lensed-core/src/lib.rs', 'plugins/ae/src/lib.rs', 'core/color.js', 'host/web/io/files.js', 'jsconfig.json']) assert.ok(picked([f]).includes('lint'), f);
  assert.ok(!picked(['host/web/panes/viewport.js']).includes('lint'));
});

test('a change to the check itself runs every battery', () => {
  assert.equal(picked(['tools/check.mjs']).length, BATTERIES.length);
});
