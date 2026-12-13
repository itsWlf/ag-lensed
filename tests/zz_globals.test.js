// Checks that the tests of every other file put back the globals they set (the stand in DOM of tests/fakedom.js, fetch, Worker, window).
// tests/index.js imports the files in name order and node:test runs tests in the order they are declared, so this file, named to sort last, runs after all the others.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ORIGINAL_GLOBALS } from './fakedom.js';

test('every global a test set is back to its value from before the tests ran', () => {
  const changed = [];
  for (const [name, before] of ORIGINAL_GLOBALS) {
    const now = Object.getOwnPropertyDescriptor(globalThis, name);
    const same = !before ? !now : !!now && (('value' in before) ? Object.is(now.value, before.value) : now.get === before.get && now.set === before.set);
    if (!same) changed.push(name);
  }
  assert.deepEqual(changed, [], `globals left changed: ${changed.join(', ')}`);
});
