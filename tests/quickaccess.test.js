// The quick panel's flare tint above 1 and the keyboard path to its jumps, on the stand in DOM (tests/fakedom.js).

import assert from 'node:assert/strict';
import { fakeDomTest as test, fire } from './fakedom.js';
import { buildPage, docOf, quickName, groupEl } from './paneharness.js';
import { defaultRig } from '../core/rig.js';

const { tintParts, tintFromPick, tintFromGain } = await import('../host/web/panes/quickbar.js');

// A default rig whose flare tint is the color given.
function tinted(color) {
  const d = docOf(defaultRig());
  d.render.flareTint = { enabled: true, color };
  return d;
}

// Types a value into a scrub field as a user does: a click without a drag, the text, and Enter (host/web/ui/scrub.js).
function typeInto(field, text) {
  fire(field, 'pointerdown', { button: 0, clientX: 0, pointerId: 1 });
  fire(field, 'pointerup', { button: 0, clientX: 0, pointerId: 1 });
  field.value = text;
  fire(field, 'keydown', { key: 'Enter' });
}

const tintRow = (page) => quickName(page.quick, 'Flare tint').parentNode;

test('a flare tint of (2, 1, 0.5) shows as a swatch of its hue and a gain of 2, and other edits leave it exact', () => {
  assert.deepEqual(tintParts([2, 1, 0.5]), { swatch: '#ff8040', gain: 2 });
  const page = buildPage(tinted([2, 1, 0.5]));
  const row = tintRow(page);
  assert.equal(row.querySelector('input[type="color"]').value, '#ff8040');
  assert.equal(Number(row.querySelector('input[data-doc="quick.flareTint.gain"]').value), 2);
  page.app.edit((d) => { d.render.exposure = 1.5; });
  const check = row.querySelector('input[type="checkbox"]');
  check.checked = false;
  fire(check, 'change');
  assert.deepEqual(page.app.doc.render.flareTint.color, [2, 1, 0.5]);
  assert.equal(page.app.doc.render.flareTint.enabled, false);
});

test('editing the gain keeps the hue, exactly', () => {
  assert.deepEqual(tintFromGain(4, [2, 1, 0.5]), [4, 2, 1]);
  assert.deepEqual(tintFromGain(2, [2, 1, 0.5]), [2, 1, 0.5]);
  const page = buildPage(tinted([2, 1, 0.5]));
  typeInto(tintRow(page).querySelector('input[data-doc="quick.flareTint.gain"]'), '4');
  assert.deepEqual(page.app.doc.render.flareTint.color, [4, 2, 1]);
  assert.equal(tintRow(page).querySelector('input[type="color"]').value, '#ff8040');
});

test('picking a color keeps the gain', () => {
  assert.deepEqual(tintFromPick('#00ff00', [2, 1, 0.5]), [0, 2, 0]);
  assert.deepEqual(tintFromPick('#008000', [2, 1, 0.5]), [0, 2, 0]);
  const page = buildPage(tinted([2, 1, 0.5]));
  const swatch = tintRow(page).querySelector('input[type="color"]');
  swatch.value = '#ff0000';
  fire(swatch, 'input');
  assert.deepEqual(page.app.doc.render.flareTint.color, [2, 0, 0]);
  assert.equal(Number(tintRow(page).querySelector('input[data-doc="quick.flareTint.gain"]').value), 2);
});

test('a tint of all zeros shows black at gain 0; a picked color takes gain 1, and a gain makes a gray', () => {
  assert.deepEqual(tintParts([0, 0, 0]), { swatch: '#000000', gain: 0 });
  assert.deepEqual(tintFromPick('#ff8000', [0, 0, 0]).map((c) => Math.round(c * 255)), [255, 128, 0]);
  assert.deepEqual(tintFromPick('#000000', [2, 1, 0.5]), [0, 0, 0]);
  assert.deepEqual(tintFromGain(3, [0, 0, 0]), [3, 3, 3]);
});

test('Enter on a focused name opens its group as a double click does, bringing back a collapsed rig column', () => {
  const page = buildPage();
  page.collapseRig(true);
  const name = quickName(page.quick, 'f-number');
  name.focus();
  fire(name, 'keydown', { key: 'Enter' });
  assert.ok(!page.layout.classList.contains('rig-collapsed'));
  assert.ok(!groupEl('iris').classList.contains('closed'));
  assert.equal(document.activeElement.dataset.doc, 'iris.fNumber');
});

test('Enter on a layer name opens its rig panel group; other keys do nothing', () => {
  const page = buildPage();
  page.collapseRig(true);
  const name = quickName(page.quick, 'Ghosts');
  fire(name, 'keydown', { key: ' ' });
  fire(name, 'keydown', { key: 'Enter', ctrlKey: true });
  assert.ok(page.layout.classList.contains('rig-collapsed'));
  fire(name, 'keydown', { key: 'Enter' });
  assert.ok(!page.layout.classList.contains('rig-collapsed'));
  assert.ok(!groupEl('ghosts').classList.contains('closed'));
});

test('every name that opens a group is a link in the tab order, named for the group it opens', () => {
  const page = buildPage();
  const jumps = page.quick.el.querySelectorAll('.qp-jump');
  assert.ok(jumps.length >= 20);
  for (const el of jumps) {
    assert.equal(el.tabIndex, 0, el.textContent);
    assert.equal(el.getAttribute('role'), 'link', el.textContent);
    assert.match(el.getAttribute('aria-label'), /^Open .+ in the (rig panel|Sources tab)$/, el.textContent);
  }
  assert.equal(quickName(page.quick, 'f-number').getAttribute('aria-label'), 'Open Iris in the rig panel');
  assert.equal(quickName(page.quick, 'Build').getAttribute('aria-label'), 'Open Condition in the rig panel');
  assert.match(quickName(page.quick, 'Plate').getAttribute('aria-label'), /in the Sources tab$/);
  // Exposure keeps its double click reset and is no link.
  assert.equal(quickName(page.quick, 'Exposure').tabIndex, -1);
  assert.equal(quickName(page.quick, 'Exposure').getAttribute('role'), null);
});

// The elements of a row the Tab key stops at, in document order.
function tabStops(row) {
  return row.querySelectorAll('*').filter((el) => (/^(input|select|button|textarea)$/.test(el.localName) && !el.disabled) || el.tabIndex >= 0);
}

test('in a row the name comes right before its controls in the tab order', () => {
  const page = buildPage();
  const fRow = quickName(page.quick, 'f-number').parentNode;
  assert.deepEqual(tabStops(fRow).map((el) => el.dataset.doc), ['quick.fNumber.slider', 'quick.fNumber.slider', 'quick.fNumber']);
  assert.ok(tabStops(fRow)[0].classList.contains('qp-jump'));
  const bRow = quickName(page.quick, 'Build').parentNode;
  assert.deepEqual(tabStops(bRow).map((el) => el.localName), ['span', 'select']);
  const ghosts = quickName(page.quick, 'Ghosts').closest('.qp-row');
  assert.deepEqual(tabStops(ghosts).map((el) => (el.classList.contains('qp-jump') ? 'name' : el.type)), ['checkbox', 'name', 'range', 'text']);
});
