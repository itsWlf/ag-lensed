// Stage reads of a USD sequence in the sources pane (host/web/panes/sourcesSequence.js): one read at a time, the frame on screen first, no frame read twice at once, no read per frame stepped through, and no read the playback provider queued under an older signature.

import assert from 'node:assert/strict';
import { fakeDomTest as test } from './fakedom.js';
import { docOf, makeApp } from './paneharness.js';
import { defaultRig } from '../core/rig.js';

const { installSequence } = await import('../host/web/panes/sourcesSequence.js');
const { sidecar } = await import('../host/web/io/sidecar.js');

const settle = () => new Promise((r) => setTimeout(r, 0));

// The sequence section on an app with a USD sequence of frames 1 to 10, its stage reads held until release(time) answers them.
function sequenceSection() {
  const doc = docOf(defaultRig());
  doc.sources.mode = 'usd';
  const app = makeApp(doc);
  const shown = [];
  app.status = (message) => shown.push(message);
  app.setSequence = (seq, at) => { app.sequence = seq; app.frame = at ?? seq.frames[0]; };
  app.setPlate = (plate) => { app.plate = plate; };
  const frames = [];
  const pane = {
    extractionSignature: () => JSON.stringify(app.rig.sources), exrSignature: () => '', lensSignature: () => '', emissionSignature: () => '',
    labelInputs() {}, usdSettings: () => ({ camera: null, lights: {}, includeDome: false }), usdFrameField: { set() {} },
    withInFrame: (list) => list, setFrameEmitters: (plate, stage) => frames.push(stage), emittedFor: (plate, stage) => [...plate, ...stage], stage: { path: 'stage.usda' },
  };
  installSequence(pane, app);
  const reads = [];
  const held = new Map();
  sidecar.usdEmitters = (path, rig, camera, options) => {
    reads.push(options.time);
    return new Promise((resolve) => held.set(options.time, () => resolve({ emitters: [{ lightPath: `/key${options.time}` }] })));
  };
  const release = async (time) => { held.get(time)(); held.delete(time); await settle(); await settle(); };
  pane.startSequence({ kind: 'usd', name: 'stage', path: 'stage.usda', frames: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] }, 1);
  return { app, pane, reads, release, frames, shown };
}

test('stepping through frames while a stage read runs reads only the newest frame next', async () => {
  const saved = sidecar.usdEmitters;
  try {
    const { app, pane, reads, release, frames, shown } = sequenceSection();
    pane.loadFrame();
    await settle();
    assert.deepEqual(reads, [1]);
    for (const f of [2, 3, 4, 5]) {
      app.frame = f;
      pane.loadFrame();
      await settle();
    }
    assert.deepEqual(reads, [1], 'no read starts while frame 1 is read');
    assert.match(shown.at(-1), /Frame 5: waiting for the stage read of frame 1/);
    await release(1);
    assert.deepEqual(reads, [1, 5], 'only the newest frame is read next');
    assert.match(shown.at(-1), /Frame 5: reading the stage lights with occlusion/);
    await release(5);
    assert.deepEqual(frames.at(-1), [{ lightPath: '/key5' }]);
  } finally {
    sidecar.usdEmitters = saved;
  }
});

test('the playback provider skips a read queued under a signature that changed before its turn', async () => {
  const saved = sidecar.usdEmitters;
  try {
    const { app, pane, reads, release } = sequenceSection();
    const first = app.frameProvider.emittersAt(1);
    const second = app.frameProvider.emittersAt(2);
    await settle();
    assert.deepEqual(reads, [1]);
    app.edit((d) => { d.sources.usd.occlusion = false; });
    pane.refreshSequence();
    await release(1);
    assert.deepEqual(await first, [{ lightPath: '/key1' }]);
    assert.deepEqual(await second, []);
    assert.deepEqual(reads, [1], 'frame 2 was not read');
  } finally {
    sidecar.usdEmitters = saved;
  }
});

test('the frame on screen is read before a playback fill read queued earlier', async () => {
  const saved = sidecar.usdEmitters;
  try {
    const { app, pane, reads, release, frames } = sequenceSection();
    pane.loadFrame();
    await settle();
    const fill = app.frameProvider.emittersAt(3);
    await settle();
    assert.deepEqual(reads, [1], 'the fill read waits for the read in flight');
    app.frame = 5;
    pane.loadFrame();
    await settle();
    await release(1);
    assert.deepEqual(reads, [1, 5], 'the frame on screen goes first');
    await release(5);
    assert.deepEqual(frames.at(-1), [{ lightPath: '/key5' }]);
    assert.deepEqual(reads, [1, 5, 3], 'the fill read follows and is not dropped');
    await release(3);
    assert.deepEqual(await fill, [{ lightPath: '/key3' }]);
  } finally {
    sidecar.usdEmitters = saved;
  }
});

test('the frame on screen and a fill read of the same frame share one read', async () => {
  const saved = sidecar.usdEmitters;
  try {
    const { app, pane, reads, release, frames } = sequenceSection();
    const other = app.frameProvider.emittersAt(2);
    await settle();
    pane.loadFrame();
    const same = app.frameProvider.emittersAt(1);
    await settle();
    assert.deepEqual(reads, [2]);
    await release(2);
    await other;
    assert.deepEqual(reads, [2, 1]);
    await release(1);
    assert.deepEqual(await same, [{ lightPath: '/key1' }]);
    assert.deepEqual(frames.at(-1), [{ lightPath: '/key1' }]);
    assert.deepEqual(reads, [2, 1], 'frame 1 was read once');
  } finally {
    sidecar.usdEmitters = saved;
  }
});
