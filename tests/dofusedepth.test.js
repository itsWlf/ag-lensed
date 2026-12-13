// depthOfField.useDepth and depthOfField.flatDepthMm (docs/schema/depthoffield.md, Flat plate): defaults, validation, and normalization through the Rust core.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import { upstreamKey } from '../host/web/gpu/draft.js';

const raw = JSON.parse(readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8'));

test('useDepth is on and flatDepthMm is 3000 mm by default, and a rig without them takes the defaults', () => {
  assert.equal(defaultRig().depthOfField.useDepth, true);
  assert.equal(defaultRig().depthOfField.flatDepthMm, 3000);
  const rig = normalizeRig({ ...raw, depthOfField: { enabled: true } });
  assert.equal(rig.depthOfField.useDepth, true);
  assert.equal(rig.depthOfField.flatDepthMm, 3000);
});

test('useDepth off and a flat depth are kept by normalization', () => {
  const rig = normalizeRig({ ...raw, depthOfField: { enabled: true, useDepth: false, flatDepthMm: 1250 } });
  assert.equal(rig.depthOfField.useDepth, false);
  assert.equal(rig.depthOfField.flatDepthMm, 1250);
});

test('useDepth must be a boolean and flatDepthMm a number over 0', () => {
  const base = normalizeRig(raw);
  const text = (dof) => validateRig({ ...base, depthOfField: { ...base.depthOfField, ...dof } }).errors.join(' | ');
  assert.match(text({ useDepth: 'no' }), /depthOfField\.useDepth: must be a boolean/);
  assert.match(text({ flatDepthMm: 0 }), /depthOfField\.flatDepthMm: must be a number > 0/);
  assert.match(text({ flatDepthMm: -5 }), /depthOfField\.flatDepthMm: must be a number > 0/);
  assert.doesNotMatch(text({ useDepth: false, flatDepthMm: 0.5 }), /useDepth|flatDepthMm/);
});

test('an edit of useDepth or flatDepthMm changes the upstream key', () => {
  const a = normalizeRig(raw);
  const b = structuredClone(a);
  b.depthOfField.useDepth = false;
  const c = structuredClone(a);
  c.depthOfField.flatDepthMm = 1200;
  assert.notEqual(upstreamKey(a), upstreamKey(b));
  assert.notEqual(upstreamKey(a), upstreamKey(c));
});
