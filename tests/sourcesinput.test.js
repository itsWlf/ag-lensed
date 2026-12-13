// The Input section of the sources pane (host/web/panes/sourcesInput.js) on the stand in DOM (tests/fakedom.js), with the sidecar's calls answered here: a stage or a plate that cannot be read leaves the open one as it was.

import assert from 'node:assert/strict';
import { fakeDomTest as test, fire } from './fakedom.js';
import { docOf, makeApp } from './paneharness.js';
import { defaultRig } from '../core/rig.js';

const { installInput } = await import('../host/web/panes/sourcesInput.js');
const { sidecar } = await import('../host/web/io/sidecar.js');

// Replaces methods of the sidecar client for one test and returns the function that puts them back.
function answer(methods) {
  const saved = Object.fromEntries(Object.keys(methods).map((k) => [k, Object.getOwnPropertyDescriptor(sidecar, k)]));
  Object.assign(sidecar, methods);
  return () => { for (const [k, d] of Object.entries(saved)) Object.defineProperty(sidecar, k, d); };
}

// The Input section on an app whose sources come from a USD stage, with the status bar and the emitted sources recorded.
function section(mode = 'usd') {
  const doc = docOf(defaultRig());
  doc.sources.mode = mode;
  const app = makeApp(doc);
  const shown = [];
  app.status = (message, isError = false) => shown.push([message, isError]);
  app.updateScene = () => {};
  app.setPlate = (plate) => { app.plate = plate; };
  app.setSequence = (seq) => { app.sequence = seq; };
  const emitted = [];
  const staged = [];
  const started = [];
  const extracts = [];
  const pane = {
    scheduleExtract: () => extracts.push(app.sequence?.kind ?? null), showSequenceRows() {}, startSequence: (seq) => { started.push(seq.kind); app.sequence = seq; },
    setInputEmitters: (list) => emitted.push(list), setStageEmitters: (list) => { pane.stageList = list; staged.push(list); },
    hasPlate: () => !!app.plate || (!!app.sequence && app.sequence.kind !== 'usd'),
    fileLabel: document.createElement('span'), testOn: { checked: false }, test: {}, trackRow: document.createElement('div'), stage: null, stageList: [],
  };
  installInput(pane, app);
  const field = (key) => pane.inputGroup.el.querySelectorAll('input').find((el) => el.dataset.doc === key);
  const button = (key) => pane.inputGroup.el.querySelectorAll('button').find((el) => el.dataset.doc === key);
  return { app, pane, shown, emitted, staged, started, extracts, field, button };
}

const settle = () => new Promise((r) => setTimeout(r, 0));
const STAGE = { cameras: [{ path: '/cam', animated: false, samples: [{ time: null, focalLengthMm: 50, horizontalApertureMm: 36, verticalApertureMm: 24 }] }], lights: [], sources: [], frameRange: null };

test('a stage that cannot be read leaves the open stage, its sources, and the USD path field as they were', async () => {
  const restore = answer({
    available: true,
    usdInventory: async (path) => (path === 'good.usda' ? STAGE : { ...STAGE, cameras: [] }),
    usdEmitters: async (path) => {
      if (path === 'good.usda') return { emitters: [{ lightPath: '/key' }], lights: 1, skipped: [] };
      throw new Error('/api/usd/emitters: the stage has no camera');
    },
  });
  try {
    const { app, pane, shown, staged, field, button } = section();
    field('sources.usd.path').value = 'good.usda';
    fire(button('src.input.usdExtract'), 'click');
    await settle();
    assert.deepEqual(staged.at(-1), [{ lightPath: '/key' }]);
    assert.equal(app.doc.sources.usd.path, 'good.usda');
    assert.equal(pane.stage.path, 'good.usda');
    const calls = staged.length;
    field('sources.usd.path').value = 'empty.usda';
    fire(button('src.input.usdExtract'), 'click');
    await settle();
    assert.deepEqual(shown.at(-1), ['/api/usd/emitters: the stage has no camera', true]);
    assert.equal(field('sources.usd.path').value, 'good.usda');
    assert.equal(app.doc.sources.usd.path, 'good.usda');
    assert.equal(staged.length, calls);
    assert.equal(pane.stage.path, 'good.usda');
  } finally {
    restore();
  }
});

