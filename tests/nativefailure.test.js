// What the viewport does after a native frame fails (host/web/panes/nativeFailure.js).

import { test } from 'node:test';
import assert from 'node:assert/strict';

const { dofError, nativeFailureAction, NATIVE_TRIES } = await import('../host/web/panes/nativeFailure.js');

test('a depth of field error keeps the native engine, and another failure is tried again before the browser engine takes over', () => {
  const bands = new Error('depthOfField: 9000 depth bands, more than 4094; raise depthOfField.bandPx');
  assert.equal(dofError(bands), '9000 depth bands, more than 4094; raise depthOfField.bandPx');
  assert.equal(nativeFailureAction(bands, 1), 'keep');
  assert.equal(nativeFailureAction(bands, NATIVE_TRIES + 5), 'keep');
  const stopped = new Error('the native engine stopped (out of memory); the next render starts it again');
  assert.equal(dofError(stopped), null);
  assert.equal(nativeFailureAction(stopped, 1), 'retry');
  assert.equal(nativeFailureAction(stopped, NATIVE_TRIES), 'browser');
});
