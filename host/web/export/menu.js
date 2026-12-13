// Render button in the top bar: opens the render dialog, a loading bar, layer and STMap checkboxes, output folder and file type options, built in the app's dense dark style.
// This module only owns the dialog's open, close, and placement.
// buildRenderPanel (renderPanel.js) fills its content and runs the render.

import { h } from '../ui/dom.js';
import { buildRenderPanel } from './renderPanel.js';

// Installs the dialog on a top bar button.
export function installExportMenu(button, app) {
  const panel = h('div', { class: 'render-dialog hidden' });
  document.body.append(panel);

  const isOpen = () => !panel.classList.contains('hidden');

  // Places the panel under the button, kept inside the window.
  function place() {
    const r = button.getBoundingClientRect();
    const left = Math.min(r.left, window.innerWidth - panel.offsetWidth - 4);
    panel.style.left = `${Math.round(Math.max(4, left))}px`;
    panel.style.top = `${Math.round(r.bottom + 2)}px`;
    panel.style.maxHeight = `${Math.max(240, window.innerHeight - r.bottom - 12)}px`;
  }

  const ctl = buildRenderPanel(panel, app, { place, close: () => close(), isOpen });

  function close() {
    if (ctl.isBusy()) return;
    panel.classList.add('hidden');
    button.classList.remove('on');
  }

  function open() {
    panel.classList.remove('hidden');
    button.classList.add('on');
    ctl.refresh();
    place();
  }

  button.addEventListener('click', (e) => {
    e.stopPropagation();
    if (isOpen()) close();
    else open();
  });
  document.addEventListener('pointerdown', (e) => {
    if (!isOpen() || ctl.isBusy()) return;
    if (panel.contains(e.target) || button.contains(e.target)) return;
    close();
  });
  window.addEventListener('resize', () => { if (isOpen()) place(); });
  window.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !isOpen()) return;
    if (ctl.isBusy()) ctl.cancel();
    else close();
  });
}