test('a plate path that cannot be read leaves the source path field as it was', async () => {
  const restore = answer({
    available: true,
    sequence: async () => ({ count: 1 }),
    exrInfo: async (path) => {
      if (path === 'good.exr') return { path: 'good.exr', width: 4, height: 2, channels: ['R', 'G', 'B'], metadata: {} };
      throw new Error('/api/exr/info: not an image file');
    },
    exrPreview: async () => { throw new Error('no preview here'); },
  });
  try {
    const { app, shown, field } = section('luminance');
    const path = field('src.input.path');
    path.value = 'good.exr';
    fire(path, 'keydown', { key: 'Enter' });
    await settle();
    assert.equal(app.plate?.path, 'good.exr');
    path.value = 'bad.exr';
    fire(path, 'keydown', { key: 'Enter' });
    await settle();
    assert.equal(shown.at(-1)[1], true);
    assert.equal(path.value, 'good.exr');
    assert.equal(app.plate.path, 'good.exr');
  } finally {
    restore();
  }
});

test('a dropped TIFF is uploaded and opened through the sidecar', async () => {
  const uploaded = [];
  const restore = answer({
    available: true,
    upload: async (file) => { uploaded.push(file.name); return { path: `D:/plates/${file.name}` }; },
    sequence: async () => ({ count: 1 }),
    exrInfo: async (path) => ({ path, width: 4, height: 2, channels: ['R', 'G', 'B'], metadata: {} }),
    exrPreview: async () => { throw new Error('no preview here'); },
  });
  try {
    const { app, pane } = section('luminance');
    await pane.openFiles([{ name: 'plate.tif' }]);
    assert.deepEqual(uploaded, ['plate.tif']);
    assert.equal(app.plate.path, 'D:/plates/plate.tif');
  } finally {
    restore();
  }
});

test('a USD file dropped outside usd mode says it was uploaded', async () => {
  const restore = answer({ available: true, upload: async (file) => ({ path: `D:/plates/${file.name}` }) });
  try {
    const { shown, pane } = section('luminance');
    await pane.openFiles([{ name: 'stage.usda' }]);
    assert.deepEqual(shown.at(-1), ['Uploaded stage.usda', false]);
  } finally {
    restore();
  }
});

test('a stage opens over the loaded plate and leaves it loaded and shown', async () => {
  const restore = answer({
    available: true,
    sequence: async () => ({ count: 1 }),
    exrInfo: async (path) => ({ path, width: 4, height: 2, channels: ['R', 'G', 'B'], metadata: {} }),
    exrPreview: async () => { throw new Error('no preview here'); },
    usdInventory: async () => ({ ...STAGE, frameRange: { start: 1, end: 240, timeCodesPerSecond: 24 } }),
    usdEmitters: async (path, rig, camera, { time }) => ({ emitters: [{ lightPath: '/key', time }], lights: 1, skipped: [] }),
  });
  try {
    const { app, pane, staged, started, field, button } = section('luminance+usd');
    const path = field('src.input.path');
    path.value = 'plate.exr';
    fire(path, 'keydown', { key: 'Enter' });
    await settle();
    field('sources.usd.path').value = 'stage.usda';
    fire(button('src.input.usdExtract'), 'click');
    await settle();
    // The plate stays, the stage's time range starts no sequence of its own, and the stage is read at sources.usd.frame (null: the stage's start).
    assert.equal(app.plate.path, 'plate.exr');
    assert.deepEqual(started, []);
    assert.equal(pane.stage.path, 'stage.usda');
    assert.deepEqual(staged.at(-1), [{ lightPath: '/key', time: 1 }]);
    assert.equal(pane.fileLabel.textContent, 'plate.exr, stage.usda');
    // Clear closes both.
    pane.clearPlate();
    assert.equal(app.plate, null);
    assert.equal(pane.stage, null);
    assert.equal(pane.fileLabel.textContent, 'no plate');
  } finally {
    restore();
  }
});

test('a stage opened over a plate sequence keeps the sequence, which reads the stage per frame', async () => {
  const restore = answer({
    available: true,
    usdInventory: async () => ({ ...STAGE, frameRange: { start: 1, end: 240, timeCodesPerSecond: 24 } }),
    usdEmitters: async () => ({ emitters: [{ lightPath: '/key' }], lights: 1, skipped: [] }),
  });
  try {
    const { app, pane, started, extracts, field, button } = section('usd');
    app.sequence = { kind: 'exr', name: 'night.%04d.exr', pattern: 'night.%04d.exr', frames: [1, 2, 3] };
    field('sources.usd.path').value = 'stage.usda';
    fire(button('src.input.usdExtract'), 'click');
    await settle();
    assert.equal(app.sequence.kind, 'exr');
    assert.deepEqual(started, []);
    assert.equal(pane.stage.path, 'stage.usda');
    assert.deepEqual(extracts.at(-1), 'exr');
    assert.equal(pane.fileLabel.textContent, 'night.%04d.exr, stage.usda');
  } finally {
    restore();
  }
});

