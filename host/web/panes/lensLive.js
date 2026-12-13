// Live view of a library lens, opened from a gallery card: the lens of the preview (panes/lensPreview.js) drawn live by the browser engine, with its one source dragged anywhere on the frame.
// The window keeps one canvas and one renderer for the page's life, so a second lens opens without compiling the kernels again.
// Dragging draws at the draft quality and settles to full quality once the source stops (host/web/gpu/draft.js, interactive mode).

import { h, fmt } from '../ui/dom.js';
import { createRenderer } from '../gpu/renderer.js';
import { normalizeRig } from '../../../core/rig.js';
import { sidecar } from '../io/sidecar.js';
import { previewDevice, previewDoc, previewEmitter, SOURCE_AT, PREVIEW_STOPS } from './lensPreview.js';

// Frame of the live view in pixels, 3 to 2 as the previews.
const LIVE_COLS = 960;
const LIVE_ROWS = 640;

let ui = null;
let renderer = null;
let rendererPromise = null;
let rig = null;
let at = SOURCE_AT.slice();
let exposure = PREVIEW_STOPS;
let busy = false;
let again = false;
// Counts opened lenses, so a lens that finishes loading after another was opened is dropped.
let opened = 0;
let onUse = null;

// Whether the live view is showing, so the library keeps itself open under it.
export function liveLensOpen() {
  return !!ui && !ui.root.classList.contains('hidden');
}

function build() {
  const title = h('span', { class: 'live-title' });
  const info = h('span', { class: 'dim live-info' });
  const status = h('span', { class: 'dim live-status' });
  const expValue = h('span', { class: 'num live-expvalue' });
  const exp = h('input', {
    type: 'range', min: '-4', max: '10', step: '0.5', value: String(exposure),
    doc: 'lens.live.exposure',
    oninput: (e) => {
      exposure = Number(e.target.value);
      expValue.textContent = `${exposure >= 0 ? '+' : ''}${fmt(exposure, 1)}`;
      draw();
    },
  });
  expValue.textContent = `+${fmt(exposure, 1)}`;
  const use = h('button', { type: 'button', class: 'btn accept', doc: 'lens.live.use', onclick: () => { const fn = onUse; close(); fn?.(); } }, 'Use this lens');
  const shut = h('button', { type: 'button', class: 'btn', doc: 'lens.live.close', onclick: () => close() }, 'Close');
  const canvas = h('canvas', { class: 'live-canvas', width: LIVE_COLS, height: LIVE_ROWS });
  const hint = h('div', { class: 'dim live-hint' }, 'Drag in the frame to move the source.');
  const box = h('div', { class: 'live-box' },
    h('div', { class: 'live-head' }, title, info, h('span', { class: 'grow' }), h('span', { class: 'dim' }, 'exposure'), exp, expValue, use, shut),
    h('div', { class: 'live-frame' }, canvas),
    h('div', { class: 'live-foot' }, hint, h('span', { class: 'grow' }), status),
  );
  const root = h('div', { class: 'lens-live hidden' }, box);
  // A press on the dimmed backdrop closes the view; presses inside the window do not reach it.
  root.addEventListener('pointerdown', (e) => { if (e.target === root) close(); });
  document.body.append(root);

  const place = (e) => {
    const r = canvas.getBoundingClientRect();
    at = [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))];
    if (rig && renderer) {
      renderer.setEmitters([previewEmitter(rig, at)]);
      draw();
    }
  };
  canvas.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    canvas.setPointerCapture(e.pointerId);
    place(e);
    const move = (ev) => place(ev);
    const up = () => {
      canvas.removeEventListener('pointermove', move);
      canvas.removeEventListener('pointerup', up);
      canvas.removeEventListener('pointercancel', up);
    };
    canvas.addEventListener('pointermove', move);
    canvas.addEventListener('pointerup', up);
    canvas.addEventListener('pointercancel', up);
  });
  // Escape closes the live view before the library sees it, so the library stays open.
  window.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !liveLensOpen()) return;
    e.stopPropagation();
    e.preventDefault();
    close();
  }, true);
  return { root, title, info, status, canvas };
}

function liveRenderer() {
  if (!rendererPromise) {
    rendererPromise = previewDevice().then((device) => {
      const context = ui.canvas.getContext('webgpu');
      if (!context) throw new Error('canvas.getContext("webgpu") returned null');
      renderer = createRenderer(device, context);
      renderer.setDisplay?.('rolloff');
      renderer.setDraft?.({ mode: 'interactive' });
      renderer.onChange = () => draw();
      return renderer;
    }).catch((err) => {
      rendererPromise = null;
      throw err;
    });
  }
  return rendererPromise;
}

// Draws the frame; a request while a frame is drawing draws once more after it.
async function draw() {
  if (!renderer || !rig || !liveLensOpen()) return;
  if (busy) {
    again = true;
    return;
  }
  busy = true;
  try {
    do {
      again = false;
      const t0 = performance.now();
      await renderer.render({ exposure: (rig.render.exposure || 0) + exposure });
      const stats = renderer.stats || {};
      ui.status.textContent = `${(performance.now() - t0).toFixed(0)} ms${stats.provisional ? '  probing' : ''}`;
    } while (again);
  } catch (err) {
    ui.status.textContent = `render error: ${err.message}`;
  } finally {
    busy = false;
  }
}

// Opens the live view of a library entry; `onUse` loads the lens into the rig.
export async function openLiveLens(entry, { onUse: use = null } = {}) {
  if (!ui) ui = build();
  onUse = use;
  const id = ++opened;
  ui.root.classList.remove('hidden');
  ui.title.textContent = entry.title || entry.name;
  ui.info.textContent = entry.name;
  ui.status.textContent = 'loading';
  at = SOURCE_AT.slice();
  try {
    const [text, r] = await Promise.all([sidecar.lensText(entry), liveRenderer()]);
    if (id !== opened) return;
    rig = normalizeRig(previewDoc(entry, text, LIVE_COLS, LIVE_ROWS));
    r.setRig(rig);
    r.setEmitters([previewEmitter(rig, at)]);
    draw();
  } catch (err) {
    if (id === opened) ui.status.textContent = `cannot show this lens: ${err.message}`;
  }
}

function close() {
  if (!ui) return;
  ui.root.classList.add('hidden');
  onUse = null;
}
