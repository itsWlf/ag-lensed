// Flicker section of the sources pane (panes/sourcesPane.js): the brightness modulation of each source over frames.
// The fields are rig fields (rig.flicker, docs/schema/flicker.md, engine/lensed-core/src/flicker.rs), edited through app.edit and undoable like any rig edit.

import { h, checkbox, select } from '../ui/dom.js';
import { scrub } from '../ui/scrub.js';
import { group, props } from '../ui/layout.js';

function getPath(obj, path) {
  return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), obj);
}

function setPath(obj, path, value) {
  const keys = path.split('.');
  let o = obj;
  for (let i = 0; i < keys.length - 1; i++) {
    if (o[keys[i]] == null || typeof o[keys[i]] !== 'object') o[keys[i]] = {};
    o = o[keys[i]];
  }
  o[keys[keys.length - 1]] = value;
}

// Makes the Flicker group for an app; its controls follow the rig document on every change notice.
// Returns {group, refresh()}, group being ui/layout.js group()'s result.
export function createFlickerGroup(app) {
  const bindings = [];
  const bind = (fn) => bindings.push(fn);
  const doc = () => app.doc;
  const on = () => getPath(app.rig, 'flicker.enabled') === true;
  const g = group('flicker', 'Flicker', { open: false, onSwitch: (v) => app.edit((d) => setPath(d, 'flicker.enabled', v), 'flicker.enabled') });
  bind(() => g.setSwitch(on()));

  // A scrub field bound to a document path.
  const num = (path, opts) => {
    const field = scrub({
      ...opts,
      value: getPath(doc(), path),
      onChange: (v, final) => {
        const applied = app.edit((d) => setPath(d, path, v), path);
        if (final) field.el.blur();
        return applied;
      },
    });
    bind(() => field.set(getPath(doc(), path)));
    return field.el;
  };
  const bool = (path) => {
    const el = checkbox(getPath(doc(), path), (v) => app.edit((d) => setPath(d, path, v)), undefined, { doc: path });
    bind(() => { el.checked = !!getPath(doc(), path); });
    return el;
  };
  const choice = (path, options, parse) => {
    const el = select(options, String(getPath(doc(), path)), (v) => app.edit((d) => setPath(d, path, parse(v))), { doc: path });
    bind(() => { if (document.activeElement !== el) el.value = String(getPath(doc(), path)); });
    return el;
  };

  // Copies the frame rate of the loaded sequence into the rig, when the source names one.
  const sourceFps = () => {
    const p = app.frameProvider;
    const f = p && p.fps ? p.fps() : null;
    return typeof f === 'number' && f > 0 ? f : null;
  };
  const fromSource = h('button', {
    class: 'btn', type: 'button', doc: 'flicker.fromSource',
    onclick: () => { const f = sourceFps(); if (f) app.edit((d) => setPath(d, 'flicker.fps', f), 'flicker.fps'); },
  }, 'source');
  bind(() => { fromSource.disabled = !sourceFps(); });

  g.body.append(props([
    ['enabled', bool('flicker.enabled')],
    ['fps', h('div', { class: 'multi' }, num('flicker.fps', { step: 0.001, digits: 3, min: 0.001, max: 1000, doc: 'flicker.fps' }), fromSource)],
    ['shutter (deg)', num('flicker.shutterAngle', { step: 1, digits: 1, min: 0.1, max: 360, doc: 'flicker.shutterAngle' })],
    ['variation', num('flicker.variation', { step: 0.01, digits: 2, min: 0, max: 1, doc: 'flicker.variation' })],
    ['seed', num('flicker.seed', { integer: true, step: 1, min: 0, max: 4294967295, doc: 'flicker.seed' })],
    h('div', { class: 'subhead' }, 'Mains'),
    ['amount', num('flicker.mains.amount', { step: 0.01, digits: 2, min: 0, max: 1, doc: 'flicker.mains.amount' })],
    ['line (Hz)', choice('flicker.mains.lineHz', [['50', '50'], ['60', '60']], Number)],
    h('div', { class: 'subhead' }, 'Organic'),
    ['amount', num('flicker.organic.amount', { step: 0.01, digits: 2, min: 0, max: 1, doc: 'flicker.organic.amount' })],
    ['speed (Hz)', num('flicker.organic.speedHz', { log: true, digits: 2, min: 0.01, max: 1000, doc: 'flicker.organic.speedHz' })],
    h('div', { class: 'subhead' }, 'Twinkle'),
    ['amount', num('flicker.twinkle.amount', { step: 0.01, digits: 2, min: 0, max: 1, doc: 'flicker.twinkle.amount' })],
    ['speed (Hz)', num('flicker.twinkle.speedHz', { log: true, digits: 2, min: 0.01, max: 1000, doc: 'flicker.twinkle.speedHz' })],
  ]));

  const refresh = () => {
    if (!app.doc) return;
    for (const fn of bindings) fn();
  };
  app.on(refresh);
  refresh();
  return { group: g, refresh };
}

// Adds the Flicker section to pane, the object the modules of the sources pane share.
export function installFlicker(pane, app) {
  pane.flickerGroup = createFlickerGroup(app).group;
}