test('with no plate a stage with a time range opens as its own sequence, as before', async () => {
  const restore = answer({
    available: true,
    usdInventory: async () => ({ ...STAGE, frameRange: { start: 1, end: 3, timeCodesPerSecond: 24 } }),
    usdEmitters: async () => ({ emitters: [], lights: 0, skipped: [] }),
  });
  try {
    const { pane, started, field, button } = section('usd');
    field('sources.usd.path').value = 'stage.usda';
    fire(button('src.input.usdExtract'), 'click');
    await settle();
    assert.deepEqual(started, ['usd']);
    assert.equal(pane.stage.path, 'stage.usda');
  } finally {
    restore();
  }
});

test('a scene with a plate sequence and a stage reopens both', async () => {
  const restore = answer({
    available: true,
    sequence: async () => ({ count: 3, pattern: 'night.%04d.exr', frames: [1, 2, 3], first: 1 }),
    exrInfo: async (path) => ({ path, width: 4, height: 2, channels: ['R', 'G', 'B'], metadata: {} }),
    usdInventory: async () => ({ ...STAGE, frameRange: { start: 1, end: 240, timeCodesPerSecond: 24 } }),
    usdEmitters: async () => ({ emitters: [{ lightPath: '/key' }], lights: 1, skipped: [] }),
  });
  try {
    const { app, pane, started } = section('usd');
    app.setDepth = () => {};
    app.edit((d) => { d.sources.usd.path = 'stage.usda'; });
    await pane.openSceneInputs({ sequence: { pattern: 'night.%04d.exr', first: 1, last: 3 } });
    assert.deepEqual(started, ['exr']);
    assert.equal(app.sequence.kind, 'exr');
    assert.equal(pane.stage.path, 'stage.usda');
    assert.deepEqual(pane.sceneInputs().sequence.pattern, 'night.%04d.exr');
  } finally {
    restore();
  }
});

test('the Sources choice lists the host labels for its modes', () => {
  const { pane } = section('luminance');
  const options = [...pane.modeSel.querySelectorAll('option')].map((o) => [o.value, o.textContent]);
  assert.deepEqual(options, [['luminance', 'Plate'], ['position', 'Position'], ['usd', '3D'], ['luminance+usd', 'Plate + 3D']]);
});

test('the Occlusion switch and the Ignore field set sources.usd and read the stage again with them, in 3D and in Plate + 3D', async () => {
  const { usdEmittersBody } = await import('../host/web/io/sidecar.js');
  const bodies = [];
  const restore = answer({
    available: true,
    usdInventory: async () => STAGE,
    usdEmitters: async (path, rig, camera, options) => { bodies.push(usdEmittersBody(path, rig, camera, options)); return { emitters: [{ lightPath: '/key' }], lights: 1, skipped: [] }; },
  });
  try {
    for (const mode of ['usd', 'luminance+usd']) {
      bodies.length = 0;
      const { app, pane, field, button } = section(mode);
      const on = field('sources.usd.occlusion');
      const ignore = field('sources.usd.occlusionIgnore');
      assert.equal(on.getAttribute('aria-label'), 'Occlusion');
      assert.equal(ignore.getAttribute('aria-label'), 'Ignore');
      assert.equal(on.checked, true);
      assert.equal(ignore.value, '');
      field('sources.usd.path').value = 'stage.usda';
      fire(button('src.input.usdExtract'), 'click');
      await settle();
      assert.equal(bodies.at(-1).occlusion, true);
      on.checked = false;
      fire(on, 'change');
      await settle();
      assert.equal(app.doc.sources.usd.occlusion, false);
      assert.deepEqual([bodies.at(-1).occlusion, bodies.at(-1).occlusionIgnore], [false, '']);
      ignore.value = ' */glass*, /geo/wall ';
      fire(ignore, 'change');
      await settle();
      assert.equal(app.doc.sources.usd.occlusionIgnore, '*/glass*, /geo/wall');
      assert.deepEqual([bodies.at(-1).occlusion, bodies.at(-1).occlusionIgnore], [false, '*/glass*, /geo/wall']);
      // An undo puts the document back; the row follows it.
      app.doc.sources.usd.occlusion = true;
      app.doc.sources.usd.occlusionIgnore = '';
      pane.syncOcclusion();
      assert.equal(on.checked, true);
      assert.equal(ignore.value, '');
    }
  } finally {
    restore();
  }
});

