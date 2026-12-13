import { test } from 'node:test';
import assert from 'node:assert/strict';
import { drawnPrimaryGain } from '../core/energy.js';
import { defaultRig, normalizeRig } from '../core/rig.js';
import { near } from './fixtures/helpers.js';

test('drawnPrimaryGain takes the starburst and glare shares out of the drawn disk and never goes below 0', () => {
  const rig = normalizeRig(defaultRig());
  const sb = rig.starburst;
  const gl = rig.glare;
  near(drawnPrimaryGain(rig), 1 - sb.gain - gl.gain * (gl.fraction + gl.veil), 1e-15, 'defaults');
  rig.starburst.enabled = false;
  near(drawnPrimaryGain(rig), 1 - gl.gain * (gl.fraction + gl.veil), 1e-15, 'glare only');
  rig.glare.enabled = false;
  assert.equal(drawnPrimaryGain(rig), 1);
  rig.starburst.enabled = true;
  rig.starburst.gain = 1;
  assert.equal(drawnPrimaryGain(rig), 0);
  rig.starburst.gain = 2;
  assert.equal(drawnPrimaryGain(rig), 0);
  rig.starburst.gain = 0.25;
  rig.glare.enabled = true;
  rig.glare.gain = 2;
  rig.glare.fraction = 0.1;
  rig.glare.veil = 0.05;
  near(drawnPrimaryGain(rig), 1 - 0.25 - 2 * 0.15, 1e-15, 'both');
});
