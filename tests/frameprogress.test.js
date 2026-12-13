// The viewport's frame progress (host/web/ui/frameProgress.js) on the stand in DOM (tests/fakedom.js): what the frame text and the bar show while frames are requested, reported, painted, and closed.

import assert from 'node:assert/strict';
import { fakeDomTest as test } from './fakedom.js';
import { createFrameProgress, describeProgress, mountFrameProgress, workLabel, reportFraction, SHOW_DELAY_MS } from '../host/web/ui/frameProgress.js';

// A model and the two elements showing it, on a clock the test moves.
function setup() {
  const clock = { t: 0 };
  const now = () => clock.t;
  const label = document.createElement('span');
  const bar = document.createElement('div');
  bar.append(document.createElement('div'));
  let view = null;
  const model = createFrameProgress({ now, onChange: () => view?.update() });
  view = mountFrameProgress(label, bar, model, { now, tick: false });
  const later = (ms = SHOW_DELAY_MS) => {
    clock.t += ms;
    view.update();
  };
  return { model, label, bar, fill: bar.firstChild, later };
}

test('a draft frame, then the full frame of the same settings, with the native report in between', () => {
  const { model, label, bar, fill, later } = setup();
  const draft = model.request();
  model.painted(draft, { text: '9.0 ms  1 em  native draft', draft: true });
  assert.equal(label.textContent, '9.0 ms  1 em  native draft');
  assert.ok(label.classList.contains('stale'), 'a draft is dimmed');
  assert.ok(!bar.classList.contains('busy'));
  // The full frame is requested once the edits rest; within the show delay the label keeps the draft's text.
  const full = model.request();
  later(SHOW_DELAY_MS / 2);
  assert.equal(label.textContent, '9.0 ms  1 em  native draft');
  assert.ok(!bar.classList.contains('busy'));
  later();
  assert.equal(label.textContent, 'draft  rendering');
  assert.ok(bar.classList.contains('busy') && bar.classList.contains('indeterminate'), 'no report: an indeterminate bar');
  model.report(full, { phase: 'packing', stage: '', step: '', done: 0, planned: 0, finished: false });
  assert.equal(label.textContent, 'draft  packing');
  model.report(full, { phase: 'rendering', stage: 'ghosts', step: '', done: 30, planned: 120, finished: false });
  assert.equal(label.textContent, 'draft  rendering ghosts 25%');
  assert.ok(!bar.classList.contains('indeterminate'));
  assert.equal(fill.style.width, '25.0%');
  assert.equal(bar.getAttribute('aria-valuenow'), '25');
  assert.equal(bar.getAttribute('aria-valuetext'), 'draft  rendering ghosts 25%');
  assert.match(label.title, /30 of 120 parts submitted to the GPU/);
  assert.match(label.title, /draft/);
  model.report(full, { phase: 'rendering', stage: 'depthOfField', step: 'exact', done: 2, planned: 8, finished: true });
  assert.equal(label.textContent, 'draft  rendering depth of field exact 25%');
  assert.match(label.title, /2 of 8 parts finished on the GPU/);
  model.report(full, { phase: 'finishing', stage: '', step: '', done: 0, planned: 0, finished: false });
  assert.equal(label.textContent, 'draft  finishing');
  assert.ok(bar.classList.contains('indeterminate'));
  model.painted(full, { text: '5240.9 ms  1 em  native full', title: 'Native engine' });
  assert.equal(label.textContent, '5240.9 ms  1 em  native full');
  assert.ok(!label.classList.contains('stale'));
  assert.ok(!bar.classList.contains('busy'));
  assert.equal(bar.getAttribute('aria-valuenow'), null);
  assert.match(label.title, /final frame of the current settings/);
});

