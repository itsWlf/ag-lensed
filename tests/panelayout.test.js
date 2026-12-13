// The layout of the rig panel and the quick panel on a stand in DOM (tests/fakedom.js): the rig panel's headings and groups, the fields that moved, the Flicker section of the sources pane, and the quick panel's sections and rows.

import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { fakeDomTest as test, installFakeDom, fire, choose } from './fakedom.js';
import { buildPage as build, docOf, makeApp, groupEl } from './paneharness.js';
import { defaultRig, normalizeRig } from '../core/rig.js';

const { RIG_SECTIONS } = await import('../host/web/panes/rigPanel.js');
const { FOCUS_LOG10_M, formatMeters } = await import('../host/web/panes/quickbar.js');
const { createFlickerGroup } = await import('../host/web/panes/sourcesFlicker.js');

const photo = new URL('../lenses/patents/photo/', import.meta.url);
const photoLenses = () => readdirSync(photo).filter((f) => f.endsWith('.json')).sort().map((f) => JSON.parse(readFileSync(new URL(f, photo), 'utf8')));

// The rig panel's group keys before the headings; Flicker moved to the sources pane.
const RIG_GROUP_KEYS = ['render', 'lens', 'imperfections', 'barrel', 'edgeScatter', 'iris', 'sensor', 'camera', 'ghosts', 'starburst', 'glare', 'contamination', 'sensorArtifacts', 'lensBlur', 'depthOfField', 'sensorResponse'];

// The headings of the rig panel with the group keys under each, as built.
function headings() {
  const read = [];
  for (const el of document.querySelector('#pane-rig > .body').children) {
    if (el.classList.contains('rig-heading')) read.push([el.textContent, []]);
    else if (el.matches('section.group')) read[read.length - 1][1].push(el.dataset.groupKey);
  }
  return read;
}

test('the rig panel shows every group once, under its heading, in the planned order', () => {
  build();
  const read = headings();
  assert.deepEqual(read, [
    ['Lens', ['lens', 'iris', 'barrel']],
    ['Condition', ['imperfections', 'edgeScatter', 'contamination']],
    ['Effects', ['ghosts', 'starburst', 'glare', 'lensBlur', 'depthOfField']],
    ['Camera and sensor', ['camera', 'sensor', 'sensorArtifacts', 'sensorResponse']],
    ['Render', ['render']],
  ]);
  assert.deepEqual(read, RIG_SECTIONS);
  assert.deepEqual(read.flatMap(([, keys]) => keys).sort(), [...RIG_GROUP_KEYS].sort());
  assert.equal(document.querySelectorAll('#pane-rig section.group').length, RIG_GROUP_KEYS.length);
  assert.equal(groupEl('flicker'), null);
});

test('the groups keep their switches and counts under the headings', () => {
  build();
  for (const key of ['barrel', 'edgeScatter', 'contamination', 'ghosts', 'starburst', 'glare', 'lensBlur', 'depthOfField', 'sensorArtifacts', 'sensorResponse']) {
    assert.ok(groupEl(key).querySelector('.ghead > input.gswitch'), key);
  }
  assert.notEqual(groupEl('lens').querySelector('.ghead > .count').textContent, '');
});

test('the Condition group keeps the key imperfections and names the table under Advanced Surface figure', () => {
  build();
  const g = groupEl('imperfections');
  assert.equal(g.querySelector('.ghead > span').textContent, 'Condition');
  const adv = g.querySelector('details.figure-list');
  assert.equal(adv.querySelector('summary').textContent, 'Advanced');
  assert.equal(adv.querySelector('.figure-title').textContent, 'Surface figure');
});

test('the zoom position sits in the Lens group, the focus distance in the Depth of field group, and the Sensor group keeps z', () => {
  build(docOf(photoLenses().find((d) => d.lens?.zoom)));
  const home = { 'lens.zoom.position': 'lens', 'animation.lens.zoom.position': 'lens', 'sensor.focusDistanceMm': 'depthOfField', 'animation.sensor.focusDistanceMm': 'depthOfField' };
  for (const [key, group] of Object.entries(home)) {
    assert.equal(groupEl(group).querySelectorAll(`[data-doc="${key}"]`).length, 1, `${key} in ${group}`);
    for (const other of ['lens', 'sensor', 'depthOfField'].filter((g) => g !== group)) assert.equal(groupEl(other).querySelector(`[data-doc="${key}"]`), null, `${key} not in ${other}`);
  }
  assert.ok(groupEl('sensor').querySelector('[data-doc="sensor.z"]'));
  assert.ok(groupEl('sensor').querySelector('[data-doc="rig.sensor.zAuto"]'));
});

test('the focus travel readout of a lens that focuses by its groups sits in the Lens group', () => {
  const lens = JSON.parse(readFileSync(new URL('../lenses/zoom-nikkor-1981.80mm.json', import.meta.url), 'utf8'));
  assert.ok(lens.lens.focus, 'the Zoom-Nikkor focuses by its groups');
  build(docOf(lens));
  const labels = (key) => groupEl(key).querySelectorAll('.props > label').map((l) => l.textContent);
  assert.ok(labels('lens').includes('focus travel'));
  assert.ok(!labels('sensor').includes('focus travel'));
});

