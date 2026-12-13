// The Manual source section of the sources pane (host/web/panes/sourcesManual.js) on the stand in DOM (tests/fakedom.js): every manual source of a scene that is on is emitted, as lensed render emits them (engine/lensed-pack/src/document.rs).

import assert from 'node:assert/strict';
import { fakeDomTest as test } from './fakedom.js';
import { docOf, makeApp } from './paneharness.js';
import { defaultRig } from '../core/rig.js';
import { defaultScene } from '../core/scene.js';

const { installManual } = await import('../host/web/panes/sourcesManual.js');

test('every manual source of the scene that is on is emitted with its index, and the section edits the first', () => {
  const app = makeApp(docOf(defaultRig()));
  const scene = defaultScene();
  const first = scene.emitters.manual[0];
  scene.emitters.manual = [
    { ...first, on: true, xDeg: 1, yDeg: 2 },
    { ...first, on: false, xDeg: 3, yDeg: 0 },
    { ...first, on: true, xDeg: -4, yDeg: 1, intensity: 7, spectrum: 'sodium' },
  ];
  app.scene = scene;
  app.updateScene = (fn) => fn(app.scene);
  const pane = { emitTest() {}, efl: () => ({ x: 50, y: 50 }) };
  installManual(pane, app);
  const list = pane.manualEmitters();
  assert.deepEqual(list.map((e) => e.manualIndex), [0, 2]);
  const tan = (deg) => Math.tan((deg * Math.PI) / 180);
  const l = Math.hypot(tan(-4), tan(1), 1);
  assert.deepEqual(list[1].dir, [tan(-4) / l, tan(1) / l, -1 / l]);
  assert.deepEqual(list[1].radiance, [7, 7, 7]);
  assert.equal(list[1].spectrum, 'sodium');
  // An edit of the section changes the first entry and keeps the others.
  app.sources.setManual({ xDeg: 5, on: false });
  assert.equal(app.scene.emitters.manual[0].xDeg, 5);
  assert.deepEqual(app.scene.emitters.manual.slice(1).map((m) => [m.on, m.xDeg]), [[false, 3], [true, -4]]);
  assert.deepEqual(pane.manualEmitters().map((e) => e.manualIndex), [2]);
});
