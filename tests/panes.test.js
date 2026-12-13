// The rig panel, the quick panel, and the collapsible columns built on a stand in DOM (tests/fakedom.js): where each quick panel name leads, a collapsed rig column coming back for it, and the custom choice of the condition menus.

import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { fakeDomTest as test, fire, choose } from './fakedom.js';
import { buildPage, docOf, quickName, groupEl } from './paneharness.js';
import { buildOf, wearOf } from '../core/conditionpresets.js';

const { LABEL_TARGETS } = await import('../host/web/panes/quickbar.js');
const { openGroup, group } = await import('../host/web/ui/layout.js');

test('a collapsed rig column comes back when a group in it is opened, and its saved state reads open', () => {
  const page = buildPage();
  page.collapseRig(true);
  assert.ok(page.layout.classList.contains('rig-collapsed'));
  const el = openGroup('iris', { focus: '[data-doc="iris.fNumber"]' });
  assert.ok(el);
  assert.ok(!page.layout.classList.contains('rig-collapsed'));
  assert.equal(JSON.parse(localStorage.getItem('lensed.layout.rigCollapsed')), false);
  assert.ok(!el.classList.contains('closed'));
  assert.equal(document.activeElement.dataset.doc, 'iris.fNumber');
});

test('an open rig column stays as it is when a group is opened', () => {
  const page = buildPage();
  openGroup('iris');
  assert.equal(page.changes.rig, 0);
});

test('a collapsed left column comes back when a sources pane group in it is opened', () => {
  const page = buildPage();
  const g = group('src.detect', 'Detection');
  page.sources.append(g.el);
  page.collapseLeft(true);
  openGroup('src.detect');
  assert.ok(!page.layout.classList.contains('left-collapsed'));
});

test('double clicking a quick panel name with the rig column collapsed brings it back and opens the group at the control', () => {
  const page = buildPage();
  page.collapseRig(true);
  page.app.focusRigGroup = openGroup;
  fire(quickName(page.quick, 'f-number'), 'dblclick');
  assert.ok(!page.layout.classList.contains('rig-collapsed'));
  assert.ok(!groupEl('iris').classList.contains('closed'));
  assert.equal(document.activeElement.dataset.doc, 'iris.fNumber');
  assert.ok(groupEl('iris').contains(document.activeElement));
});

test('a layer name opens its rig panel group with the rig column collapsed', () => {
  const page = buildPage();
  page.collapseRig(true);
  fire(quickName(page.quick, 'Ghosts'), 'dblclick');
  assert.ok(!page.layout.classList.contains('rig-collapsed'));
  assert.ok(!groupEl('ghosts').classList.contains('closed'));
});

test('every quick panel name leads to its group and focuses the control it names', () => {
  const lens = JSON.parse(readFileSync(new URL('../lenses/patents/photo/' + zoomLensFile(), import.meta.url), 'utf8'));
  const page = buildPage(docOf(lens));
  const calls = [];
  const real = page.app.focusRigGroup;
  page.app.focusRigGroup = (key, opts) => { calls.push(key); return real(key, opts); };
  const rows = { 'f-number': 'fNumber', 'Zoom (mm)': 'zoom', 'Focus (m)': 'focus', Build: 'build', Wear: 'wear', Seed: 'seed', 'Flare tint': 'flareTint' };
  for (const [label, target] of Object.entries(rows)) {
    calls.length = 0;
    fire(quickName(page.quick, label), 'dblclick');
    const [key, { focus }] = LABEL_TARGETS[target];
    assert.deepEqual(calls, [key], label);
    assert.ok(groupEl(key).contains(document.activeElement), `${label} focuses a control of ${key}`);
    assert.ok(document.activeElement.matches(focus), `${label} focuses ${focus}`);
  }
  assert.deepEqual(LABEL_TARGETS.fNumber[0], 'iris');
  assert.deepEqual(LABEL_TARGETS.zoom[0], 'lens');
  assert.deepEqual(LABEL_TARGETS.focus[0], 'depthOfField');
  assert.deepEqual(LABEL_TARGETS.flareTint[0], 'render');
  assert.deepEqual(LABEL_TARGETS.build[0], 'imperfections');
  assert.deepEqual(LABEL_TARGETS.wear[0], 'imperfections');
  assert.deepEqual(LABEL_TARGETS.seed[0], 'imperfections');
});

test('the threshold and brightness names lead to the sources pane groups', () => {
  assert.equal(LABEL_TARGETS.threshold[0], 'src.detect');
  assert.equal(LABEL_TARGETS.brightness[0], 'src.test');
  const page = buildPage();
  const calls = [];
  page.app.focusRigGroup = (key) => calls.push(key);
  fire(quickName(page.quick, 'Threshold'), 'dblclick');
  fire(quickName(page.quick, 'Brightness'), 'dblclick');
  assert.deepEqual(calls, ['src.detect', 'src.test']);
});

// A lens of the library with lens.zoom, so the zoom row shows.
function zoomLensFile() {
  const dir = new URL('../lenses/patents/photo/', import.meta.url);
  for (const name of readdirSyncSorted(dir)) {
    const d = JSON.parse(readFileSync(new URL(name, dir), 'utf8'));
    if (d.lens?.zoom) return name;
  }
  throw new Error('no zoom lens in lenses/patents/photo');
}

function readdirSyncSorted(dir) {
  return readdirSync(dir).filter((f) => f.endsWith('.json')).sort();
}

for (const [where, pick] of [['quick panel', (page) => page.quick.el], ['rig panel', (page) => groupEl('imperfections')]]) {
  test(`custom in the ${where}'s build menu opens Advanced in the Imperfections group and leaves the rig as it is`, () => {
    const page = buildPage();
    page.collapseRig(true);
    const before = JSON.stringify(page.app.doc);
    const menu = pick(page).querySelector('select[data-doc$="build"]') || pick(page).querySelectorAll('select').find((s) => /build/.test(s.dataset.doc));
    choose(menu, 'custom');
    assert.equal(JSON.stringify(page.app.doc), before);
    assert.equal(page.app.edits, 0);
    assert.equal(menu.value, buildOf(page.app.doc, 1));
    assert.ok(!page.layout.classList.contains('rig-collapsed'));
    const g = groupEl('imperfections');
    assert.ok(!g.classList.contains('closed'));
    assert.ok(g.querySelector('details.figure-list').open);
    assert.ok(g.querySelector('details.figure-list').contains(document.activeElement));
  });

  test(`custom in the ${where}'s wear menu opens the Contamination group and leaves the rig as it is`, () => {
    const page = buildPage();
    const before = JSON.stringify(page.app.doc);
    const menu = pick(page).querySelectorAll('select').find((s) => /wear/.test(s.dataset.doc));
    choose(menu, 'custom');
    assert.equal(JSON.stringify(page.app.doc), before);
    assert.equal(menu.value, wearOf(page.app.doc, 1));
    const g = groupEl('contamination');
    assert.ok(!g.classList.contains('closed'));
    assert.ok(g.contains(document.activeElement));
  });
}
