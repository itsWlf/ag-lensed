// Collapsible property groups, collapsible side columns, and pane splitters.

import { h, icon, ICONS, iconButton, prefs } from './dom.js';
import { tip } from '../docs/index.js';

// Open states of the groups made with remember false, kept for the page's life so a pane that rebuilds its groups keeps them.
const sessionOpen = new Map();

// Creates a collapsible group whose open state is remembered per viewer, or, with remember false, starts at open on every page load and is kept until the page closes.
// key also tags the section with data-group-key, so openGroup(key) below can find it from anywhere in the document.
// Group keys are unique across every pane that calls this (the rig panel and the sources pane), since they double as the localStorage key.
// With `onSwitch`, the header holds a checkbox, the section's switch, which calls onSwitch(checked) and does not open or close the group; setSwitch(checked) sets it.
// The header takes its tooltip from the documentation entry group.<key> (host/web/docs/index.js), and the switch from group.<key>.switch unless switchTitle is given.
// Returns {el, body, setCount(text, title), setSwitch(checked)}.
export function group(key, title, { open = true, remember = true, onSwitch = null, switchTitle = '' } = {}) {
  const isOpen = remember ? prefs.get('group.' + key, open) : (sessionOpen.get(key) ?? open);
  const count = h('span', { class: 'count' });
  const check = onSwitch ? h('input', { type: 'checkbox', class: 'gswitch', title: switchTitle, doc: `group.${key}.switch` }) : null;
  if (check) {
    check.addEventListener('click', (e) => e.stopPropagation());
    check.addEventListener('change', () => onSwitch(check.checked));
  }
  const head = h('div', { class: 'ghead', doc: `group.${key}` }, icon(ICONS.chevron, 'chev'), check, h('span', null, title), count);
  const body = h('div', { class: 'gbody' });
  const el = h('section', { class: 'group' + (isOpen ? '' : ' closed'), dataset: { groupKey: key, remember: String(remember) } }, head, body);
  head.addEventListener('click', () => {
    el.classList.toggle('closed');
    if (remember) prefs.set('group.' + key, !el.classList.contains('closed'));
    else sessionOpen.set(key, !el.classList.contains('closed'));
  });
  const setSwitch = (on) => {
    if (!check) return;
    check.checked = !!on;
    el.classList.toggle('switched-off', !on);
  };
  return { el, body, setCount: (text, title = '') => { count.textContent = text; count.title = title; }, setSwitch };
}

// The event reveal() sends up from an element; a collapsed column that holds the element expands on it (collapsible below).
export const REVEAL_EVENT = 'lensed-reveal';

// Asks every collapsed container of an element to show it again.
export function reveal(el) {
  el?.dispatchEvent(new CustomEvent(REVEAL_EVENT, { bubbles: true }));
}

// Briefly highlights an element with the "flash" class (styles.css).
function flash(el) {
  el.classList.add('flash');
  setTimeout(() => el.classList.remove('flash'), 900);
}

// Shows an element's collapsed column, scrolls the element into view, and briefly highlights it.
export function scrollAndFlash(el) {
  if (!el) return;
  reveal(el);
  el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  flash(el);
}

// Focuses the first focusable control inside an element, if it has one.
export function focusFirstControl(el) {
  el?.querySelector('input, select, button, textarea, [tabindex]')?.focus();
}

