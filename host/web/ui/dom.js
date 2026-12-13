// Small DOM helpers shared by the panes.

import { tip } from '../docs/index.js';

// Creates an element with attributes, properties, listeners, and children.
// Keys starting with "on" become listeners, "class" sets className, "style" accepts an object or a string.
// "doc" names the control's documentation entry (host/web/docs/index.js): it sets data-doc and, without a title, the tooltip from that entry.
export function h(tag, attrs, ...children) {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (value === undefined || value === null || value === false) continue;
      if (key === 'class') el.className = value;
      else if (key === 'style' && typeof value === 'object') Object.assign(el.style, value);
      else if (key.startsWith('on') && typeof value === 'function') el.addEventListener(key.slice(2).toLowerCase(), value);
      else if (key === 'dataset') Object.assign(el.dataset, value);
      else if (key === 'doc') docKey(el, value, attrs.title);
      else if (key in el && key !== 'list' && key !== 'type') el[key] = value;
      else el.setAttribute(key, value === true ? '' : value);
    }
  }
  append(el, children);
  return el;
}

// Names the documentation entry of an element and sets its tooltip from that entry, unless a title is given; returns the element.
export function docKey(el, key, title) {
  el.dataset.doc = key;
  if (!title) el.title = tip(key);
  return el;
}

