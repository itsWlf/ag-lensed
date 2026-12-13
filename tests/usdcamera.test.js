// Checks core/usdcamera.js: constant, mismatched, and animated focal lengths, and focus ranges in millimeters.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cameraLensReport, FOCAL_MISMATCH_TOLERANCE } from '../core/usdcamera.js';

const sample = (time, focalLengthMm, focusDistance = 0, fNumber = 0) => ({ time, focalLengthMm, focusDistance, fNumber });

test('a constant focal length within tolerance of the lens matches', () => {
  const r = cameraLensReport([sample(1, 50), sample(2, 50)], 50.4, 10);
  assert.equal(r.verdict, 'match');
  assert.equal(r.focalMm.animated, false);
  assert.deepEqual(r.mismatches, []);
  assert.equal(r.focusMm, null);
});

test('a constant focal length off the lens is a mismatch with one entry per sample', () => {
  const r = cameraLensReport([sample(1, 35), sample(2, 35)], 50, 10);
  assert.equal(r.verdict, 'mismatch');
  assert.equal(r.mismatches.length, 2);
  assert.ok(Math.abs(r.mismatches[0].ratio - 0.7) < 1e-12);
  assert.ok(Math.abs(0.7 - 1) > FOCAL_MISMATCH_TOLERANCE);
});

test('an animated focal length is reported as animated with its range', () => {
  const r = cameraLensReport([sample(1, 35), sample(2, 50), sample(3, 85)], 50, 10);
  assert.equal(r.verdict, 'animated');
  assert.deepEqual([r.focalMm.min, r.focalMm.max], [35, 85]);
  assert.equal(r.mismatches.length, 2);
});

test('focus distance converts from scene units to millimeters and flags animation', () => {
  const r = cameraLensReport([sample(1, 50, 200), sample(2, 50, 350)], 50, 10);
  assert.deepEqual([r.focusMm.min, r.focusMm.max], [2000, 3500]);
  assert.equal(r.focusMm.animated, true);
  const still = cameraLensReport([sample(null, 50, 200, 2.8)], 50, 10);
  assert.equal(still.focusMm.animated, false);
  assert.deepEqual([still.fNumber.min, still.fNumber.max], [2.8, 2.8]);
});
