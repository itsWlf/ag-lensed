// One switch per effect in the app: the quick panel's Mix rows (host/web/panes/quickbar.js, panes/layers.js) and the rig panel's section switches (panes/rigPanel.js) show and set the same rig state, on the stand in DOM (tests/fakedom.js).
// Also: a scene whose layer rows disagree with the rig opens with the rig's switches, and Render to file reads the Mix gains (host/web/export/jobs.js mixRig and mixDoc).

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fakeDomTest as test, fire } from './fakedom.js';
import { buildPage, docOf, groupEl } from './paneharness.js';
import { normalizeRig } from '../core/rig.js';
import { defaultScene, normalizeScene, validateScene } from '../core/scene.js';
import { rowOn, switchRow } from '../core/switches.js';
import { switchesOff } from '../host/web/switches.js';

const { mixRig, mixDoc } = await import('../host/web/export/jobs.js');
const { layerKey } = await import('../host/web/panes/layers.js');

// A number key pressed with the viewport focused, as layerKey reads it.
const numberKey = (n) => ({ key: String(n), target: {}, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; } });

const LENS = JSON.parse(readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8'));

// The checkbox of a Mix row, by row key.
function rowCheck(page, key) {
  const el = page.quick.el.querySelector(`input[type="checkbox"][data-doc="quick.layer.${key}"]`);
  assert.ok(el, `Mix row ${key}`);
  return el;
}

// The section switch of a rig panel group, by group key.
function headerCheck(key) {
  const el = groupEl(key)?.querySelector('input.gswitch');
  assert.ok(el, `rig panel switch of ${key}`);
  return el;
}

// Clicks a checkbox as a user does: the browser flips it, then sends click and change.
function toggle(el, init = {}) {
  el.checked = !el.checked;
  fire(el, 'click', init);
  fire(el, 'change');
}

test('a Mix row checkbox and its rig panel section switch set the same rig switch, each as one undoable edit', () => {
  const page = buildPage(docOf(LENS));
  const { app } = page;
  assert.equal(app.doc.starburst.enabled, true);
  assert.equal(rowCheck(page, 'starburst').checked, true);
  assert.equal(headerCheck('starburst').checked, true);
  const edits = app.edits;
  toggle(rowCheck(page, 'starburst'));
  assert.equal(app.doc.starburst.enabled, false);
  assert.equal(app.edits, edits + 1);
  assert.equal(headerCheck('starburst').checked, false);
  assert.equal(rowCheck(page, 'starburst').checked, false);
  toggle(headerCheck('starburst'));
  assert.equal(app.doc.starburst.enabled, true);
  assert.equal(app.edits, edits + 2);
  assert.equal(rowCheck(page, 'starburst').checked, true);
  // A group header over several rows: sensor artifacts (bloom, halation, sensor dust).
  toggle(rowCheck(page, 'halation'));
  assert.equal(app.doc.sensor.halation.enabled, true);
  assert.equal(headerCheck('sensorArtifacts').checked, true);
  toggle(headerCheck('sensorArtifacts'));
  for (const k of ['bloom', 'halation', 'dust']) assert.equal(rowCheck(page, k).checked, false, k);
  toggle(headerCheck('sensorArtifacts'));
  assert.equal(app.doc.sensor.bloom.enabled, true);
  assert.equal(app.doc.sensor.halation.enabled, true);
  assert.equal(app.doc.sensor.dust.enabled, false);
});

test('the Mix rows that could only switch off switch their sections on with what core/switches.js writes', () => {
  const page = buildPage(switchesOff(docOf(LENS)));
  const { app } = page;
  for (const key of ['contamination', 'edgeScatter', 'noise', 'grain', 'sensorResponse', 'depthOfField']) {
    const check = rowCheck(page, key);
    assert.equal(check.checked, false, key);
    assert.equal(check.disabled, false, key);
    assert.doesNotMatch(check.title, /previews|in its section first/, key);
    toggle(check);
    assert.equal(rowOn(app.rig, key), true, key);
    assert.equal(check.checked, true, key);
    const expected = switchRow(switchesOff(docOf(LENS)), key, true);
    for (const path of { contamination: ['contamination.enabled'], edgeScatter: ['lens.edgeFinish'], depthOfField: ['depthOfField.fill', 'depthOfField.compensateVignetting'], sensorResponse: ['sensor.olpf.enabled', 'sensor.mosaic.enabled', 'sensor.highlights.enabled'] }[key] || []) {
      const get = (o) => path.split('.').reduce((x, k) => x?.[k], o);
      assert.deepEqual(get(app.doc), get(expected), `${key} ${path}`);
    }
  }
  assert.equal(headerCheck('contamination').checked, true);
  assert.equal(headerCheck('edgeScatter').checked, true);
  assert.equal(headerCheck('depthOfField').checked, true);
  assert.equal(headerCheck('sensorResponse').checked, true);
});

test('the primary and hood checkboxes of the rig panel are their rows\' switches', () => {
  const page = buildPage(docOf(LENS));
  const { app } = page;
  const primary = groupEl('render').querySelector('input[data-doc="render.primary"]');
  toggle(primary);
  assert.equal(app.doc.render.primary, false);
  assert.equal(rowCheck(page, 'primary').checked, false);
  toggle(rowCheck(page, 'primary'));
  assert.equal(primary.checked, true);
  const hood = groupEl('barrel').querySelector('input[data-doc="lens.hood.enabled"]');
  assert.equal(hood.checked, false);
  toggle(hood);
  assert.equal(app.doc.lens.hood.enabled, true);
  assert.equal(rowOn(app.rig, 'hood'), true);
});

test('the Mix switch switches every row\'s section off and back on to the ones that were on', () => {
  const page = buildPage(docOf(LENS));
  const { app } = page;
  const on = () => page.layers.rows.filter((d) => page.layers.on(d.key)).map((d) => d.key);
  const before = on();
  assert.ok(before.includes('starburst') && before.includes('plate'));
  const master = page.quick.el.querySelector('input[data-doc="quick.layers.switch"]');
  assert.equal(master.checked, true);
  const edits = app.edits;
  toggle(master);
  assert.deepEqual(on(), []);
  assert.equal(app.doc.starburst.enabled, false);
  assert.equal(app.edits, edits + 1, 'the sections switch off in one edit');
  assert.equal(master.checked, false);
  toggle(master);
  assert.deepEqual(on(), before);
  assert.equal(master.checked, true);
});

test('number keys switch a row\'s section, and the plate row keeps its own view switch', () => {
  const page = buildPage(docOf(LENS));
  const { app, layers } = page;
  const index = layers.rows.findIndex((d) => d.key === 'primary');
  assert.ok(index >= 0 && index < 9);
  assert.equal(layerKey(numberKey(index + 1), layers), true);
  assert.equal(app.doc.render.primary, false);
  const edits = app.edits;
  assert.equal(layerKey(numberKey(1), layers), true);
  assert.equal(layers.rows[0].key, 'plate');
  assert.equal(layers.on('plate'), false);
  assert.equal(app.edits, edits, 'the plate row is no rig edit');
  assert.equal(layers.renderGains().plate.on, false);
});

test('a scene whose layer rows disagree with the rig opens with the rig\'s switches, and with no warning', () => {
  const page = buildPage(docOf(LENS));
  const { app, layers } = page;
  assert.equal(app.rig.starburst.enabled, true);
  assert.equal(app.rig.sensor.halation.enabled, false);
  const view = { rows: { starburst: { visible: false, solo: false, gain: 1 }, halation: { visible: true, solo: false, gain: 0 }, plate: { visible: false, solo: false, gain: 0 } } };
  const scene = { ...defaultScene(), rig: app.doc, view: { exposure: 0, layers: view } };
  assert.deepEqual(validateScene(normalizeScene(scene)).warnings, []);
  localStorage.setItem('lensed.layers', JSON.stringify(view));
  app.reloadViewLayers();
  assert.equal(layers.on('starburst'), true);
  assert.equal(layers.on('halation'), false);
  assert.equal(layers.on('plate'), false, 'the plate row keeps the scene\'s view switch');
  assert.equal(layers.get('starburst').gain, 1, 'the gain is read');
  assert.equal(rowCheck(page, 'starburst').checked, true);
  assert.equal(rowCheck(page, 'halation').checked, false);
  const shown = normalizeRig(layers.applyToRig(app.rig));
  assert.equal(shown.starburst.enabled, true);
  assert.equal(shown.sensor.halation.enabled, false);
  // The scene a save writes carries each effect row's section switch as its visible flag.
  const saved = layers.sceneState();
  assert.equal(saved.rows.starburst.visible, true);
  assert.equal(saved.rows.halation.visible, false);
  assert.equal(saved.rows.plate.visible, false);
});

test('the viewport rig equals the rig with the gains folded in while nothing is soloed, and a solo hides the other rows', () => {
  const page = buildPage(docOf(LENS));
  const { app, layers } = page;
  const shown = layers.applyToRig(app.rig);
  for (const k of ['starburst', 'glare', 'contamination', 'edgeScatter', 'noise', 'grain', 'lensBlur', 'depthOfField', 'sensorResponse', 'ghosts', 'primary', 'bloom', 'halation', 'dust']) {
    assert.equal(rowOn(normalizeRig(shown), k), rowOn(app.rig, k), k);
  }
  layers.setSolo('glare', true);
  const solo = normalizeRig(layers.applyToRig(app.rig));
  assert.equal(solo.glare.enabled, true);
  assert.equal(solo.starburst.enabled, false);
  assert.equal(solo.render.primary, false);
  assert.equal(app.doc.starburst.enabled, true, 'a solo is no rig edit');
});

test('Render to file reads the Mix gains, without the solo or the plate row, and an amount of 0 keeps a layer computed', () => {
  const page = buildPage(docOf(LENS));
  const { app, layers } = page;
  app.layers = layers;
  const plain = mixRig(app);
  assert.deepEqual(plain, app.rig, 'gains of 1 leave the rig as it is');
  assert.deepEqual(mixDoc(app), app.doc);
  layers.setGain('starburst', 1);
  layers.setGain('glare', -2);
  layers.setGain('ghosts', 3);
  layers.setSolo('glare', true);
  layers.setVisible('plate', false);
  const rig = mixRig(app);
  assert.equal(rig.starburst.gain, app.rig.starburst.gain * 2);
  assert.equal(rig.glare.gain, app.rig.glare.gain / 4);
  assert.equal(rig.starburst.enabled, true, 'a solo does not reach the render');
  assert.equal(rig.render.primary, app.rig.render.primary);
  const ghost = app.ghosts.find((g) => g.enabled);
  assert.equal(rig.ghosts.overrides[ghost.id].gain, ghost.gain * 8);
  const doc = mixDoc(app);
  assert.equal(doc.starburst.gain, app.doc.starburst.gain * 2);
  assert.equal(doc.ghosts.overrides[ghost.id].gain, ghost.gain * 8);
  assert.equal(app.doc.starburst.gain, app.rig.starburst.gain, 'the document keeps its own gain');
  // An amount of 0 keeps the section on, so the layer is computed and black in the composite.
  layers.setGain('glare', -Infinity);
  const zero = mixRig(app);
  assert.equal(zero.glare.enabled, true);
  assert.equal(zero.glare.gain, 0);
});
