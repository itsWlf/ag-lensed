// The depth channel rule (docs/SCENE.md, Depth channel): findDepthChannel of host/web/panes/focusPick.js against the cases of tests/fixtures/depth_channels.json, which plate.rs and the sidecar run as well.
// Also the page's use of it: plateDepthChannel on part qualified names, the FG fill with a named channel, and the depth read error of the native viewport.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import './fakedom.js';

const { findDepthChannel, plateDepthChannel } = await import('../host/web/panes/focusPick.js');
const { autoFillSpec, depthMissing, depthNoteTip, depthReadError, NO_DEPTH_NOTE_TIP } = await import('../host/web/panes/sourcesDepth.js');

const { cases } = JSON.parse(readFileSync(new URL('./fixtures/depth_channels.json', import.meta.url), 'utf8'));

test('the rule finds the depth channel of every case', () => {
  assert.ok(cases.length >= 20);
  for (const c of cases) assert.deepEqual(findDepthChannel(c.parts, c.prefix, c.named), c.expect, c.name);
});

test('the page finds the depth channel among part qualified names, the color part first', () => {
  const blender = ['ViewLayer.Combined.R', 'ViewLayer.Combined.G', 'ViewLayer.Combined.B', 'ViewLayer.Depth.Z', 'ViewLayer.Position.Z'];
  assert.equal(plateDepthChannel(blender, 'ViewLayer.Combined'), 'ViewLayer.Depth.Z');
  assert.equal(plateDepthChannel(['depth/Z', 'rgba/R', 'rgba/G', 'rgba/B', 'rgba/Z'], 'rgba'), 'Z');
  assert.equal(plateDepthChannel(['rgba/R', 'rgba/G', 'rgba/B', 'aux/Z-depth.Y'], 'rgba'), 'Z-depth.Y');
  assert.equal(plateDepthChannel(['R', 'G', 'B', 'P.X', 'P.Y', 'P.Z', 'N.Z'], null), null);
  assert.equal(plateDepthChannel(['R', 'G', 'B', 'P.Z'], null, 'P.Z'), 'P.Z');
});

test('a Blender plate offers its view layer depth, and a named channel is the only one looked for', () => {
  const plate = { path: 'D:/shots/blender.exr', info: { channels: ['ViewLayer.Combined.A', 'ViewLayer.Combined.B', 'ViewLayer.Combined.G', 'ViewLayer.Combined.R', 'ViewLayer.Depth.Z', 'ViewLayer.Mist.Z'] }, color: null };
  const custom = { depthFrom: 'custom' };
  assert.deepEqual(autoFillSpec(plate, custom).layers[0], { path: 'D:/shots/blender.exr', layer: 'ViewLayer.Combined', depthChannel: 'ViewLayer.Depth.Z' });
  assert.equal(autoFillSpec(plate, { ...custom, depthChannel: 'ViewLayer.Mist.Z' }).layers[0].depthChannel, 'ViewLayer.Mist.Z');
  assert.equal(autoFillSpec(plate, { ...custom, depthChannel: 'Z' }), null);
  // Under Auto the layer names no channel, and the readers find it.
  assert.deepEqual(autoFillSpec(plate).layers[0], { path: 'D:/shots/blender.exr', layer: 'ViewLayer.Combined', depthChannel: null });
});

test('a depth read error is told from an engine failure, and the notes say so', () => {
  assert.equal(depthReadError(new Error('native viewport: viewport depth layers: D:/a.exr: no depth channel')), 'D:/a.exr: no depth channel');
  assert.equal(depthReadError({ message: 'viewport depth layers: inputs.depth: no file' }), 'inputs.depth: no file');
  assert.equal(depthReadError(new Error('native viewport: device lost')), null);
  assert.equal(depthReadError(null), null);
  const doc = { depthOfField: { enabled: true, useDepth: true } };
  const depth = { layers: [{ path: 'a.exr' }] };
  assert.equal(depthMissing(doc, depth), false);
  assert.equal(depthMissing(doc, depth, 'a.exr: no depth channel'), true);
  assert.equal(depthMissing({ depthOfField: { enabled: false } }, depth, 'a.exr: no depth channel'), false);
  assert.equal(depthNoteTip(null), NO_DEPTH_NOTE_TIP);
  assert.match(depthNoteTip('a.exr: no depth channel'), /a\.exr: no depth channel/);
});

// The Depth layers section on the stand in DOM: an edited depth channel field fills the FG layer from the plate while no layer is set.
const { fakeDomTest, fire, installFakeDom } = await import('./fakedom.js');
const { makeApp, docOf } = await import('./paneharness.js');
const { defaultRig } = await import('../core/rig.js');
const { installDepth } = await import('../host/web/panes/sourcesDepth.js');

fakeDomTest('an edited depth channel field fills the FG layer from the plate while no layer is set', () => {
  installFakeDom();
  const app = makeApp(docOf(defaultRig()));
  const statuses = [];
  Object.assign(app, {
    depth: null,
    plate: { kind: 'exr' },
    sequence: null,
    status: (text, error) => statuses.push([text, !!error]),
    setDepth(spec) { app.depth = spec || null; app.notify('depth'); },
  });
  const pane = { exr: { path: 'D:/shots/odd.exr', info: { channels: ['B', 'G', 'R', 'height', 'mydepth'] } } };
  installDepth(pane, app);
  // The depth channel menu lists the plate's channels under any Depth from.
  const field = pane.depthGroup.el.querySelector('[data-doc="src.depth.channel"]');
  assert.deepEqual([...field.options].map((o) => o.value), ['', 'B', 'G', 'R', 'height', 'mydepth']);
  const from = pane.depthGroup.el.querySelector('[data-doc="src.depth.from"]');
  from.value = 'custom';
  fire(from, 'change');
  // A name the plate has fills the FG layer with it.
  field.value = 'height';
  fire(field, 'change');
  assert.deepEqual(app.depth?.layers, [{ path: 'D:/shots/odd.exr', layer: null, depthChannel: 'height' }]);
  // With a layer set, the field edits the layers as before.
  field.value = 'mydepth';
  fire(field, 'change');
  assert.equal(app.depth.layers[0].depthChannel, 'mydepth');
  // Auto hands the choice back to the readers, and a channel chosen under a convention is kept.
  field.value = '';
  fire(field, 'change');
  assert.equal(app.depth.layers[0].depthChannel, null);
  from.value = 'blender';
  fire(from, 'change');
  field.value = 'height';
  fire(field, 'change');
  assert.deepEqual([app.depth.depthFrom, app.depth.layers[0].depthChannel], ['blender', 'height']);
});
