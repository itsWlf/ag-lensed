// The page the pane tests build on the stand in DOM (tests/fakedom.js): the parts of app.js the panes read, the rig panel, the quick panel, and the two collapsible columns.
// tests/index.js loads only *.test.js files, so this module runs only where a test imports it.

import assert from 'node:assert/strict';
import { installFakeDom } from './fakedom.js';
import { defaultRig, normalizeRig } from '../core/rig.js';
import { enumerateGhosts } from '../core/ghosts.js';
import { paraxialTrace } from '../core/sensor.js';

// The pane modules touch no DOM when they load; each test installs the stand in DOM (fakeDomTest of tests/fakedom.js).
const { createRigPanel } = await import('../host/web/panes/rigPanel.js');
const { createQuickbar } = await import('../host/web/panes/quickbar.js');
const { createLayerPanel } = await import('../host/web/panes/layers.js');
const { collapsible, group } = await import('../host/web/ui/layout.js');
const { createTabs } = await import('../host/web/ui/tabs.js');
const { scrub } = await import('../host/web/ui/scrub.js');

// A rig document as app.js docFromRig makes it.
export function docOf(input) {
  const d = JSON.parse(JSON.stringify(normalizeRig(input)));
  for (const s of d.lens.surfaces) delete s.vertexZ;
  return d;
}

// The parts of app.js the panes read: the document, its normalized rig, edits, and change notices, delivered at once.
export function makeApp(doc) {
  const listeners = new Set();
  const app = {
    doc,
    view: { hoverSurface: -1, selSurface: -1, hoverGhost: null, selGhost: null, isolate: '' },
    emitters: [],
    plate: null,
    lambdaNm: 550,
    edits: 0,
    on(fn) { listeners.add(fn); return () => listeners.delete(fn); },
    notify(...kinds) { for (const fn of [...listeners]) fn(new Set(kinds)); },
    derive() {
      app.rig = normalizeRig(app.doc);
      app.paraxial = paraxialTrace(app.rig.lens, 550);
      app.ghosts = enumerateGhosts(app.rig.lens, 2).map((g) => ({ ...g, enabled: true, gain: 1, tint: [1, 1, 1] }));
    },
    edit(fn) {
      fn(app.doc);
      app.edits++;
      app.derive();
      app.notify('rig');
      return true;
    },
    setView(patch) { Object.assign(app.view, patch); app.notify('view'); },
    frameNumber: () => 1,
    setFreeFrame() {},
  };
  app.derive();
  return app;
}

// The page as index.html lays it out: a layout grid with the left column (sources pane) and the rig column.
// setup(app), when given, runs before the panels are built, for a test that adds parts of app.js such as the focus picker.
export function buildPage(doc = docOf(defaultRig()), { setup } = {}) {
  installFakeDom();
  const h = (tag, id, ...kids) => { const el = document.createElement(tag); if (id) el.id = id; el.append(...kids); return el; };
  const rigHeader = h('header', null);
  const rigPane = h('div', 'pane-rig', rigHeader);
  const leftHeader = h('header', null);
  const sources = h('div', 'pane-sources');
  const leftcol = h('div', 'leftcol', h('div', 'pane-lens', leftHeader), sources);
  const layout = h('div', 'layout', leftcol, rigPane);
  document.body.append(layout);
  const app = makeApp(doc);
  setup?.(app);
  createRigPanel(rigPane, app);
  // The rig panel builds its groups on the first notice, as app.js boot sends one.
  app.notify('rig');
  // The left column's panel as panes/sourcesPane.js builds it: a Quick tab holding the quick panel and a Sources tab holding sections, with the groups the quick panel jumps to.
  const dock = h('div', null);
  const sectionGroups = {};
  for (const [key, title, doc] of [['src.input', 'Input', 'src.open'], ['src.detect', 'Detection', 'sources.threshold'], ['src.test', 'Manual source', 'src.test.brightness']]) {
    const g = group(key, title);
    g.body.append(scrub({ value: 1, doc }).el);
    sectionGroups[key] = g.el;
  }
  const rows = h('div', null, ...Object.values(sectionGroups));
  rows.className = 'sources-groups';
  const tabs = createTabs([{ id: 'quick', label: 'Quick', panel: dock, doc: 'src.tab.quick' }, { id: 'sources', label: 'Sources', panel: rows, doc: 'src.tab.sources' }], { key: 'sources' });
  sources.append(h('header', null, tabs.strip), dock, rows);
  const layers = createLayerPanel(app);
  const quick = createQuickbar(dock, null, app, layers);
  const changes = { rig: 0, left: 0 };
  const collapseRig = collapsible(layout, 'rig', rigPane, rigHeader, 'Rig', () => changes.rig++);
  const collapseLeft = collapsible(layout, 'left', leftcol, leftHeader, 'Lens and sources', () => changes.left++);
  return { app, layout, rigPane, sources, quick, layers, tabs, rows, dock, collapseRig, collapseLeft, changes };
}

// The quick panel's name span of a row, by its label text.
export function quickName(quick, text) {
  const el = quick.el.querySelectorAll('.qp-label').find((s) => s.textContent === text);
  assert.ok(el, `quick panel row ${text}`);
  return el;
}

// The group element of a group key (ui/layout.js group).
export const groupEl = (key) => document.querySelector(`.group[data-group-key="${key}"]`);