test('the lens note states the fitted sensor for Fit to camera and warns for Physical, for a constant and an animated focal length', async () => {
  const { lensNote } = await import('../host/web/panes/sourcesInput.js');
  const { cameraLensReport } = await import('../core/usdcamera.js');
  const constant = [{ time: null, focalLengthMm: 24 }];
  const report = cameraLensReport(constant, 24.5, 10);
  assert.equal(report.verdict, 'mismatch');
  const fitted = cameraLensReport(constant, 24, 10);
  assert.deepEqual(lensNote(report, { efl: 24.5, fit: 'camera', fitted, firstMm: 24 }), { text: 'Camera 24 mm, lens 24.5 mm: sensor width fitted to the camera.', warn: false });
  const physical = lensNote(report, { efl: 24.5, fit: 'physical', fitted, firstMm: 24 });
  assert.equal(physical.warn, true);
  assert.match(physical.text, /differs from the lens efl 24.5 mm by 2 percent; ghosts and the plate will not line up/);
  const animated = [{ time: 1, focalLengthMm: 24 }, { time: 2, focalLengthMm: 24.1 }, { time: 3, focalLengthMm: 30 }, { time: 4, focalLengthMm: 35 }];
  const zoom = cameraLensReport(animated, 24.5, 10);
  assert.equal(zoom.verdict, 'animated');
  const toCamera = lensNote(zoom, { efl: 24.5, fit: 'camera', fitted: cameraLensReport(animated, 24, 10), firstMm: 24 });
  assert.deepEqual(toCamera, { text: "Camera focal length animates 24 to 35 mm; the sensor width is fitted to the first sample's 24 mm, so 2 samples will not line up with the CG plate.", warn: true });
  const toLens = lensNote(zoom, { efl: 24.5, fit: 'physical', fitted: cameraLensReport(animated, 24, 10), firstMm: 24 });
  assert.equal(toLens.warn, true);
  assert.match(toLens.text, /the lens is a 24.5 mm prime, so 3 samples will not line up/);
  // Without a focal length on the first sample the sensor is the physical one, so the note is that of Physical.
  assert.deepEqual(lensNote(report, { efl: 24.5, fit: 'camera', fitted: null, firstMm: 0 }), lensNote(report, { efl: 24.5, fit: 'physical' }));
});

test('the lens note follows the Lens fit dropdown', async () => {
  const { choose } = await import('./fakedom.js');
  const restore = answer({
    available: true,
    usdInventory: async () => ({ ...STAGE, cameras: [{ path: '/cam', animated: false, samples: [{ time: null, focalLengthMm: 24, horizontalApertureMm: 36, verticalApertureMm: 24 }] }] }),
    usdEmitters: async () => ({ emitters: [], lights: 0, skipped: [] }),
  });
  try {
    const { app, pane, field, button } = section('usd');
    field('sources.usd.path').value = 'stage.usda';
    fire(button('src.input.usdExtract'), 'click');
    await settle();
    const note = pane.inputGroup.el.querySelectorAll('div').find((el) => /^Camera /.test(el.textContent));
    assert.equal(app.rig.camera.fit, 'camera');
    assert.match(note.textContent, /^Camera 24 mm, lens [\d.]+ mm: sensor width fitted to the camera\.$/);
    assert.equal(note.classList.contains('warn'), false);
    choose(pane.usdFitSel, 'physical');
    assert.equal(app.rig.camera.fit, 'physical');
    assert.match(note.textContent, /ghosts and the plate will not line up/);
    assert.equal(note.classList.contains('warn'), true);
    // An undo of the fit, which the pane hears as a rig change, brings the plain note back.
    app.doc.camera.fit = 'camera';
    app.derive();
    pane.refreshLensNote();
    assert.equal(note.classList.contains('warn'), false);
  } finally {
    restore();
  }
});
