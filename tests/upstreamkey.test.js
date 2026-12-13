// upstreamKey of host/web/gpu/draft.js: an edit of a field only the finishing stages or the composite read leaves the key as it is, and an edit of a field an earlier stage reads changes it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { normalizeRig } from '../core/rig.js';
import { upstreamKey } from '../host/web/gpu/draft.js';

const raw = JSON.parse(readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8'));

// Whether the edit leaves the key of the normalized rig as it is.
function keeps(edit, exposure = true) {
  const a = normalizeRig(raw);
  const b = structuredClone(a);
  edit(b);
  return upstreamKey(a, exposure) === upstreamKey(b, exposure);
}

test('finishing edits keep the key', () => {
  assert.ok(keeps(() => {}), 'the same rig');
  assert.ok(keeps((r) => { r.sensor.grain.radiusUm = [0.3, 0.25, 0.4]; }), 'grain preset');
  assert.ok(keeps((r) => { r.sensor.noise.readElectrons = 9; }), 'noise');
  assert.ok(keeps((r) => { r.sensor.highlights.desaturation = 0.5; }), 'highlights');
  assert.ok(keeps((r) => { r.sensor.bloom.gain = 0.05; }), 'bloom gain');
  assert.ok(keeps((r) => { r.sensor.halation.gain = 0.03; }), 'halation gain');
  assert.ok(keeps((r) => { r.sensor.dust.enabled = !r.sensor.dust.enabled; }), 'sensor dust');
  assert.ok(keeps((r) => { r.render.flareTint = { enabled: true, color: [1, 0.8, 0.6] }; }), 'flare tint');
  assert.ok(keeps((r) => { r.render.exposure = 2; }, false), 'exposure, read as a view setting');
});

test('earlier edits change the key', () => {
  assert.ok(!keeps((r) => { r.render.exposure = 2; }), 'exposure, read by ghost culling');
  assert.ok(!keeps((r) => { r.sensor.bloom.enabled = !r.sensor.bloom.enabled; }), 'bloom switch');
  assert.ok(!keeps((r) => { r.sensor.halation.enabled = !r.sensor.halation.enabled; }), 'halation switch');
  assert.ok(!keeps((r) => { r.starburst.size = 20; }), 'starburst');
  assert.ok(!keeps((r) => { r.ghosts.gridSize = 64; }), 'ghosts');
  assert.ok(!keeps((r) => { r.sensor.focusDistanceMm = 2000; }), 'focus');
  assert.ok(!keeps((r) => { r.iris.fNumber = 8; }), 'iris');
  assert.ok(!keeps((r) => { r.depthOfField.compensateVignetting = !r.depthOfField.compensateVignetting; }), 'vignetting compensation');
  assert.ok(!keeps((r) => { r.depthOfField.compensateDistortion = !r.depthOfField.compensateDistortion; }), 'distortion compensation');
  assert.ok(!keeps((r) => { r.sources.assumedDistanceMm = 600; }), 'assumed distance, read by the image scale');
});
