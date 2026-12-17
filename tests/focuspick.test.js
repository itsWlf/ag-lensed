// The focus picker (core/focuspick.js, host/web/panes/focusPick.js): the frame to plate mapping under pan and zoom, the depth to focus distance conversion, the depth source order, and the armed and cancel states on the stand in DOM (tests/fakedom.js).

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fakeDomTest, fire } from './fakedom.js';
import { buildPage, docOf } from './paneharness.js';
import { normalizeRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { FOCUS_INFINITY_MM, focusDepth, focusForDepth, frameToPlate, pickedFocus, plateCamera } from '../core/focuspick.js';

const { stageToFrame, colorLayer, plateDepthChannel, depthSourceOf, createFocusPicker, ARMED_TEXT, NO_DEPTH_TIP, NO_DEPTH_STATUS, FOCUS_PICK_DOC } = await import('../host/web/panes/focusPick.js');

const lens = (name) => docOf(JSON.parse(readFileSync(new URL(`../lenses/${name}`, import.meta.url), 'utf8')));

test('a pointer maps to the frame pixel under it through the pan, the zoom, and the desqueeze stretch', () => {
  const rect = { left: 100, top: 50 };
  // At scale 1 with no pan, the stage's corner is pixel (0, 0).
  assert.deepEqual(stageToFrame(100, 50, rect, { scale: 1, tx: 0, ty: 0 }), { col: 0, row: 0 });
  // Panned by (30, 20) and zoomed 2x, a pointer 230 px right and 120 px down of the stage corner lies over pixel (100, 50).
  assert.deepEqual(stageToFrame(330, 170, rect, { scale: 2, tx: 30, ty: 20 }), { col: 100, row: 50 });
  // A 2x desqueeze stretch halves the column only.
  assert.deepEqual(stageToFrame(330, 170, rect, { scale: 2, tx: 30, ty: 20 }, 2), { col: 50, row: 50 });
  // Zoomed out to a quarter, a pointer covers four pixels per screen pixel.
  assert.deepEqual(stageToFrame(110, 60, rect, { scale: 0.25, tx: 0, ty: 0 }), { col: 40, row: 40 });
});

test('a frame point maps to the plate point of the same direction, with overscan and the plate focal length', () => {
  // A plate that is the frame: the fractions of the frame.
  assert.deepEqual(frameToPlate(480, 270, 1920, 1080), { u: 0.25, v: 0.25 });
  assert.deepEqual(frameToPlate(960, 540, 1920, 1080, { overscan: 0.25 }), { u: 0.5, v: 0.5 });
  // With overscan 0.25 the frame's corner lies a third of the way in from the plate's corner (0.25 of 1.5).
  const corner = frameToPlate(0, 0, 1920, 1080, { overscan: 0.25 });
  assert.ok(Math.abs(corner.u - 1 / 6) < 1e-12 && Math.abs(corner.v - 1 / 6) < 1e-12);
  // A plate focal length twice the lens's efl spreads the frame over twice as much of the plate.
  const wide = frameToPlate(480, 270, 1920, 1080, { scale: 2 });
  assert.deepEqual(wide, { u: 0, v: 0 });
  // A scale per axis spreads each axis by its own.
  assert.deepEqual(frameToPlate(480, 270, 1920, 1080, { scale: [2, 1] }), { u: 0, v: 0.25 });
  assert.deepEqual(frameToPlate(480, 270, 1920, 1080, { scale: [1, 2] }), { u: 0.25, v: 0 });
});

test('the plate camera of an anamorphic lens takes the horizontal efl, and both axes scale alike', () => {
  const doc = docOf(JSON.parse(readFileSync(new URL('../lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json', import.meta.url), 'utf8')));
  const camera = plateCamera(doc);
  const far = structuredClone(doc);
  far.sensor.focusDistanceMm = FOCUS_INFINITY_MM;
  const p = paraxialTrace(normalizeRig(far).lens, 550);
  assert.ok(Math.abs(camera.eflMm - Math.abs(p.eflX)) < 1e-9, `efl ${camera.eflMm} against eflX ${p.eflX}`);
  assert.ok(Math.abs(p.eflY) > 1.9 * camera.eflMm, `eflY ${p.eflY}`);
  assert.equal(camera.plateFocalMm, camera.eflMm);
  // The plate's vertical focal length is the horizontal one times the squeeze at the d line, the frame's eflY at 550 nm, so the two scales agree to the squeeze's change with wavelength.
  assert.equal(camera.scale[0], 1);
  assert.ok(Math.abs(camera.scale[1] - 1) < 1e-3, `scale down ${camera.scale[1]}`);
  const set = structuredClone(doc);
  set.depthOfField = { ...set.depthOfField, plateFocalMm: 2 * camera.eflMm };
  const s = plateCamera(set).scale;
  assert.ok(Math.abs(s[0] - 2) < 1e-12 && Math.abs(s[1] - 2) < 2e-3, `scale ${s}`);
});

test('the plate camera follows dof_shot: the entrance pupil at infinity, kept in front of the sensor', () => {
  const doc = lens('dgauss.50mm.json');
  const camera = plateCamera(doc);
  assert.ok(Math.abs(camera.eflMm - 50) < 2, `efl ${camera.eflMm}`);
  assert.equal(camera.plateFocalMm, camera.eflMm);
  const set = structuredClone(doc);
  set.depthOfField = { ...set.depthOfField, plateFocalMm: 85 };
  assert.equal(plateCamera(set).plateFocalMm, 85);
  // Focused at infinity, the plate camera center is the entrance pupil, so the plane in focus lies that far beyond the focus distance.
  const far = structuredClone(doc);
  far.sensor.focusDistanceMm = FOCUS_INFINITY_MM;
  const r = normalizeRig(far);
  const pupil = paraxialTrace(r.lens, 550).entrancePupilZ;
  assert.ok(Math.abs(focusDepth(far, camera) - (FOCUS_INFINITY_MM + pupil)) < 1e-3, `pupil at ${pupil} mm`);
  assert.ok(camera.anchorMm > 0, 'the plate camera center lies in front of the sensor');
});

test('a picked depth converts to the focus distance whose plane in focus lies at that depth', () => {
  for (const name of ['dgauss.50mm.json', 'zoom-nikkor-1981.80mm.json']) {
    const doc = lens(name);
    const camera = plateCamera(doc);
    for (const depth of [800, 2000, 4000, 40000]) {
      const focus = focusForDepth(doc, depth, camera);
      const posed = structuredClone(doc);
      posed.sensor.focusDistanceMm = focus;
      const back = focusDepth(posed, camera);
      assert.ok(Math.abs(back - depth) < 1e-6 * depth, `${name} at ${depth} mm: focus ${focus}, plane at ${back}`);
      // The focus distance runs from the first vertex, which lies behind the plate camera center for these lenses.
      assert.ok(focus !== depth, `${name}: the distances differ`);
    }
  }
});

test('a depth at infinity, past the limit, or missing sets the focus to infinity', () => {
  const doc = lens('dgauss.50mm.json');
  for (const depth of [null, Infinity, NaN, 0, -5, FOCUS_INFINITY_MM, 1e13]) {
    assert.deepEqual(pickedFocus(doc, depth), { focusMm: FOCUS_INFINITY_MM, infinity: true }, String(depth));
  }
  const near = pickedFocus(doc, 1500);
  assert.equal(near.infinity, false);
  assert.ok(near.focusMm > 1400 && near.focusMm < 1600);
});

test('a focus the lens cannot reach is an error', () => {
  const doc = lens('zoom-nikkor-1981.80mm.json');
  assert.throws(() => focusForDepth(doc, 30));
});

test('the plate depth channel is looked up as the readers look it up', () => {
  assert.equal(colorLayer(['beauty.R', 'beauty.G', 'beauty.B']), 'beauty');
  assert.equal(colorLayer(['rgba/R', 'rgba/G', 'rgba/B']), 'rgba');
  assert.equal(colorLayer(['R', 'G', 'B']), null);
  assert.equal(plateDepthChannel(['R', 'G', 'B', 'A', 'Z'], null), 'Z');
  assert.equal(plateDepthChannel(['beauty.R', 'beauty.Z', 'Z'], 'beauty'), 'beauty.Z');
  assert.equal(plateDepthChannel(['rgba/R', 'depth/depth.Z'], 'rgba'), 'depth.Z');
  assert.equal(plateDepthChannel(['R', 'G', 'B', 'depth'], null), 'depth');
  assert.equal(plateDepthChannel(['R', 'G', 'B'], null), null);
  assert.equal(plateDepthChannel(['R', 'G', 'B', 'zdepth'], null, 'zdepth'), 'zdepth');
  assert.equal(plateDepthChannel(['R', 'G', 'B', 'Z'], null, 'zdepth'), null);
});

test('the depth source is the layers, else the plate depth channel, else a position pass with a camera', () => {
  const depth = { layers: [{ path: 'near.exr' }], depthUnit: 'm', depthInverse: false };
  const plate = { path: 'shot.exr', info: { channels: ['R', 'G', 'B', 'Z', 'P.X', 'P.Y', 'P.Z'] }, color: ['R', 'G', 'B'], position: ['P.X', 'P.Y', 'P.Z'] };
  const camera = Array.from({ length: 16 }, (_, i) => (i % 5 === 0 ? 1 : 0));
  assert.deepEqual(depthSourceOf({ depth, plate, camera }), { kind: 'layers', body: { kind: 'layers', depth } });
  const fromPlate = depthSourceOf({ depth: null, plate, reading: { depthUnit: 'cm', depthInverse: true }, camera });
  assert.deepEqual(fromPlate, { kind: 'plate', body: { kind: 'plate', path: 'shot.exr', layer: null, depthChannel: null, depthUnit: 'cm', depthInverse: true } });
  const noZ = { ...plate, info: { channels: ['R', 'G', 'B', 'P.X', 'P.Y', 'P.Z'] } };
  assert.equal(depthSourceOf({ depth: null, plate: noZ, camera, sceneUnitToMm: 1000 }).body.sceneUnitToMm, 1000);
  assert.equal(depthSourceOf({ depth: null, plate: noZ, camera }).kind, 'position');
  assert.equal(depthSourceOf({ depth: null, plate: noZ, camera: null }), null);
  assert.equal(depthSourceOf({ depth: { layers: [] }, plate: null }), null);
});

// The page of the pane tests with a picker whose depth requests a stub answers.
function pickerPage({ answer = { covered: true, depthMm: 2000 }, source = { kind: 'plate', body: { kind: 'plate', path: 'shot.exr' } } } = {}) {
  const page = buildPage();
  const { app } = page;
  const messages = [];
  app.status = (message, isError = false, step = null) => messages.push({ message, isError, step });
  app.sequence = null;
  app.frame = null;
  let current = source;
  app.depthSource = () => current;
  const requests = [];
  const keys = document.createElement('div');
  const picker = createFocusPicker(app, { sample: async (body) => { requests.push(body); return typeof answer === 'function' ? answer(body) : answer; }, keys });
  app.focusPicker = picker;
  const button = picker.button();
  document.body.append(button);
  const setSource = (s) => { current = s; picker.refresh(); };
  return { page, app, picker, button, messages, requests, keys, setSource };
}

const center = (app) => ({ col: app.rig.sensor.cols / 2, row: app.rig.sensor.rows / 2 });

fakeDomTest('a click on the button arms the picker, and a second click or Escape cancels it', () => {
  const { picker, button, messages, keys } = pickerPage();
  // A button element in the tab order, which Enter clicks as the quick panel's other buttons.
  assert.equal(button.tagName.toLowerCase(), 'button');
  assert.equal(button.getAttribute('tabindex'), null);
  assert.equal(button.dataset.doc, FOCUS_PICK_DOC);
  assert.equal(button.disabled, false);
  assert.ok(!button.classList.contains('no-source'));
  fire(button, 'click');
  assert.equal(picker.armed, true);
  assert.ok(button.classList.contains('on'));
  assert.equal(button.getAttribute('aria-pressed'), 'true');
  assert.equal(messages.at(-1).message, ARMED_TEXT);
  fire(button, 'click');
  assert.equal(picker.armed, false);
  assert.ok(!button.classList.contains('on'));
  fire(button, 'click');
  fire(keys, 'keydown', { key: 'Escape' });
  assert.equal(picker.armed, false);
  // Escape does nothing while the picker is not armed.
  const shown = messages.length;
  fire(keys, 'keydown', { key: 'Escape' });
  assert.equal(messages.length, shown);
});

fakeDomTest('without a depth source the button is dimmed, and a click says in the status line what it needs', () => {
  const { picker, button, setSource, messages } = pickerPage({ source: null });
  assert.equal(button.disabled, false);
  assert.ok(button.classList.contains('no-source'));
  assert.equal(button.getAttribute('aria-disabled'), 'true');
  assert.equal(button.title, NO_DEPTH_TIP);
  fire(button, 'click');
  assert.equal(picker.armed, false);
  assert.equal(messages.at(-1).message, NO_DEPTH_STATUS);
  picker.arm();
  assert.equal(picker.armed, false);
  setSource({ kind: 'plate', body: { kind: 'plate', path: 'shot.exr' } });
  assert.ok(!button.classList.contains('no-source'));
  assert.equal(button.getAttribute('aria-disabled'), 'false');
  picker.arm();
  // A source that goes away disarms the picker.
  setSource(null);
  assert.equal(picker.armed, false);
});

fakeDomTest('a pick sets the focus distance as one undo step and disarms; Shift keeps it armed', async () => {
  const { app, picker, requests, messages } = pickerPage();
  picker.arm();
  const edits = app.edits;
  const focus = await picker.pick(center(app));
  assert.equal(app.edits, edits + 1);
  assert.equal(app.doc.sensor.focusDistanceMm, focus);
  assert.ok(Math.abs(focusDepth(app.doc) - 2000) < 1e-6 * 2000, `plane in focus at ${focusDepth(app.doc)}`);
  assert.equal(picker.armed, false);
  assert.match(messages.at(-1).message, /^Focus at .* m from the first vertex, from a depth of 2 m \(plate\)\.$/);
  // The request names the plate point at the frame's center and no frame for a single plate.
  assert.deepEqual(requests.at(-1), { kind: 'plate', path: 'shot.exr', u: 0.5, v: 0.5, frame: null });
  picker.arm();
  await picker.pick(center(app), true);
  assert.equal(picker.armed, true);
  assert.equal(app.edits, edits + 2);
  // A disarmed picker does not pick.
  picker.cancel();
  assert.equal(await picker.pick(center(app)), null);
  assert.equal(app.edits, edits + 2);
});

fakeDomTest('a depth at infinity sets the focus to infinity, and an uncovered point or a point off the frame leaves it', async () => {
  let answer = { covered: true, depthMm: null };
  const { app, picker, messages } = pickerPage({ answer: () => answer });
  app.edit((d) => { d.sensor.focusDistanceMm = 3000; });
  picker.arm();
  assert.equal(await picker.pick(center(app)), FOCUS_INFINITY_MM);
  assert.equal(app.doc.sensor.focusDistanceMm, FOCUS_INFINITY_MM);
  app.edit((d) => { d.sensor.focusDistanceMm = 3000; });
  answer = { covered: false, depthMm: null };
  picker.arm();
  assert.equal(await picker.pick(center(app)), null);
  assert.equal(app.doc.sensor.focusDistanceMm, 3000);
  assert.equal(picker.armed, true);
  assert.match(messages.at(-1).message, /No depth layer covers/);
  assert.equal(await picker.pick({ col: -5, row: 10 }), null);
  assert.equal(messages.at(-1).message, 'Outside the frame.');
});

fakeDomTest('the depth layers are sampled through the plate overscan at the current frame', async () => {
  const depth = { layers: [{ path: 'near.%04d.exr' }], depthUnit: 'm' };
  const { app, picker, requests } = pickerPage({ source: { kind: 'layers', body: { kind: 'layers', depth } } });
  app.edit((d) => { d.depthOfField = { ...d.depthOfField, plateOverscan: 0.25 }; });
  app.frameNumber = () => 12;
  picker.arm();
  await picker.pick({ col: 0, row: 0 });
  const body = requests.at(-1);
  assert.equal(body.frame, 12);
  assert.ok(Math.abs(body.u - 1 / 6) < 1e-9 && Math.abs(body.v - 1 / 6) < 1e-9, `${body.u}, ${body.v}`);
});

fakeDomTest('moving over the viewport while armed shows the depth in meters', async () => {
  const { app, picker, messages } = pickerPage({ answer: { covered: true, depthMm: 4321 } });
  await picker.hover(center(app));
  assert.equal(messages.length, 0, 'nothing while not armed');
  picker.arm();
  await picker.hover(center(app));
  assert.equal(messages.at(-1).message, `Depth 4.32 m. ${ARMED_TEXT}`);
  assert.equal(messages.at(-1).step, 'focus');
});

fakeDomTest('the quick panel and the rig panel place a pick button beside their focus fields', () => {
  const page = buildPage(lens('dgauss.50mm.json'), { setup: (app) => { app.focusPicker = createFocusPicker(app, { sample: async () => ({ covered: true, depthMm: 1000 }), keys: null }); } });
  const quick = page.quick.el.querySelectorAll('button[data-doc="quick.focusPick"]');
  assert.equal(quick.length, 1);
  assert.ok(quick[0].parentNode.querySelector('input[data-doc="quick.focus"]'), 'beside the quick panel focus field');
  const rig = page.rigPane.querySelectorAll('button[data-doc="quick.focusPick"]');
  assert.equal(rig.length, 1);
  assert.ok(rig[0].parentNode.querySelector('[data-doc="sensor.focusDistanceMm"]'), 'beside the rig panel focus field');
  // No depth source: both are dimmed.
  assert.ok(quick[0].classList.contains('no-source') && rig[0].classList.contains('no-source'));
});

// The note of depth of field without depth layers (host/web/panes/sourcesDepth.js).
const { depthMissing, NO_DEPTH_NOTE } = await import('../host/web/panes/sourcesDepth.js');

test('depth of field reads as missing its depth while it is on with use depth and no layer is set', () => {
  const layers = { layers: [{ path: 'a.exr' }] };
  assert.equal(depthMissing({ depthOfField: { enabled: true, useDepth: true } }, null), true);
  assert.equal(depthMissing({ depthOfField: { enabled: true } }, { layers: [] }), true);
  assert.equal(depthMissing({ depthOfField: { enabled: true, useDepth: true } }, layers), false);
  assert.equal(depthMissing({ depthOfField: { enabled: true, useDepth: false } }, null), false);
  assert.equal(depthMissing({ depthOfField: { enabled: false, useDepth: true } }, null), false);
});

fakeDomTest('the quick panel row and the rig panel group say no depth while depth of field has no layer', () => {
  const page = buildPage(lens('dgauss.50mm.json'));
  const { app } = page;
  const quickNote = () => [...page.quick.el.querySelectorAll('.qp-layer')].find((r) => r.querySelector('[data-doc="quick.layer.depthOfField"]')).querySelector('.qp-nogain');
  const rigCount = () => page.rigPane.querySelector('.group[data-group-key="depthOfField"] > .ghead > .count');
  assert.equal(quickNote().textContent, 'on or off');
  app.edit((d) => { d.depthOfField = { ...d.depthOfField, enabled: true, useDepth: true }; });
  assert.equal(quickNote().textContent, NO_DEPTH_NOTE);
  assert.equal(rigCount().textContent, NO_DEPTH_NOTE);
  app.depth = { layers: [{ path: 'a.exr' }], depthUnit: 'm', depthInverse: false };
  app.notify('depth');
  assert.equal(quickNote().textContent, 'on or off');
  assert.equal(rigCount().textContent, '');
});

// The FG layer an EXR plate with a depth channel fills (host/web/panes/sourcesDepth.js).
const { autoFillSpec, depthAfterPlate, headerPlateFocal } = await import('../host/web/panes/sourcesDepth.js');

test('a plate with a depth channel offers one layer of its file, naming the channel the readers find under Custom', () => {
  const plate = { path: 'D:/shots/attic.exr', info: { channels: ['R', 'G', 'B', 'A', 'Z'] }, color: null };
  assert.deepEqual(autoFillSpec(plate), { layers: [{ path: 'D:/shots/attic.exr', layer: null, depthChannel: null }], depthUnit: 'm', depthInverse: false, depthFrom: 'auto' });
  assert.deepEqual(autoFillSpec(plate, { depthFrom: 'custom', depthInverse: true }), { layers: [{ path: 'D:/shots/attic.exr', layer: null, depthChannel: 'Z' }], depthUnit: 'm', depthInverse: true, depthFrom: 'custom' });
  // A layered file without bare color channels reads its first color layer and that layer's Z.
  const layered = { path: 'a.exr', info: { channels: ['beauty.R', 'beauty.G', 'beauty.B', 'beauty.Z', 'Z'] }, color: null };
  assert.deepEqual(autoFillSpec(layered, { depthUnit: 'cm', depthFrom: 'custom' }).layers[0], { path: 'a.exr', layer: 'beauty', depthChannel: 'beauty.Z' });
  assert.equal(autoFillSpec(layered, { depthUnit: 'cm' }).depthUnit, 'cm');
  // A sequence offers its frame pattern.
  assert.equal(autoFillSpec({ ...plate, path: 'D:/shots/attic.%04d.exr' }).layers[0].path, 'D:/shots/attic.%04d.exr');
  assert.equal(autoFillSpec({ ...plate, info: { channels: ['R', 'G', 'B'] } }), null);
  assert.equal(autoFillSpec(null), null);
});

test('the fill follows the plate: it fills empty layers, leaves the user\'s, and leaves with its plate while untouched', () => {
  const offer = { layers: [{ path: 'a.exr', layer: null, depthChannel: 'Z' }], depthUnit: 'm', depthInverse: false };
  const other = { layers: [{ path: 'b.exr', layer: null, depthChannel: 'Z' }], depthUnit: 'm', depthInverse: false };
  const user = { layers: [{ path: 'mine.exr', layer: null, depthChannel: null }], depthUnit: 'm', depthInverse: false };
  // Empty layers take the offer.
  const filled = depthAfterPlate({ depth: null, autoFilled: null, offer });
  assert.deepEqual(filled, { depth: offer, autoFilled: offer, change: 'filled' });
  // Layers the user set stay, and are never removed later.
  assert.deepEqual(depthAfterPlate({ depth: user, autoFilled: null, offer }), { depth: user, autoFilled: null, change: 'kept' });
  // A replaced plate replaces an untouched fill; a closed plate removes it.
  assert.deepEqual(depthAfterPlate({ depth: structuredClone(offer), autoFilled: offer, offer: other }), { depth: other, autoFilled: other, change: 'filled' });
  assert.deepEqual(depthAfterPlate({ depth: structuredClone(offer), autoFilled: offer, offer: null }), { depth: null, autoFilled: null, change: 'removed' });
  // A fill the user edited (another unit) is the user's: it stays.
  const edited = { ...offer, depthUnit: 'cm' };
  assert.deepEqual(depthAfterPlate({ depth: edited, autoFilled: offer, offer: null }), { depth: edited, autoFilled: null, change: 'kept' });
  // Nothing set and nothing offered changes nothing.
  assert.equal(depthAfterPlate({ depth: null, autoFilled: null, offer: null }).change, 'none');
});

test('the header focal length is offered for the rig sensor width and the plate overscan', () => {
  assert.equal(headerPlateFocal({ focalLengthMm: 50, horizontalApertureMm: 36 }, 36), 50);
  // A 24.89 mm wide camera at 35 mm on a 36 mm sensor has the field of a 50.6 mm lens.
  assert.ok(Math.abs(headerPlateFocal({ focalLengthMm: 35, horizontalApertureMm: 24.89 }, 36) - 35 * 36 / 24.89) < 1e-12);
  // With overscan the header's aperture spans the plate, the frame plus both margins.
  assert.ok(Math.abs(headerPlateFocal({ focalLengthMm: 50, horizontalApertureMm: 36 }, 36, 0.25) - 75) < 1e-12);
  assert.equal(headerPlateFocal({ focalLengthMm: 85 }, 36), 85);
  assert.equal(headerPlateFocal({ horizontalApertureMm: 36 }, 36), null);
  assert.equal(headerPlateFocal(null, 36), null);
});
