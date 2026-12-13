// The condition presets of core/conditionpresets.js: build quality and wear level written into a rig and read back, and rerolled by the seed.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { normalizeRig } from '../core/rig.js';
import { contaminationPresetOf } from '../core/contaminationpresets.js';
import {
  BUILD_PRESETS, WEAR_PRESETS, FIGURE_LAMBDA_NM, FIGURE_PV_OVER_RMS, FIGURE_SPREAD,
  applyBuild, buildOf, applyWear, wearOf, conditionSeed, reseedCondition, figuredSurface,
} from '../core/conditionpresets.js';

const lens = (name) => JSON.parse(readFileSync(new URL(`../lenses/${name}`, import.meta.url), 'utf8'));

test('each build quality writes figures within its tolerance on every glass surface, and reads back', () => {
  for (const name of Object.keys(BUILD_PRESETS)) {
    const d = lens('dgauss.50mm.json');
    applyBuild(d, name, 7);
    normalizeRig(d);
    assert.equal(buildOf(d, 7), name, name);
    assert.equal(conditionSeed(d), name === 'perfect' ? null : 7);
    const b = BUILD_PRESETS[name];
    const rms = (b.pvWaves * FIGURE_LAMBDA_NM) / FIGURE_PV_OVER_RMS;
    d.lens.surfaces.forEach((s, k) => {
      if (!figuredSurface(d.lens.surfaces, k) || b.pvWaves === 0) {
        assert.equal(s.figure, undefined, `${name} surface ${k}`);
        return;
      }
      assert.equal(s.figure.seed, 7 + k);
      assert.ok(s.figure.irregularityNm >= FIGURE_SPREAD * rms - 0.05 && s.figure.irregularityNm <= rms + 0.05, `${name} surface ${k}: ${s.figure.irregularityNm}`);
      assert.equal(s.figure.ringsNm, 0, 'a spherical surface takes no ripple');
    });
    assert.equal(d.lens.edgeFinish, b.edgeFinish === 'none' ? undefined : b.edgeFinish);
  }
});

test('a figure edited by hand reads custom, and the seed rerolls a build and a wear level', () => {
  const d = lens('dgauss.50mm.json');
  applyBuild(d, 'standard', 1);
  applyWear(d, 'worn', 1);
  assert.equal(wearOf(d, 1), 'worn');
  const before = d.lens.surfaces.map((s) => s.figure?.irregularityNm);
  reseedCondition(d, 2);
  assert.equal(conditionSeed(d), 2);
  assert.equal(buildOf(d, 2), 'standard');
  assert.equal(wearOf(d, 2), 'worn');
  assert.equal(d.contamination.front.dust.seed, 3);
  assert.equal(d.contamination.rear.scratches.seed, 14);
  assert.notDeepEqual(d.lens.surfaces.map((s) => s.figure?.irregularityNm), before);
  const k = d.lens.surfaces.findIndex((s) => s.figure);
  d.lens.surfaces[k].figure.irregularityNm += 1;
  assert.equal(buildOf(d, 2), 'custom');
  reseedCondition(d, 5);
  assert.equal(d.lens.surfaces[k].figure.seed, 5 + k);
});

test('wear levels keep drops, clean and used are the contamination presets clean and lightDust', () => {
  const d = lens('dgauss.50mm.json');
  d.contamination = { enabled: true, front: { drops: { enabled: true, coverage: 0.1 } } };
  applyWear(d, 'neglected', 3);
  assert.equal(d.contamination.front.drops.enabled, true);
  assert.equal(wearOf(d, 3), 'neglected');
  normalizeRig(d);
  const e = lens('dgauss.50mm.json');
  applyWear(e, 'clean', 3);
  assert.equal(contaminationPresetOf(e.contamination), 'clean');
  applyWear(e, 'used', 3);
  assert.equal(contaminationPresetOf(e.contamination), 'lightDust');
  for (const name of Object.keys(WEAR_PRESETS)) {
    applyWear(e, name, 9);
    assert.equal(wearOf(e, 9), name);
  }
});

test('an aspheric surface takes ripple, a spherical one none', () => {
  const surfaces = [
    { type: 'asphere', radius: 30, thickness: 3, glass: 'N-BK7', semiDiameter: 10, conic: -1, coefficients: [0, 0, 0, 0] },
    { type: 'sphere', radius: -30, thickness: 20, glass: 'air', semiDiameter: 10 },
  ];
  const d = { lens: { surfaces } };
  applyBuild(d, 'commercial', 4);
  assert.ok(surfaces[0].figure.ringsNm > 0);
  assert.equal(surfaces[1].figure.ringsNm, 0);
  assert.equal(surfaces[0].figure.irregularityMm, 5);
});
