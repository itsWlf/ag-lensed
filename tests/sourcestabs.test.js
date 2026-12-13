// The left column's panel with its Quick and Sources tabs (host/web/ui/tabs.js, host/web/panes/sourcesPane.js) on the stand in DOM (tests/fakedom.js): the tab pattern, the saved tab, and the quick panel's jumps into the Sources tab.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fakeDomTest as test, fire } from './fakedom.js';
import { buildPage, quickName, groupEl } from './paneharness.js';

const { createTabs } = await import('../host/web/ui/tabs.js');

const tabOf = (page, id) => page.tabs.strip.querySelectorAll('[role="tab"]').find((t) => t.textContent === id);

test('the panel has a tab list of Quick then Sources, each tab controlling its panel, Quick shown first', () => {
  const page = buildPage();
  assert.equal(page.tabs.strip.getAttribute('role'), 'tablist');
  const tabs = page.tabs.strip.querySelectorAll('[role="tab"]');
  assert.deepEqual(tabs.map((t) => t.textContent), ['Quick', 'Sources']);
  for (const [tab, panel] of [[tabs[0], page.dock], [tabs[1], page.rows]]) {
    assert.equal(tab.getAttribute('aria-controls'), panel.id);
    assert.equal(panel.getAttribute('role'), 'tabpanel');
    assert.equal(panel.getAttribute('aria-labelledby'), tab.id);
  }
  assert.equal(page.tabs.selected(), 'quick');
  assert.equal(tabs[0].getAttribute('aria-selected'), 'true');
  assert.equal(tabs[1].getAttribute('aria-selected'), 'false');
  assert.deepEqual([tabs[0].tabIndex, tabs[1].tabIndex], [0, -1]);
  assert.ok(!page.dock.classList.contains('hidden'));
  assert.ok(page.rows.classList.contains('hidden'));
});

test('clicking a tab shows its panel alone, and the choice is saved and taken up by the next panel', () => {
  const page = buildPage();
  fire(tabOf(page, 'Sources'), 'click');
  assert.equal(page.tabs.selected(), 'sources');
  assert.ok(page.dock.classList.contains('hidden'));
  assert.ok(!page.rows.classList.contains('hidden'));
  assert.equal(JSON.parse(localStorage.getItem('lensed.tabs.sources')), 'sources');
  const again = createTabs([
    { id: 'quick', label: 'Quick', panel: document.createElement('div') },
    { id: 'sources', label: 'Sources', panel: document.createElement('div') },
  ], { key: 'sources' });
  assert.equal(again.selected(), 'sources');
});

test('the arrow keys, Home, and End move the selection and the focus between the tabs', () => {
  const page = buildPage();
  const quick = tabOf(page, 'Quick');
  const sources = tabOf(page, 'Sources');
  quick.focus();
  fire(quick, 'keydown', { key: 'ArrowRight' });
  assert.equal(page.tabs.selected(), 'sources');
  assert.equal(document.activeElement, sources);
  fire(sources, 'keydown', { key: 'ArrowRight' });
  assert.equal(page.tabs.selected(), 'quick');
  fire(quick, 'keydown', { key: 'ArrowLeft' });
  assert.equal(page.tabs.selected(), 'sources');
  fire(sources, 'keydown', { key: 'Home' });
  assert.equal(page.tabs.selected(), 'quick');
  fire(quick, 'keydown', { key: 'End' });
  assert.equal(page.tabs.selected(), 'sources');
  assert.deepEqual([quick.tabIndex, sources.tabIndex], [-1, 0]);
});

for (const [label, key, doc] of [['Threshold', 'src.detect', 'sources.threshold'], ['Brightness', 'src.test', 'src.test.brightness'], ['Plate', 'src.input', 'src.open']]) {
  test(`the ${label} name selects the Sources tab, opens ${key}, and focuses its control`, () => {
    const page = buildPage();
    groupEl(key).classList.add('closed');
    fire(quickName(page.quick, label), 'dblclick');
    assert.equal(page.tabs.selected(), 'sources');
    assert.ok(!groupEl(key).classList.contains('closed'));
    assert.equal(document.activeElement.dataset.doc, doc);
    assert.ok(groupEl(key).contains(document.activeElement));
  });
}

test('Enter on a name that opens a Sources tab group expands a collapsed left column and selects the tab', () => {
  const page = buildPage();
  page.collapseLeft(true);
  const name = quickName(page.quick, 'Threshold');
  name.focus();
  fire(name, 'keydown', { key: 'Enter' });
  assert.ok(!page.layout.classList.contains('left-collapsed'));
  assert.equal(page.tabs.selected(), 'sources');
  assert.equal(document.activeElement.dataset.doc, 'sources.threshold');
});

test('a jump into the rig panel leaves the Quick tab shown', () => {
  const page = buildPage();
  fire(quickName(page.quick, 'f-number'), 'dblclick');
  assert.equal(page.tabs.selected(), 'quick');
  assert.equal(document.activeElement.dataset.doc, 'iris.fNumber');
});

test('the sources pane builds its tabs with Quick first, holding the quick dock, and Sources holding the sections', () => {
  const src = readFileSync(new URL('../host/web/panes/sourcesPane.js', import.meta.url), 'utf8');
  assert.match(src, /createTabs\(\[\s*\{ id: 'quick', label: 'Quick', panel: quickDock[^\]]*\{ id: 'sources', label: 'Sources', panel: rows/);
  assert.match(src, /root\.append\(quickDock, rows\)/);
});