function append(el, children) {
  for (const child of children) {
    if (child === undefined || child === null || child === false) continue;
    if (Array.isArray(child)) append(el, child);
    else el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
}

// Builds an inline SVG icon from a path string on a 12 by 12 grid.
export function icon(d, className) {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 12 12');
  if (className) svg.setAttribute('class', className);
  const path = document.createElementNS(ns, 'path');
  path.setAttribute('d', d);
  svg.append(path);
  return svg;
}

export const ICONS = {
  plus: 'M6 2v8M2 6h8',
  minus: 'M2 6h8',
  up: 'M2.5 7.5L6 4l3.5 3.5',
  down: 'M2.5 4.5L6 8l3.5-3.5',
  chevron: 'M2.5 4.5L6 8l3.5-3.5',
  chevLeft: 'M7.5 2.5L4 6l3.5 3.5',
  chevRight: 'M4.5 2.5L8 6 4.5 9.5',
  fit: 'M1.5 4V1.5H4M8 1.5h2.5V4M10.5 8v2.5H8M4 10.5H1.5V8',
  // Files and sources.
  new: 'M3 1.5h4l2 2v7H3zM7 1.5v2h2M6 5v4M4 7h4',
  folder: 'M1.5 2.5h3l1 1.5h5v5.5h-9z',
  save: 'M2 2h6.5L10 3.5V10H2zM4 2v2.5h4V2M4 10V7h4v3',
  saveScene: 'M4 1.5h5l1.5 1.5v5.5H4zM6 1.5v2h3v-2M2 3.5v7h6.5',
  load: 'M1.5 6h6M5.5 3.5L8 6 5.5 8.5M10.5 2v8',
  importSeq: 'M6 1.5v6M3.5 5L6 7.5 8.5 5M1.5 8.5v2h9v-2',
  clear: 'M3 3l6 6M9 3L3 9',
  probe: 'M7.5 5A2.5 2.5 0 1 1 2.5 5A2.5 2.5 0 1 1 7.5 5ZM6.8 6.8l3.2 3.2',
  extract: 'M6 1v2M6 9v2M1 6h2M9 6h2M8 6A2 2 0 1 1 4 6A2 2 0 1 1 8 6Z',
  list: 'M1.5 3h1M4 3h6.5M1.5 6h1M4 6h6.5M1.5 9h1M4 9h6.5',
  camera: 'M1.5 4h2l1-1.5h3l1 1.5h2v5.5h-9zM7.6 6.8A1.6 1.6 0 1 1 4.4 6.8A1.6 1.6 0 1 1 7.6 6.8Z',
  eyedropper: 'M1.5 10.5l1-2.5 4.5-4.5 1.5 1.5-4.5 4.5zM6.5 2.5l1.2-1.2a1.4 1.4 0 0 1 2 2L8.5 4.5M5.8 2.2l3 3',
  // Editing.
  undo: 'M4 2L1.5 4.5 4 7M1.5 4.5H7a2.75 2.75 0 0 1 0 5.5H5',
  redo: 'M8 2l2.5 2.5L8 7M10.5 4.5H5a2.75 2.75 0 0 0 0 5.5h2',
  check: 'M2 6.5l2.5 2.5L10 3.5',
  eye: 'M1 6s2-3.5 5-3.5S11 6 11 6s-2 3.5-5 3.5S1 6 1 6zM7.2 6A1.2 1.2 0 1 1 4.8 6A1.2 1.2 0 1 1 7.2 6Z',
  eyeOff: 'M1 6s2-3.5 5-3.5S11 6 11 6s-2 3.5-5 3.5S1 6 1 6zM7.2 6A1.2 1.2 0 1 1 4.8 6A1.2 1.2 0 1 1 7.2 6ZM2 10.5l8-9',
  reset: 'M2.5 1.5v3h3M2.9 4.5A3.8 3.8 0 1 1 2.5 7.5',
  // Viewing and playback.
  desqueeze: 'M1.5 6h9M3.5 4L1.5 6l2 2M8.5 4l2 2-2 2M1.5 2v8M10.5 2v8',
  draft: 'M2 10.5h3M2.5 9.5L8.5 3.5l1.5 1.5-6 6H2.5z',
  rolloff: 'M1.5 10.5L5.5 6.5C7.5 4.5 9 3.5 10.5 3.3M1.5 1.5h9',
  first: 'M2.5 2.5v7M9.5 2.5L5 6l4.5 3.5z',
  prev: 'M8.5 2.5L3.5 6l5 3.5z',
  play: 'M3.5 2.5v7L9.5 6z',
  pause: 'M4 2.5v7M8 2.5v7',
  next: 'M3.5 2.5L8.5 6l-5 3.5z',
  last: 'M9.5 2.5v7M2.5 2.5L7 6 2.5 9.5z',
  loop: 'M2.5 6A3.5 3.5 0 0 1 8.5 3.5M9.5 6A3.5 3.5 0 0 1 3.5 8.5M8.5 1.5v2h-2M3.5 10.5v-2h2',
  markIn: 'M5 2H3v8h2M6.5 6h3.5M8 4.5L10 6 8 7.5',
  markOut: 'M7 2h2v8H7M5.5 6H2M4 4.5L2 6l2 1.5',
  settings: 'M1.5 3h9M1.5 6h9M1.5 9h9M4 1.5v3M8 4.5v3M5 7.5v3',
  trash: 'M2 3.5h8M4.5 3.5V2h3v1.5M3 3.5l.5 7h5l.5-7',
  solo: 'M10 6A4 4 0 1 1 2 6A4 4 0 1 1 10 6ZM7.2 6A1.2 1.2 0 1 1 4.8 6A1.2 1.2 0 1 1 7.2 6Z',
};

// Replaces the icon shown in a button, for buttons whose icon follows a state (play and pause).
export function setIcon(btn, name) {
  btn.querySelector('svg')?.remove();
  btn.append(icon(ICONS[name]));
}

// Builds a select element from [value, label] pairs or plain strings.
// attrs may add a doc key or other attributes.
export function select(options, value, onChange, attrs = {}) {
  const el = h('select', { onchange: () => onChange(el.value), ...attrs });
  setOptions(el, options, value);
  return el;
}

// Replaces the options of a select and restores a value.
export function setOptions(el, options, value) {
  el.textContent = '';
  for (const opt of options) {
    const [v, label] = Array.isArray(opt) ? opt : [opt, opt];
    el.append(h('option', { value: v }, label));
  }
  if (value !== undefined) el.value = value;
}

export function button(label, onClick, attrs = {}) {
  return h('button', { class: 'btn', type: 'button', onclick: onClick, ...attrs }, label);
}

// An icon button with its action named in the tooltip; attrs may add classes (cls) or other attributes.
export function iconButton(name, title, onClick, { cls = '', ...attrs } = {}) {
  return h('button', { class: `btn icon flat ${cls}`.trim(), type: 'button', title, onclick: onClick, ...attrs }, icon(ICONS[name]));
}

// attrs may add a doc key or other attributes.
export function checkbox(checked, onChange, title, attrs = {}) {
  return h('input', { type: 'checkbox', checked: !!checked, title, onchange: (e) => onChange(e.target.checked), ...attrs });
}

// Formats a number for a monospace readout.
export function fmt(v, digits = 3) {
  if (typeof v !== 'number' || !Number.isFinite(v)) return String(v);
  const a = Math.abs(v);
  if (a !== 0 && (a >= 1e6 || a < 1e-4)) return v.toExponential(2);
  return Number(v.toFixed(digits)).toString();
}

// Reads and writes small per viewer UI preferences, ignoring storage failures.
export const prefs = {
  get(key, fallback) {
    try {
      const raw = localStorage.getItem('lensed.' + key);
      return raw === null ? fallback : JSON.parse(raw);
    } catch {
      return fallback;
    }
  },
  set(key, value) {
    try { localStorage.setItem('lensed.' + key, JSON.stringify(value)); } catch { /* storage unavailable */ }
  },
};
