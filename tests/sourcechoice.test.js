// The Sources choice (host/web/panes/sourceChoice.js): its labels in every host, the rig's sources.mode for it in the standalone app, and what the app emits for it.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { SOURCE_CHOICES, SOURCE_CHOICE_LABELS, SOURCE_MODE_LABELS, modeChoice, plateMode, readsPlate, readsScene, choiceSources } from '../host/web/panes/sourceChoice.js';
import { emittedSources } from '../host/web/panes/hostSources.js';
import { SOURCE_MODES } from '../core/rig.js';

const text = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

test('the choice has the option labels of the Nuke node, the OpenFX plugin, and the After Effects plugin', () => {
  const labels = SOURCE_CHOICES.map((k) => SOURCE_CHOICE_LABELS[k]);
  assert.deepEqual(labels, ['Plate', '3D', 'Manual', 'Plate + 3D']);
  assert.ok(text('plugins/ofx/src/lensed_ofx.h').includes(`kSourcesLabels[] = {${labels.map((l) => `"${l}"`).join(', ')}}`));
  assert.ok(text('plugins/ae/src/lib.rs').includes(`SOURCES_LABELS: [&str; 4] = [${labels.map((l) => `"${l}"`).join(', ')}]`));
  assert.ok(text('docs/NUKE.md').includes(`| Sources | \`sources\` | choice | Manual | ${labels.join(', ')} |`));
});

test('every sources.mode has a choice and a label, the host labels for the modes a host has', () => {
  assert.deepEqual(Object.keys(SOURCE_MODE_LABELS), SOURCE_MODES);
  assert.deepEqual(SOURCE_MODES.map(modeChoice), ['plate', 'plate', '3d', 'plate3d']);
  for (const mode of ['luminance', 'usd', 'luminance+usd']) assert.equal(SOURCE_MODE_LABELS[mode], SOURCE_CHOICE_LABELS[modeChoice(mode)]);
  assert.deepEqual(SOURCE_MODES.map(plateMode), ['luminance', 'position', null, 'luminance']);
  assert.deepEqual(SOURCE_MODES.map((m) => [readsPlate(modeChoice(m)), readsScene(modeChoice(m))]), [[true, false], [true, false], [false, true], [true, true]]);
});

// An emitter `deg` degrees right of the axis.
const at = (deg, id, angularRadius = 0) => ({ id, dir: [Math.sin((deg * Math.PI) / 180), 0, -Math.cos((deg * Math.PI) / 180)], radiance: [1, 1, 1], angularRadius });
const ids = (list) => list.map((e) => e.id);

test('the standalone app emits the sources of its Sources choice: the plate, the stage, or both merged', () => {
  const input = [at(0, 'lamp'), at(6, 'practical')];
  const usd = [at(0.4, 'lamp3d')];
  const manual = at(-3, 'manual');
  const all = { input, usd, manual, manualOn: true, radiusDeg: 1 };
  assert.deepEqual(ids(emittedSources(null, { ...all, mode: 'luminance' })), ['lamp', 'practical', 'manual']);
  assert.deepEqual(ids(emittedSources(null, { ...all, mode: 'position' })), ['lamp', 'practical', 'manual']);
  assert.deepEqual(ids(emittedSources(null, { ...all, mode: 'usd' })), ['lamp3d', 'manual']);
  // Plate + 3D drops the plate source within the match radius beyond a stage light's disk, as a host's Plate + 3D does.
  assert.deepEqual(ids(emittedSources(null, { ...all, mode: 'luminance+usd' })), ['practical', 'lamp3d', 'manual']);
  assert.deepEqual(ids(emittedSources(null, { ...all, mode: 'luminance+usd', radiusDeg: 0.1 })), ['lamp', 'practical', 'lamp3d', 'manual']);
  assert.deepEqual(ids(emittedSources(null, { ...all, mode: 'luminance+usd' })), ids(emittedSources('plate3d', all)));
  // The input's sources switch (emitters.plate) off leaves the manual source.
  assert.deepEqual(ids(emittedSources(null, { ...all, mode: 'luminance+usd', plateOn: false })), ['manual']);
  assert.deepEqual(emittedSources(null, { ...all, mode: 'luminance+usd', enabled: false }), []);
});

test('Plate + 3D with only one side loaded emits that side', () => {
  const plate = [at(0, 'lamp')];
  const scene = [at(0.4, 'lamp3d')];
  assert.deepEqual(ids(choiceSources('plate3d', plate, [], 1)), ['lamp']);
  assert.deepEqual(ids(choiceSources('plate3d', [], scene, 1)), ['lamp3d']);
  assert.deepEqual(choiceSources('manual', plate, scene, 1), []);
});
