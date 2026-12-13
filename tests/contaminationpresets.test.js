// Contamination presets (core/contaminationpresets.js): each one applies to a rig that validates and reads back as itself.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import { CONTAMINATION_PRESETS, contaminationPresetOf, withContaminationPreset } from '../core/contaminationpresets.js';

test('every contamination preset validates and reads back as itself', () => {
  for (const name of Object.keys(CONTAMINATION_PRESETS)) {
    const rig = defaultRig();
    rig.contamination = withContaminationPreset(rig.contamination, name);
    assert.deepEqual(validateRig(normalizeRig(rig)).errors, [], name);
    assert.equal(contaminationPresetOf(rig.contamination), name, name);
  }
});

test('a default rig reads as clean, and an edited field as custom', () => {
  const rig = defaultRig();
  assert.equal(contaminationPresetOf(rig.contamination), 'clean');
  rig.contamination = withContaminationPreset(rig.contamination, 'dusty');
  rig.contamination.front.dust.level = 1234;
  assert.equal(contaminationPresetOf(rig.contamination), 'custom');
});

test('a preset keeps the seeds and textures the rig has', () => {
  const rig = defaultRig();
  rig.contamination.front.dust.seed = 77;
  rig.contamination.front.smudge.texture = 'smudge.png';
  const c = withContaminationPreset(rig.contamination, 'dirty');
  assert.equal(c.front.dust.seed, 77);
  assert.equal(c.front.smudge.texture, 'smudge.png');
  assert.equal(c.enabled, true);
});
