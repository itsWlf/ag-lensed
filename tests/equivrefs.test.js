// The browser references of tests/equiv/ record a hash of the inputs they were drawn from (tools/refinputs.mjs).
// A reference whose hash differs from that of the working tree was made from other kernels, another engine module, or other gate scenes, and the Rust equivalence tests would compare against stale numbers.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { inputsHash } from '../tools/refinputs.mjs';

const DIR = join(fileURLToPath(import.meta.url), '..', 'equiv');
const FILES = readdirSync(DIR).filter((n) => n.endsWith('.json')).sort();

test('tests/equiv holds the eleven reference files', () => {
  const want = ['bare', 'emitter', 'plate', 'relensed', 'textured'].flatMap((s) => [`${s}.f16.js.json`, `${s}.js.json`]).concat('app.browser.json').sort();
  assert.deepEqual(FILES, want);
});

for (const name of FILES) {
  test(`tests/equiv/${name} was drawn from the inputs of this tree`, () => {
    const recorded = JSON.parse(readFileSync(join(DIR, name), 'utf8')).inputs;
    assert.equal(recorded, inputsHash(name), `tests/equiv/${name} was made from other kernels, another engine module, or other gate scenes: run node tools/refs.mjs`);
  });
}
