// The Render dialog (host/web/export/renderPanel.js) on a small fake document: when app notifications refresh it, and that a refresh keeps text being typed.

import { test as nodeTest } from 'node:test';
import { keepGlobals } from './fakedom.js';
import assert from 'node:assert/strict';

// Every test puts back the globals it sets (document, Node, Element, localStorage), since tests/index.js runs every test file in one process.
const test = (name, fn) => nodeTest(name, async (t) => {
  const restore = keepGlobals(['document', 'Node', 'Element', 'localStorage']);
  try {
    return await fn(t);
  } finally {
    restore();
  }
});

// An element with the parts of the DOM the dialog's builders use.
class FakeNode extends EventTarget {
  constructor(tag, text = '') {
    super();
    this.tagName = String(tag).toUpperCase();
    this.childNodes = [];
    this.parentNode = null;
    this.ownerDocument = fakeDocument;
    this.attributes = {};
    this.dataset = {};
    this.style = { setProperty() {} };
    this.className = '';
    this.value = '';
    this.checked = false;
    this.disabled = false;
    this.title = '';
    this.spellcheck = true;
    this.step = '';
    this.min = '';
    this.max = '';
    this.text = text;
  }

  get classList() {
    const names = () => new Set(this.className.split(/\s+/).filter(Boolean));
    const write = (set) => { this.className = [...set].join(' '); };
    return {
      add: (...c) => { const s = names(); for (const n of c) s.add(n); write(s); },
      remove: (...c) => { const s = names(); for (const n of c) s.delete(n); write(s); },
      toggle: (c, on) => { const s = names(); const want = on ?? !s.has(c); if (want) s.add(c); else s.delete(c); write(s); return want; },
      contains: (c) => names().has(c),
    };
  }

  append(...nodes) {
    for (const n of nodes) {
      const node = typeof n === 'string' ? new FakeNode('#text', n) : n;
      node.parentNode = this;
      this.childNodes.push(node);
    }
  }

  get textContent() {
    return this.text + this.childNodes.map((c) => c.textContent).join('');
  }

  set textContent(value) {
    this.childNodes = [];
    this.text = String(value);
  }

  setAttribute(name, value) { this.attributes[name] = String(value); }
  getAttribute(name) { return this.attributes[name] ?? null; }

  // Only the selector props() uses, [data-doc].
  querySelector() {
    for (const c of this.childNodes) {
      if (c.dataset.doc) return c;
      const found = c.querySelector();
      if (found) return found;
    }
    return null;
  }

  // Every element under this one, this one first.
  all() {
    return [this, ...this.childNodes.flatMap((c) => c.all())];
  }

  focus() { fakeDocument.activeElement = this; }

  blur() {
    if (fakeDocument.activeElement !== this) return;
    fakeDocument.activeElement = null;
    this.dispatchEvent(new Event('blur'));
  }

  get offsetWidth() { return 0; }
  getBoundingClientRect() { return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
}

const fakeDocument = {
  activeElement: null,
  createElement: (tag) => new FakeNode(tag),
  createElementNS: (ns, tag) => new FakeNode(tag),
  createTextNode: (text) => new FakeNode('#text', text),
};

// Sets the globals the dialog reads.
// Each test sets them through build(), and the test wrapper puts the previous ones back.
function installGlobals() {
  globalThis.document = fakeDocument;
  globalThis.Node = FakeNode;
  globalThis.Element = FakeNode;
  Object.defineProperty(globalThis, 'localStorage', { value: { getItem: () => null, setItem() {} }, configurable: true, writable: true });
}

const { buildRenderPanel } = await import('../host/web/export/renderPanel.js');
const { defaultRig } = await import('../core/rig.js');

// An app with the parts the dialog reads; `reads` counts how often a refresh read its ghost list.
function fakeApp() {
  const listeners = [];
  const app = {
    reads: 0,
    rig: defaultRig(),
    plate: null,
    sequence: null,
    error: null,
    get ghosts() { app.reads += 1; return []; },
    on: (fn) => listeners.push(fn),
    emit: (...kinds) => { for (const fn of listeners) fn(new Set(kinds)); },
    status() {},
  };
  return app;
}

function build({ open }) {
  installGlobals();
  const app = fakeApp();
  const panel = new FakeNode('div');
  const state = { open };
  buildRenderPanel(panel, app, { place() {}, close() {}, isOpen: () => state.open });
  const field = (doc) => panel.all().find((el) => el.tagName === 'INPUT' && el.dataset.doc === doc);
  return { app, panel, state, field };
}

// Types text into a field as a person does: focus, then an input event, with no change event yet.
function type(input, text) {
  input.focus();
  input.value = text;
  input.dispatchEvent(new Event('input'));
}

test('a notification does not refresh the closed dialog, and does refresh it while open', () => {
  const { app, state } = build({ open: false });
  app.reads = 0;
  app.emit('rig');
  app.emit('frame', 'emitters', 'plate');
  assert.equal(app.reads, 0);
  state.open = true;
  app.emit('rig');
  assert.ok(app.reads > 0);
});

test('a refresh keeps the text being typed into the output folder and the file name pattern', () => {
  const { app, field } = build({ open: true });
  const pattern = field('render.pattern');
  const folder = field('render.outputDir');
  type(pattern, '{rig}_shot_%04d');
  app.emit('rig');
  app.emit('frame');
  assert.equal(pattern.value, '{rig}_shot_%04d');
  pattern.dispatchEvent(new Event('change'));
  pattern.blur();
  type(folder, 'renders/typed');
  app.emit('emitters');
  assert.equal(folder.value, 'renders/typed');
  assert.equal(pattern.value, '{rig}_shot_%04d');
  folder.dispatchEvent(new Event('change'));
  folder.blur();
  app.emit('plate');
  assert.equal(folder.value, 'renders/typed');
});

test('a refresh fills the frame range of a new sequence, except a frame field being typed in', () => {
  const { app, field } = build({ open: true });
  const first = field('render.first');
  const last = field('render.last');
  app.sequence = { name: 'plate', frames: [10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20] };
  app.emit('plate');
  assert.equal(String(first.value), '10');
  assert.equal(String(last.value), '20');
  type(last, '15');
  app.emit('frame');
  assert.equal(last.value, '15');
  assert.equal(String(first.value), '10');
});