test('an edit after the frame was requested leaves it stale until a later frame lands', () => {
  const { model, label, later } = setup();
  const a = model.request();
  model.edit();
  const b = model.request();
  model.painted(a, { text: '40.0 ms  1 em  full' });
  assert.equal(model.state.shown, 'stale');
  assert.equal(label.textContent, '40.0 ms  1 em  full', 'no stale tag while the next frame is on its way');
  assert.ok(label.classList.contains('stale'));
  later();
  assert.equal(label.textContent, 'stale  rendering');
  // A frame that a later one replaced closes without changing what is shown.
  model.dropped(b);
  assert.equal(label.textContent, 'stale  40.0 ms  1 em  full');
  const c = model.request();
  model.painted(c, { text: '41.0 ms  1 em  full' });
  assert.equal(model.state.shown, 'final');
  assert.equal(label.textContent, '41.0 ms  1 em  full');
  // A frame older than the one shown only closes.
  const d = model.request();
  const e = model.request();
  model.painted(e, { text: 'e' });
  model.painted(d, { text: 'd' });
  assert.equal(label.textContent, 'e');
});

test('a failure stays shown until a frame is painted, and a canceled frame says so', () => {
  const { model, label, later } = setup();
  const a = model.request();
  model.painted(a, { text: '10.0 ms  1 em  full' });
  const b = model.request();
  model.failed(b, 'device lost');
  assert.equal(label.textContent, 'failed');
  assert.ok(label.classList.contains('error'));
  assert.match(label.title, /device lost/);
  // Another frame on its way shows its work once it runs long enough, and the failure comes back if it is closed without a paint.
  const c = model.request();
  later();
  assert.equal(label.textContent, 'rendering');
  model.dropped(c);
  assert.equal(label.textContent, 'failed');
  const d = model.request();
  model.painted(d, { text: '11.0 ms  1 em  full' });
  assert.equal(label.textContent, '11.0 ms  1 em  full');
  assert.ok(!label.classList.contains('error'));
  const e = model.request();
  model.canceled(e);
  assert.equal(label.textContent, 'canceled');
  model.canceled(e);
  const f = model.request();
  model.painted(f, { text: '12.0 ms  1 em  full' });
  assert.equal(label.textContent, '12.0 ms  1 em  full');
});

test('loads outside a frame show an indeterminate bar, and the playback fill shows its count', () => {
  const { model, label, bar, fill, later } = setup();
  model.loading('depth');
  later();
  assert.equal(label.textContent, 'loading depth layers');
  assert.ok(bar.classList.contains('indeterminate'));
  model.loaded('depth');
  assert.ok(!bar.classList.contains('busy'));
  const a = model.request();
  model.report(a, { phase: 'loading', stage: 'frame' });
  later();
  assert.equal(label.textContent, 'loading frame');
  model.painted(a, { text: '3.0 ms  5 em  cached' });
  model.setFill({ ready: 12, total: 48 });
  assert.equal(label.textContent, '3.0 ms  5 em  cached  12/48 cached');
  assert.ok(bar.classList.contains('busy') && !bar.classList.contains('indeterminate'));
  assert.ok(bar.classList.contains('fill'));
  assert.equal(fill.style.width, '25.0%');
  model.setFill({ ready: 48, total: 48 });
  assert.ok(!bar.classList.contains('busy'));
  model.setFill(null);
  assert.equal(label.textContent, '3.0 ms  5 em  cached');
});

test('labels and fractions of the native reports', () => {
  assert.equal(workLabel(null), 'rendering');
  assert.equal(workLabel({ phase: 'uploading' }), 'uploading');
  assert.equal(workLabel({ phase: 'loading', stage: 'depth' }), 'loading depth layers');
  assert.equal(workLabel({ phase: 'rendering', stage: 'depthOfField', step: 'aim', planned: 0 }), 'rendering depth of field aim');
  assert.equal(workLabel({ phase: 'rendering', stage: 'primary', done: 3, planned: 3 }), 'rendering primary 100%');
  assert.equal(reportFraction({ done: 5, planned: 4 }), 1);
  assert.equal(reportFraction({ done: 1, planned: 0 }), null);
  // Without a frame shown or any work, the label is empty and the bar hidden.
  const d = describeProgress(createFrameProgress({ now: () => 0 }).state, 0);
  assert.deepEqual([d.label, d.bar, d.shown], ['', null, 'none']);
});

test('the viewport module loads with the frame progress', async () => {
  const mod = await import('../host/web/panes/viewport.js');
  assert.equal(typeof mod.createViewport, 'function');
});
