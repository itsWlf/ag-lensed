// Depth from (docs/SCENE.md, Depth from): depthReading and its helpers of host/web/panes/focusPick.js against the cases of tests/fixtures/depth_conventions.json, which plate.rs and the sidecar run as well.
// Also the Depth layers section on the stand in DOM: the dropdown, the readout from the evidence of POST /api/depth/reading, the rows Custom edits, and an older scene shown as Custom.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import './fakedom.js';

const { depthReading, readingReady, readingDepthMm, depthStats, depthFromOf, findLayerChannel, DEPTH_CONVENTIONS, DEPTH_UNIT_MM } = await import('../host/web/panes/focusPick.js');
const { depthReadout, readingSpec, DEPTH_FROM } = await import('../host/web/panes/sourcesDepth.js');

const fixture = JSON.parse(readFileSync(new URL('./fixtures/depth_conventions.json', import.meta.url), 'utf8'));
const number = (v) => ({ inf: Infinity, '-inf': -Infinity, nan: NaN })[v] ?? v;
const options = (s) => ({
  from: s.from ?? 'auto', unitMm: DEPTH_UNIT_MM[s.unit ?? 'm'], inverse: !!s.inverse, normalized: !!s.normalized,
  near: s.near ?? null, far: s.far ?? null, whiteNear: !!s.whiteNear,
});

test('every reading case resolves as the fixture says', () => {
  assert.ok(fixture.readings.length >= 20);
  for (const c of fixture.readings) {
    const r = depthReading(options(c.settings), c.attributes, c.channel, c.stats);
    const want = c.expect;
    assert.deepEqual(
      [r.convention, r.encoding, r.whiteNear, r.unitMm, r.confident, readingReady(r), r.readout],
      [want.convention, want.encoding, want.whiteNear, DEPTH_UNIT_MM[want.unit], want.confident, want.ready, want.readout],
      c.name,
    );
  }
});

test('every conversion case gives the fixture depths', () => {
  for (const c of fixture.conversions) {
    const r = { encoding: c.reading.encoding, whiteNear: !!c.reading.whiteNear, unitMm: DEPTH_UNIT_MM[c.reading.unit], near: c.reading.near ?? null, far: c.reading.far ?? null };
    c.values.forEach((v, k) => {
      const got = readingDepthMm(r, number(v));
      const want = c.expect[k];
      if (want === null) assert.equal(got, Infinity, `${c.name}: ${v}`);
      else assert.ok(Math.abs(got - want) <= 1e-9 * Math.abs(want), `${c.name}: ${v} gave ${got}, want ${want}`);
    });
  }
});

test('every stats case summarizes the finite values', () => {
  for (const c of fixture.stats) assert.deepEqual(depthStats(c.values.map(number)), c.expect, c.name);
});

test('the old scene rule picks Custom for any explicit reading', () => {
  for (const c of fixture.from) assert.equal(depthFromOf(c.depth), c.expect, c.name);
});

test('a convention looks for its channels first', () => {
  for (const c of fixture.channels) assert.deepEqual(findLayerChannel(c.parts, c.prefix, c.named, c.from), c.expect, c.name);
});

test('the dropdown lists Auto, every convention, and Custom', () => {
  assert.deepEqual(DEPTH_FROM.map(([id]) => id), ['auto', ...DEPTH_CONVENTIONS.map((c) => c.id), 'custom']);
  assert.deepEqual(readingSpec({ depthFrom: 'vray', depthInverse: true, depthNormalized: true, depthNear: 1, depthFar: null }), { depthUnit: 'm', depthInverse: false, depthFrom: 'vray', depthNear: 1 });
  assert.deepEqual(readingSpec({ depthFrom: 'custom', depthNormalized: true, depthWhiteNear: true }), { depthUnit: 'm', depthInverse: false, depthFrom: 'custom', depthNormalized: true, depthWhiteNear: true });
});

test('the readout joins the layers that read differently and waits for Auto evidence', () => {
  const depth = { layers: [{ path: 'fg.exr' }, { path: 'bg.exr' }], depthUnit: 'm', depthFrom: 'auto' };
  const blender = { attributes: { Software: 'Blender 5.2.3' }, channel: 'ViewLayer.Depth.Z', stats: { finite: 4, min: 2, max: 30 } };
  const plain = { attributes: {}, channel: 'Z', stats: { finite: 4, min: 2, max: 30 } };
  assert.equal(depthReadout(depth, null), 'Auto');
  assert.equal(depthReadout(depth, { layers: [blender, blender] }), 'Auto: Blender, m');
  assert.equal(depthReadout(depth, { layers: [blender, plain] }), 'FG: Auto: Blender, m; MG: Auto: distance, m (unconfirmed)');
  assert.equal(depthReadout(depth, { layers: [blender, { error: 'bg.exr: no such file' }] }), 'FG: Auto: Blender, m');
  assert.equal(depthReadout({ ...depth, depthFrom: 'vray' }, null), 'V-Ray, normalized: enter near and far');
  assert.equal(depthReadout({ ...depth, depthFrom: undefined, depthUnit: 'cm' }, null), 'distance, cm');
  assert.equal(depthReadout(null, null), '');
});

