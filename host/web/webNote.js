// @ts-check
// The Web version note of the top bar: a label shown when the page runs outside the desktop shell, and a panel listing what the desktop app adds.
// The list depends on what the page found at start: the desktop shell (no note), serve.py with its Python sidecar, serve.py without the sidecar, or static files only.

import { h } from './ui/dom.js';

// Lines for what the browser engine and a browser page leave out wherever the page is served.
export const BROWSER_GAPS = [
  'The native engine for the viewport and for renders.',
  'Depth of field.',
  'Saving scenes and lens presets to a chosen file (the web version downloads them).',
];

// Lines for what needs the Python sidecar.
export const SIDECAR_GAPS = [
  'EXR, TIFF, DPX, WebP, BMP, TGA, and GIF plates and sequences.',
  'Video files.',
  'Lights and cameras read from USD stages.',
  'Rendering EXR frames and STMaps to disk.',
];

// Lines for what needs serve.py itself.
export const SERVER_GAPS = [
  'Open in Lensed from the Nuke panel.',
  'Lens packs.',
];

// The lines of what the desktop app adds, for a page with the given environment: native (inside the desktop shell), server (serve.py answers), sidecar (the Python sidecar imported).
// Returns an empty list inside the desktop shell.
export function webVersionGaps({ native = false, server = false, sidecar = false } = {}) {
  if (native) return [];
  return [...BROWSER_GAPS, ...(sidecar ? [] : SIDECAR_GAPS), ...(server ? [] : SERVER_GAPS)];
}

// Shows the note on `label` (the #web-note element of index.html) with the lines of `gaps`, or hides it when there are none.
// A click on the label opens the panel under it; a click elsewhere or Escape closes it.
export function installWebNote(label, gaps) {
  if (!label) return null;
  label.classList.toggle('hidden', !gaps.length);
  if (!gaps.length) return null;
  const panel = h('div', { class: 'web-note-panel hidden', role: 'dialog', 'aria-label': 'Web version' },
    h('div', { class: 'web-note-head' }, 'The desktop app adds:'),
    h('ul', {}, ...gaps.map((line) => h('li', {}, line))),
  );
  document.body.append(panel);
  const isOpen = () => !panel.classList.contains('hidden');
  const place = () => {
    const r = label.getBoundingClientRect();
    panel.style.top = `${Math.round(r.bottom + 2)}px`;
    panel.style.right = `${Math.round(Math.max(4, window.innerWidth - r.right))}px`;
  };
  const close = () => {
    panel.classList.add('hidden');
    label.classList.remove('on');
  };
  label.addEventListener('click', (e) => {
    e.stopPropagation();
    if (isOpen()) return close();
    panel.classList.remove('hidden');
    label.classList.add('on');
    place();
  });
  document.addEventListener('pointerdown', (e) => {
    if (isOpen() && !panel.contains(/** @type {Node} */ (e.target)) && !label.contains(/** @type {Node} */ (e.target))) close();
  });
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && isOpen()) close();
  });
  window.addEventListener('resize', () => { if (isOpen()) place(); });
  return { panel, close };
}
