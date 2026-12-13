// Draggable numeric field.
// Drag horizontally to change the value, click without dragging to type, arrow keys to step.
// Shift multiplies the step by 10, Ctrl or Alt divides it by 10.

import { fmt, docKey } from './dom.js';

const DRAG_THRESHOLD = 3;
// Pixels of drag per rung of a ladder.
const LADDER_PX = 8;
// Rungs an arrow key moves on a ladder with Shift held.
const LADDER_SHIFT_RUNGS = 3;

// The fractional position of v on a rising ladder of positive values, interpolated in log between rungs and held at the ends.
export function ladderIndex(ladder, v) {
  if (!(v > ladder[0])) return 0;
  const last = ladder.length - 1;
  if (v >= ladder[last]) return last;
  let i = 0;
  while (ladder[i + 1] < v) i++;
  return i + Math.log(v / ladder[i]) / Math.log(ladder[i + 1] / ladder[i]);
}

// Options: value, step (per pixel), min, max, integer, log (scrub multiplicatively), ladder (a rising list of positive values that dragging and the arrow keys move along, while typing takes any value), digits (display), format (a function from value to display text, in place of digits), keywords (typed strings accepted as values, for example "auto"), fallback, title, doc (the documentation entry, host/web/docs/index.js), readonly, onChange.
// onChange(value, final) is called on every change, and final is true at the end of a drag or a typed commit; when it returns false the field goes back to its previous value.
export function scrub(opts) {
  const o = { step: 0.01, digits: 4, keywords: [], ...opts };
  const el = document.createElement('input');
  el.type = 'text';
  el.className = 'scrub';
  el.readOnly = true;
  el.spellcheck = false;
  if (o.title) el.title = o.title;
  if (o.doc) docKey(el, o.doc, o.title);
  // The range and step, read by tools/doccheck.mjs for the reference tables.
  if (o.min !== undefined) el.dataset.min = o.min;
  if (o.max !== undefined) el.dataset.max = o.max;
  if (o.readonly) el.classList.add('readonly');

  let value = o.value;
  let editing = false;
  let drag = null;

  const show = () => {
    el.value = typeof value === 'number' ? (o.format ? o.format(value) : fmt(value, o.digits)) : String(value ?? '');
  };

  const clamp = (v) => {
    if (o.integer) v = Math.round(v);
    if (o.min !== undefined) v = Math.max(o.min, v);
    if (o.max !== undefined) v = Math.min(o.max, v);
    return v;
  };

  const modifier = (e) => (e.shiftKey ? 10 : (e.ctrlKey || e.altKey) ? 0.1 : 1);

  const stepFrom = (start, amount) => {
    if (o.log) {
      const base = start === 0 ? (o.min > 0 ? o.min : 1e-6) : start;
      return base * Math.pow(10, amount * 0.01);
    }
    return start + amount * o.step;
  };

  // A change onChange refuses (returns false) leaves the field at its previous value.
  const commit = (v, final) => {
    v = clamp(v);
    if (v === value && !final) return;
    const previous = value;
    value = v;
    show();
    if (o.onChange?.(v, final) === false) {
      value = previous;
      show();
    }
  };

  el.addEventListener('mousedown', (e) => {
    if (!editing) e.preventDefault();
  });

  el.addEventListener('pointerdown', (e) => {
    if (editing || o.readonly || e.button !== 0) return;
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    drag = { x: e.clientX, start: typeof value === 'number' ? value : (o.fallback ?? 0), moved: false };
  });

  el.addEventListener('pointermove', (e) => {
    if (!drag) return;
    const dx = e.clientX - drag.x;
    if (!drag.moved && Math.abs(dx) < DRAG_THRESHOLD) return;
    if (!drag.moved) {
      drag.moved = true;
      drag.x = e.clientX;
      el.classList.add('drag');
      document.body.style.cursor = 'ew-resize';
      return;
    }
    if (o.ladder) {
      const at = Math.round(ladderIndex(o.ladder, drag.start) + (dx * modifier(e)) / LADDER_PX);
      commit(o.ladder[Math.max(0, Math.min(o.ladder.length - 1, at))], false);
      return;
    }
    commit(stepFrom(drag.start, dx * modifier(e)), false);
  });

  const endDrag = (e) => {
    if (!drag) return;
    const moved = drag.moved;
    drag = null;
    el.classList.remove('drag');
    document.body.style.cursor = '';
    if (e.type === 'pointercancel') return;
    if (moved) o.onChange?.(value, true);
    else startEdit();
  };
  el.addEventListener('pointerup', endDrag);
  el.addEventListener('pointercancel', endDrag);

  const startEdit = () => {
    if (o.readonly) return;
    editing = true;
    el.readOnly = false;
    el.classList.add('editing');
    el.focus();
    el.select();
  };

  const endEdit = (accept) => {
    if (!editing) return;
    editing = false;
    el.readOnly = true;
    el.classList.remove('editing');
    if (accept) {
      const text = el.value.trim();
      if (o.keywords.includes(text)) {
        value = text;
        show();
        o.onChange?.(text, true);
        return;
      }
      const v = parseNumber(text);
      if (v === null) {
        el.classList.add('invalid');
        setTimeout(() => el.classList.remove('invalid'), 600);
      } else {
        commit(v, true);
        return;
      }
    }
    show();
  };

  el.addEventListener('keydown', (e) => {
    if (editing) {
      if (e.key === 'Enter') { endEdit(true); el.blur(); }
      else if (e.key === 'Escape') { endEdit(false); el.blur(); }
      else if (e.key === 'Tab') endEdit(true);
      return;
    }
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      e.preventDefault();
      const sign = e.key === 'ArrowUp' ? 1 : -1;
      const start = typeof value === 'number' ? value : (o.fallback ?? 0);
      if (o.ladder) {
        // A value between rungs moves to the rung above or below it first.
        const at = ladderIndex(o.ladder, start);
        const rungs = e.shiftKey ? LADDER_SHIFT_RUNGS : 1;
        const next = sign > 0 ? Math.floor(at + 1e-9) + rungs : Math.ceil(at - 1e-9) - rungs;
        commit(o.ladder[Math.max(0, Math.min(o.ladder.length - 1, next))], true);
        return;
      }
      const unit = o.integer ? 1 : (o.log ? 0 : o.step * 10);
      const next = o.log ? stepFrom(start, sign * 10 * modifier(e)) : start + sign * unit * modifier(e);
      commit(next, true);
    } else if (e.key === 'Enter') {
      startEdit();
    }
  });
  el.addEventListener('blur', () => endEdit(true));

  show();

  return {
    el,
    get value() { return value; },
    set(v) {
      if (editing || drag) return;
      value = v;
      show();
    },
  };
}

// Parses a typed value: plain numbers, exponent notation, and simple arithmetic on numbers.
function parseNumber(text) {
  if (text === '') return null;
  const n = Number(text);
  if (Number.isFinite(n)) return n;
  if (!/^[\d.eE+\-*/() ]+$/.test(text)) return null;
  try {
    const r = Function('"use strict"; return (' + text + ');')();
    return typeof r === 'number' && Number.isFinite(r) ? r : null;
  } catch {
    return null;
  }
}