// Opens a group by the key given to group() above, shows its column when that is collapsed, scrolls it into view, flashes it, and focuses a control.
// Options: expand, a selector of disclosures (details elements) inside the group to open; focus, a selector of the control to scroll to and focus, else the group's first control is focused.
// Exposed to other panes as app.focusRigGroup (host/web/panes/rigPanel.js), which the quick panel calls to jump from a row's label to its detail (host/web/panes/quickbar.js).
export function openGroup(key, { expand = '', focus = '' } = {}) {
  const el = document.querySelector(`.group[data-group-key="${CSS.escape(key)}"]`);
  if (!el) return null;
  reveal(el);
  el.classList.remove('closed');
  if (sessionOpen.has(key) || el.dataset.remember === 'false') sessionOpen.set(key, true);
  else prefs.set('group.' + key, true);
  if (expand) for (const d of el.querySelectorAll(expand)) d.open = true;
  const target = focus ? el.querySelector(focus) : null;
  if (target) {
    target.scrollIntoView({ block: 'center', behavior: 'smooth' });
    flash(el);
    target.focus({ preventScroll: true });
  } else {
    scrollAndFlash(el);
    focusFirstControl(el.querySelector('.gbody'));
  }
  return el;
}

// Makes a side column collapsible: a chevron at the outer end of its first header collapses it to a thin strip, and the strip brings it back.
// side is "left" or "rig"; the layout grid reads the classes left-collapsed and rig-collapsed (styles.css).
// The choice is saved per viewer.
// A reveal() from inside the column expands it as the strip does.
// Returns set(collapsed).
export function collapsible(layout, side, column, header, label, onChange) {
  const key = `layout.${side}Collapsed`;
  const cls = `${side}-collapsed`;
  const left = side === 'left';
  const set = (on) => {
    layout.classList.toggle(cls, on);
    prefs.set(key, on);
    onChange();
  };
  const collapseBtn = iconButton(left ? 'chevLeft' : 'chevRight', '', () => set(true), { cls: 'col-collapse', doc: left ? 'app.collapseLeft' : 'app.collapseRig' });
  if (left) header.prepend(collapseBtn);
  else header.append(collapseBtn);
  const strip = h('button', { class: 'col-strip', type: 'button', doc: left ? 'app.stripLeft' : 'app.stripRig' },
    icon(ICONS[left ? 'chevRight' : 'chevLeft']), h('span', { class: 'col-strip-label' }, label));
  strip.addEventListener('click', () => set(false));
  column.append(strip);
  column.addEventListener(REVEAL_EVENT, () => {
    if (layout.classList.contains(cls)) set(false);
  });
  layout.classList.toggle(cls, !!prefs.get(key, false));
  return set;
}

// Builds a two column property grid from [label, control] rows.
// A row may be a DOM node to span both columns.
export function props(rows) {
  const grid = h('div', { class: 'props' });
  for (const row of rows) {
    if (!row) continue;
    if (row instanceof Node) {
      grid.append(row);
      continue;
    }
    const [label, control, title] = row;
    // The label shows the tooltip of the control's documentation entry when it has one.
    const docText = control instanceof Element ? tip(control.dataset.doc || control.querySelector('[data-doc]')?.dataset.doc || '') : '';
    grid.append(h('label', { title: title || docText || (typeof label === 'string' ? label : (label.dataset?.text ?? label.textContent)) }, label), control);
  }
  return grid;
}

// Makes a splitter element resize a CSS custom property on a container.
// axis is "x" or "y", invert flips the drag direction for panes anchored on the far side.
export function splitter(el, { container, prop, axis, invert = false, min = 120, max = 2000, key, onResize }) {
  const saved = prefs.get('split.' + key, null);
  if (saved) container.style.setProperty(prop, saved + 'px');
  el.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    el.classList.add('drag');
    const target = el.previousElementSibling && !invert ? el.previousElementSibling : el.nextElementSibling;
    const rect = target.getBoundingClientRect();
    const start = axis === 'x' ? e.clientX : e.clientY;
    const size0 = axis === 'x' ? rect.width : rect.height;
    const move = (ev) => {
      const d = (axis === 'x' ? ev.clientX : ev.clientY) - start;
      const size = Math.max(min, Math.min(max, size0 + (invert ? -d : d)));
      container.style.setProperty(prop, size + 'px');
      prefs.set('split.' + key, size);
      onResize?.();
    };
    const up = () => {
      el.classList.remove('drag');
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', up);
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', up);
  });
}
