// Pure parts of the quick panel (host/web/panes/quickbar.js) and its layer state (host/web/panes/layers.js):
// the row to rig panel group mapping from the artifact registry and the slider ranges.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { panelRows } from '../host/web/gpu/artifacts/registry.js';
import { gainRange, EXPOSURE_RANGE, THRESHOLD_LOG10, BRIGHTNESS_LOG10, formatThreshold } from '../host/web/panes/quickbar.js';

// The rig panel group (host/web/ui/layout.js group() keys, as used in host/web/panes/rigPanel.js) each layer's name opens,
// or "sources" for the plate row, which has no rig group and focuses the sources pane instead.
const EXPECTED_PANEL = {
  plate: 'sources',
  lensBlur: 'lensBlur',
  depthOfField: 'depthOfField',
  primary: 'render',
  ghosts: 'ghosts',
  barrel: 'barrel',
  starburst: 'starburst',
  glare: 'glare',
  contamination: 'contamination',
  edgeScatter: 'edgeScatter',
  bloom: 'sensorArtifacts',
  halation: 'sensorArtifacts',
  dust: 'sensorArtifacts',
  noise: 'sensorResponse',
  grain: 'sensorResponse',
  sensorResponse: 'sensorResponse',
};

test('every layer of the artifact registry opens the expected rig panel group, and none are missing or extra', () => {
  const rows = panelRows();
  assert.deepEqual(rows.map((r) => r.key).sort(), Object.keys(EXPECTED_PANEL).sort());
  for (const r of rows) assert.equal(r.panel, EXPECTED_PANEL[r.key], r.key);
});

test('every gain slider includes a gain of 1, and the ghost slider lifts a typical ghost (1/10,000 of its source) to its source without running into the millions', () => {
  for (const r of panelRows()) {
    const [lo, hi] = gainRange(r.key);
    assert.ok(lo < 0 && hi > 0, r.key);
  }
  const [, hi] = gainRange('ghosts');
  assert.ok(2 ** hi >= 1e4 && hi <= 16, `ghosts reach 2^${hi}`);
});

test('exposure, threshold, and brightness sliders cover their defaults', () => {
  assert.ok(EXPOSURE_RANGE[0] < 0 && EXPOSURE_RANGE[1] > 0);
  assert.ok(10 ** THRESHOLD_LOG10[0] <= 1 && 10 ** THRESHOLD_LOG10[1] >= 1);
  assert.ok(10 ** BRIGHTNESS_LOG10[0] <= 100 && 10 ** BRIGHTNESS_LOG10[1] >= 20000);
});

test('a gain of 1 sits at the middle of every gain slider, and the slider mapping round trips', async () => {
  const { stopsToSlider, sliderToStops, SLIDER_STEPS } = await import('../host/web/panes/quickbar.js');
  for (const r of panelRows()) {
    const range = gainRange(r.key);
    assert.equal(stopsToSlider(0, range), SLIDER_STEPS / 2, r.key);
    assert.equal(stopsToSlider(range[0], range), 0, r.key);
    assert.equal(stopsToSlider(range[1], range), SLIDER_STEPS, r.key);
    for (const s of [range[0], -1.5, 0, 2.25, range[1]]) assert.ok(Math.abs(sliderToStops(stopsToSlider(s, range), range) - s) < 1e-9, `${r.key} ${s}`);
  }
});

test('the threshold shows four significant digits', () => {
  assert.equal(formatThreshold(0.70534), '0.7053');
  assert.equal(formatThreshold(5), '5');
  assert.equal(formatThreshold(12.345), '12.35');
  assert.equal(formatThreshold(1234.6), '1235');
  assert.equal(formatThreshold(0.0012346), '0.001235');
});

test('the f-number rungs are the marked third stops from f/0.5 to f/64, and a drag position round trips on them', async () => {
  const { F_STOPS, formatFNumber } = await import('../host/web/panes/quickbar.js');
  const { ladderIndex } = await import('../host/web/ui/scrub.js');
  assert.equal(F_STOPS.length, 43);
  F_STOPS.forEach((f, i) => {
    const exact = 0.5 * 2 ** (i / 6);
    assert.ok(Math.abs(f / exact - 1) < 0.05, `rung ${i}: ${f} against ${exact}`);
    assert.equal(ladderIndex(F_STOPS, f), i);
  });
  assert.equal(ladderIndex(F_STOPS, 0.1), 0);
  assert.equal(ladderIndex(F_STOPS, 100), F_STOPS.length - 1);
  const between = ladderIndex(F_STOPS, 3);
  assert.ok(between > F_STOPS.indexOf(2.8) && between < F_STOPS.indexOf(3.2));
  assert.equal(formatFNumber(2.8), '2.8');
  assert.equal(formatFNumber(1.414), '1.41');
  assert.equal(formatFNumber(12.66), '12.7');
});
