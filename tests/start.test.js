// The page's entry module (host/web/start.js) on the stand in DOM (tests/fakedom.js): a start that fails shows its error in the status line.

import assert from 'node:assert/strict';
import { fakeDomTest as test } from './fakedom.js';

test('a WebAssembly file that cannot be fetched is shown in the status line as an error', async () => {
  const status = document.createElement('span');
  status.id = 'status-msg';
  status.textContent = 'Starting';
  document.body.append(status);
  const errors = [];
  const original = console.error;
  console.error = (err) => errors.push(err);
  try {
    // Node's fetch does not read file: URLs, so the wasm-bindgen loader of host/web/wasmLoader.js rejects as a refused request does.
    await import('../host/web/start.js');
  } finally {
    console.error = original;
  }
  assert.match(status.textContent, /^The app did not start: .+\. Reload the page to try again\.$/);
  assert.ok(status.classList.contains('error'));
  assert.equal(errors.length, 1);
});
