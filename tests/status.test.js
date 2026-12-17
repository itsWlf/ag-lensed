import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createStatus } from '../host/web/ui/status.js';

function line() {
  const shown = [];
  const status = createStatus((message, isError) => shown.push([message, isError]));
  return { status, last: () => shown.at(-1) };
}

test('a message of another step does not replace an error', () => {
  const { status, last } = line();
  status('Uploading plate.exr');
  status('Reading plate.exr for the primary layer', false, 'plate');
  status('/api/exr/emitters: no camera matrix in the EXR', true, 'extract');
  assert.equal(status('Primary layer: plate.exr, 480 x 270', false, 'plate'), false);
  assert.deepEqual(last(), ['/api/exr/emitters: no camera matrix in the EXR', true]);
  // The step that failed replaces its own error when it succeeds.
  assert.equal(status('Extracted 3 emitters', false, 'extract'), true);
  assert.deepEqual(last(), ['Extracted 3 emitters', false]);
  assert.equal(status('Primary layer: plate.exr, 480 x 270', false, 'plate'), true);
});

test('an error of a command stays until the next command or error', () => {
  const { status, last } = line();
  status('/api/upload: PermissionError', true);
  assert.equal(status('Frame 5: 0 emitters (4 ms)', false, 'extract'), false);
  assert.deepEqual(last(), ['/api/upload: PermissionError', true]);
  status('Frame 6: the frame is missing', true, 'extract');
  assert.deepEqual(last(), ['Frame 6: the frame is missing', true]);
  status('Uploading clip.mp4 to the sidecar');
  assert.deepEqual(last(), ['Uploading clip.mp4 to the sidecar', false]);
  assert.equal(status('Frame 7: 1 emitters (4 ms)', false, 'extract'), true);
});

test('clear empties the line only while it shows an error of the step', () => {
  const { status, last } = line();
  status('Depth of field was not drawn: 9000 depth bands', true, 'native');
  status.clear('plate');
  assert.deepEqual(last(), ['Depth of field was not drawn: 9000 depth bands', true]);
  status.clear('native');
  assert.deepEqual(last(), ['', false]);
  status('Saved look.lensedscene.json');
  status.clear('native');
  assert.deepEqual(last(), ['Saved look.lensedscene.json', false]);
});