test('the Flicker group of the sources pane edits rig.flicker', () => {
  installFakeDom();
  const app = makeApp(docOf(defaultRig()));
  const { group: g } = createFlickerGroup(app);
  document.body.append(g.el);
  assert.equal(g.el.dataset.groupKey, 'flicker');
  const sw = g.el.querySelector('input.gswitch');
  assert.equal(sw.dataset.doc, 'group.flicker.switch');
  const was = app.rig.flicker.enabled === true;
  sw.checked = !was;
  fire(sw, 'change');
  assert.equal(app.doc.flicker.enabled, !was);
  assert.equal(sw.checked, !was);
  const box = g.el.querySelector('input[type="checkbox"][data-doc="flicker.enabled"]');
  assert.equal(box.checked, !was);
  choose(g.el.querySelector('select[data-doc="flicker.mains.lineHz"]'), '60');
  assert.equal(app.doc.flicker.mains.lineHz, 60);
  for (const key of ['flicker.fps', 'flicker.fromSource', 'flicker.shutterAngle', 'flicker.variation', 'flicker.seed', 'flicker.mains.amount', 'flicker.organic.amount', 'flicker.organic.speedHz', 'flicker.twinkle.amount', 'flicker.twinkle.speedHz']) {
    assert.equal(g.el.querySelectorAll(`[data-doc="${key}"]`).length, 1, key);
  }
});

test('the sources pane places the Flicker group among its sections', () => {
  const src = readFileSync(new URL('../host/web/panes/sourcesPane.js', import.meta.url), 'utf8');
  assert.match(src, /installFlicker\(pane, app\)/);
  assert.match(src, /pane\.testGroup\.el, pane\.flickerGroup\.el, pane\.frameGroup\.el/);
});

test('the quick panel sections and their rows', () => {
  const { quick } = build(docOf(photoLenses().find((d) => d.lens?.zoom)));
  const sections = quick.el.querySelectorAll('.qp-section').map((sec) => {
    const title = sec.querySelector('.qp-section-title');
    const name = (title.querySelector('.qp-section-name') || title).childNodes.find((n) => n.nodeType === 3)?.textContent;
    return [name, sec.querySelectorAll('.qp-label').filter((l) => !l.classList.contains('qp-layer-name')).map((l) => l.textContent)];
  });
  assert.deepEqual(sections.map(([n]) => n), ['Lens', 'Condition', 'Look', 'Sources', 'Mix']);
  assert.deepEqual(sections[0][1], ['f-number', 'Zoom (mm)', 'Focus (m)']);
  assert.deepEqual(sections[1][1], ['Build', 'Wear', 'Seed']);
  assert.deepEqual(sections[2][1], ['Exposure', 'Flare tint']);
  assert.deepEqual(sections[3][1], ['Threshold', 'Brightness']);
  assert.deepEqual(sections[4][1], []);
  assert.ok(quick.el.querySelectorAll('.qp-section')[4].querySelectorAll('.qp-layer-name').length > 10);
});

test('the quick panel focus row edits sensor.focusDistanceMm in meters, and its slider reaches the default far focus', () => {
  const { app, quick } = build();
  const name = quick.el.querySelectorAll('.qp-label').find((l) => l.textContent === 'Focus (m)');
  const row = name.parentNode;
  const slider = row.querySelector('input[type="range"]');
  slider.value = '0.5';
  fire(slider, 'input');
  assert.ok(Math.abs(app.doc.sensor.focusDistanceMm - 10 ** 0.5 * 1000) < 1e-6);
  assert.equal(row.querySelector('input[data-doc="quick.focus"]').value, formatMeters(10 ** 0.5));
  assert.ok(10 ** FOCUS_LOG10_M[1] * 1000 >= normalizeRig(defaultRig()).sensor.focusDistanceMm);
  assert.equal(formatMeters(1e6), '1e+6');
  assert.equal(formatMeters(2.5), '2.5');
  assert.equal(formatMeters(0.4567), '0.457');
});

test('the quick panel flare tint row edits render.flareTint', () => {
  const { app, quick } = build();
  const row = quick.el.querySelectorAll('.qp-label').find((l) => l.textContent === 'Flare tint').parentNode;
  const check = row.querySelector('input[type="checkbox"]');
  check.checked = true;
  fire(check, 'change');
  assert.equal(app.doc.render.flareTint.enabled, true);
  const color = row.querySelector('input[type="color"]');
  color.value = '#ff8000';
  fire(color, 'input');
  assert.deepEqual(app.doc.render.flareTint.color.map((c) => Math.round(c * 255)), [255, 128, 0]);
});

test('custom jumps land under the Condition heading: build in the Condition group, wear in Contamination', () => {
  const { quick } = build();
  const kids = document.querySelector('#pane-rig > .body').children;
  const start = kids.findIndex((k) => k.classList.contains('rig-heading') && k.textContent === 'Condition');
  const end = kids.findIndex((k, i) => i > start && k.classList.contains('rig-heading'));
  for (const key of ['imperfections', 'contamination']) {
    const at = kids.indexOf(groupEl(key));
    assert.ok(at > start && at < end, key);
  }
  choose(quick.el.querySelectorAll('select').find((s) => s.dataset.doc === 'quick.wear'), 'custom');
  assert.ok(groupEl('contamination').contains(document.activeElement));
  choose(quick.el.querySelectorAll('select').find((s) => s.dataset.doc === 'quick.build'), 'custom');
  assert.ok(groupEl('imperfections').querySelector('details.figure-list').contains(document.activeElement));
});