// The Depth layers section on the stand in DOM.
const { fakeDomTest, fire, installFakeDom } = await import('./fakedom.js');
const { makeApp, docOf } = await import('./paneharness.js');
const { defaultRig } = await import('../core/rig.js');
const { installDepth } = await import('../host/web/panes/sourcesDepth.js');

// The section with app.depth set to depth and every evidence request answered from answers (by first layer path); returns its controls and the requests made.
function section(depth, answers = {}) {
  installFakeDom();
  const app = makeApp(docOf(defaultRig()));
  Object.assign(app, { depth, plate: null, sequence: null, status() {}, frameNumber: () => 1, setDepth(spec) { app.depth = spec || null; app.notify('depth'); } });
  const asked = [];
  const pane = {};
  installDepth(pane, app, { info: (path) => Promise.resolve({ channels: path === 'v.exr' ? ['R', 'VRayZDepth.R'] : [] }), evidence: (body) => { asked.push(body); return Promise.resolve(answers[body.depth.layers[0].path] ?? { layers: [] }); } });
  const q = (key) => pane.depthGroup.el.querySelector(`[data-doc="${key}"]`);
  const readout = () => q('src.depth.from').parentElement.children[1].textContent;
  const range = () => q('src.depth.near').parentElement;
  return { app, q, readout, range, asked };
}

const settle = () => new Promise((r) => setImmediate(r));

fakeDomTest('Auto shows the reading its evidence resolves, and a normalized one asks for near and far', async () => {
  const vray = { layers: [{ attributes: {}, channel: 'VRayZDepth.R', stats: { finite: 9, min: 0, max: 1 } }] };
  const { app, q, readout, range, asked } = section({ layers: [{ path: 'v.exr', layer: null, depthChannel: null }], depthUnit: 'm', depthInverse: false, depthFrom: 'auto' }, { 'v.exr': vray });
  assert.equal(q('src.depth.from').value, 'auto');
  assert.equal(readout(), 'Auto');
  await settle();
  assert.deepEqual(asked.at(-1), { depth: app.depth, frame: null });
  assert.equal(readout(), 'Auto: V-Ray, normalized: enter near and far');
  assert.equal(range().classList.contains('hidden'), false);
  assert.equal(q('src.depth.normalized').checked, true);
  assert.equal(q('src.depth.normalized').disabled, true);
  assert.equal(q('src.depth.channel').value, '');
  assert.deepEqual([...q('src.depth.channel').options].map((o) => o.textContent), ['Auto: VRayZDepth.R', 'R', 'VRayZDepth.R']);
  q('src.depth.near').value = '0.5';
  fire(q('src.depth.near'), 'change');
  q('src.depth.far').value = '40';
  fire(q('src.depth.far'), 'change');
  assert.deepEqual(app.depth, { layers: [{ path: 'v.exr', layer: null, depthChannel: null }], depthUnit: 'm', depthInverse: false, depthFrom: 'auto', depthNear: 0.5, depthFar: 40 });
  await settle();
  assert.equal(readout(), 'Auto: V-Ray, normalized, m');
});

fakeDomTest('choosing a convention sets its unit, and Custom edits the switches', async () => {
  const { app, q, readout, range } = section({ layers: [{ path: 'u.exr', layer: null, depthChannel: null }], depthUnit: 'm', depthInverse: false, depthFrom: 'auto' });
  q('src.depth.from').value = 'unreal';
  fire(q('src.depth.from'), 'change');
  assert.equal(app.depth.depthFrom, 'unreal');
  assert.equal(app.depth.depthUnit, 'cm');
  assert.equal(readout(), 'Unreal, cm');
  assert.equal(range().classList.contains('hidden'), true);
  q('src.depth.from').value = 'custom';
  fire(q('src.depth.from'), 'change');
  assert.equal(q('src.depth.inverse').disabled, false);
  q('src.depth.normalized').checked = true;
  fire(q('src.depth.normalized'), 'change');
  assert.equal(app.depth.depthNormalized, true);
  assert.equal(range().classList.contains('hidden'), false);
  assert.equal(readout(), 'normalized: enter near and far');
});

fakeDomTest('an older scene with an explicit reading shows as Custom with its values', () => {
  const { q, readout } = section({ layers: [{ path: 'old.exr', layer: null, depthChannel: 'Z' }], depthUnit: 'cm', depthInverse: true });
  assert.equal(q('src.depth.from').value, 'custom');
  assert.equal(q('src.depth.inverse').checked, true);
  assert.equal(q('src.depth.inverse').disabled, false);
  assert.equal(q('src.depth.channel').value, 'Z');
  assert.equal(readout(), 'inverse, cm');
});
