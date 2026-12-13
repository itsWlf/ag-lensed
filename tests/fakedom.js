// A small stand in for the browser DOM, enough to build the panes in Node and drive their controls.
// It covers elements, attributes, classes, dataset, text, events that bubble, focus, select values, and simple CSS selectors (tags, ids, classes, attributes, descendant and child combinators, lists).
// tests/index.js loads only *.test.js files, so this module runs only where a test imports it.

import { test } from 'node:test';

class FakeEvent {
  constructor(type, init = {}) {
    this.type = type;
    this.bubbles = !!init.bubbles;
    this.altKey = !!init.altKey;
    this.shiftKey = !!init.shiftKey;
    this.ctrlKey = !!init.ctrlKey;
    this.metaKey = !!init.metaKey;
    this.key = init.key;
    this.detail = init.detail;
    this.defaultPrevented = false;
    this.stopped = false;
    this.target = null;
    for (const k of ['button', 'clientX', 'clientY', 'pointerId']) if (k in init) this[k] = init[k];
  }
  preventDefault() { this.defaultPrevented = true; }
  stopPropagation() { this.stopped = true; }
}

class FakeNode {
  constructor() {
    this.parentNode = null;
    this.childNodes = [];
    this.listeners = new Map();
  }
  get parentElement() { return this.parentNode instanceof FakeElement ? this.parentNode : null; }
  addEventListener(type, fn) {
    if (!this.listeners.has(type)) this.listeners.set(type, []);
    this.listeners.get(type).push(fn);
  }
  removeEventListener(type, fn) {
    const list = this.listeners.get(type);
    if (list) this.listeners.set(type, list.filter((f) => f !== fn));
  }
  dispatchEvent(e) {
    e.target = e.target || this;
    for (let n = this; n; n = e.bubbles ? n.parentNode : null) {
      e.currentTarget = n;
      for (const fn of [...(n.listeners.get(e.type) || [])]) fn.call(n, e);
      if (e.stopped) break;
    }
    return !e.defaultPrevented;
  }
}

class FakeText extends FakeNode {
  constructor(text) {
    super();
    this.nodeType = 3;
    this.data = String(text);
  }
  get textContent() { return this.data; }
  set textContent(v) { this.data = String(v); }
}

const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
const kebab = (s) => s.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());

class FakeClassList {
  constructor(el) { this.el = el; }
  get list() { return this.el.className.split(/\s+/).filter(Boolean); }
  contains(c) { return this.list.includes(c); }
  add(...cs) { this.el.className = [...new Set([...this.list, ...cs])].join(' '); }
  remove(...cs) { this.el.className = this.list.filter((c) => !cs.includes(c)).join(' '); }
  toggle(c, force) {
    const on = force === undefined ? !this.contains(c) : !!force;
    if (on) this.add(c);
    else this.remove(c);
    return on;
  }
}

class FakeElement extends FakeNode {
  constructor(tag) {
    super();
    this.nodeType = 1;
    this.tagName = tag.toUpperCase();
    this.localName = tag.toLowerCase();
    this.attrs = new Map();
    this.dataset = {};
    this.style = { setProperty(k, v) { this[k] = v; } };
    this.className = '';
    this.classList = new FakeClassList(this);
    this._value = '';
    this.checked = false;
    this.disabled = false;
    this.readOnly = false;
    this.spellcheck = true;
    this.open = false;
    this.title = '';
    this.tabIndex = -1;
  }
  get children() { return this.childNodes.filter((n) => n instanceof FakeElement); }
  get firstChild() { return this.childNodes[0] || null; }
  get nextElementSibling() {
    const sib = this.parentNode?.children || [];
    return sib[sib.indexOf(this) + 1] || null;
  }
  get previousElementSibling() {
    const sib = this.parentNode?.children || [];
    return sib[sib.indexOf(this) - 1] || null;
  }
  get id() { return this.getAttribute('id') || ''; }
  set id(v) { this.setAttribute('id', v); }
  get type() { return this.getAttribute('type') || (this.localName === 'input' ? 'text' : ''); }
  set type(v) { this.setAttribute('type', v); }
  get min() { return this.getAttribute('min') ?? ''; }
  set min(v) { this.setAttribute('min', v); }
  get max() { return this.getAttribute('max') ?? ''; }
  set max(v) { this.setAttribute('max', v); }
  get step() { return this.getAttribute('step') ?? ''; }
  set step(v) { this.setAttribute('step', v); }
  get options() { return this.querySelectorAll('option'); }
  get value() {
    if (this.localName === 'select') {
      const opts = this.options;
      const sel = opts.find((o) => o.selected) || opts[0];
      return sel ? sel.value : '';
    }
    if (this.localName === 'option') return this.getAttribute('value') ?? this.textContent;
    return this._value;
  }
  set value(v) {
    if (this.localName === 'select') {
      for (const o of this.options) o.selected = o.value === String(v);
      return;
    }
    if (this.localName === 'option') {
      this.setAttribute('value', v);
      return;
    }
    this._value = String(v);
  }
  get textContent() { return this.childNodes.map((n) => n.textContent).join(''); }
  set textContent(v) {
    for (const n of this.childNodes) n.parentNode = null;
    this.childNodes = [];
    if (v !== '' && v != null) this.append(String(v));
  }
  setAttribute(k, v) {
    if (k.startsWith('data-')) this.dataset[camel(k.slice(5))] = String(v);
    else if (k === 'class') this.className = String(v);
    else this.attrs.set(k, String(v));
  }
  getAttribute(k) {
    if (k.startsWith('data-')) return this.dataset[camel(k.slice(5))] ?? null;
    if (k === 'class') return this.className;
    if (k === 'tabindex') return this.tabIndex >= 0 ? String(this.tabIndex) : (this.attrs.get(k) ?? null);
    return this.attrs.has(k) ? this.attrs.get(k) : null;
  }
  hasAttribute(k) { return this.getAttribute(k) !== null; }
  removeAttribute(k) {
    if (k.startsWith('data-')) delete this.dataset[camel(k.slice(5))];
    else this.attrs.delete(k);
  }
  adopt(n) {
    const node = n instanceof FakeNode ? n : new FakeText(n);
    node.parentNode?.removeChild(node);
    node.parentNode = this;
    return node;
  }
  append(...nodes) { for (const n of nodes) this.childNodes.push(this.adopt(n)); }
  appendChild(n) { this.append(n); return n; }
  prepend(...nodes) { this.childNodes.unshift(...nodes.map((n) => this.adopt(n))); }
  insertBefore(n, ref) {
    const node = this.adopt(n);
    const i = ref ? this.childNodes.indexOf(ref) : -1;
    if (i < 0) this.childNodes.push(node);
    else this.childNodes.splice(i, 0, node);
    return n;
  }
  removeChild(n) {
    this.childNodes = this.childNodes.filter((c) => c !== n);
    n.parentNode = null;
    return n;
  }
  remove() { this.parentNode?.removeChild(this); }
  replaceChildren(...nodes) {
    this.textContent = '';
    this.append(...nodes);
  }
  replaceWith(n) {
    const p = this.parentNode;
    if (!p) return;
    const i = p.childNodes.indexOf(this);
    p.childNodes[i] = p.adopt(n);
    this.parentNode = null;
  }
  contains(n) {
    for (let x = n; x; x = x.parentNode) if (x === this) return true;
    return false;
  }
  descendants() {
    const out = [];
    const walk = (el) => {
      for (const c of el.children) {
        out.push(c);
        walk(c);
      }
    };
    walk(this);
    return out;
  }
  matches(sel) { return parseList(sel).some((chain) => matchChain(this, chain)); }
  closest(sel) {
    for (let x = this; x instanceof FakeElement; x = x.parentNode) if (x.matches(sel)) return x;
    return null;
  }
  querySelectorAll(sel) {
    const chains = parseList(sel);
    return this.descendants().filter((el) => chains.some((c) => matchChain(el, c, this)));
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  focus() {
    doc.activeElement?.dispatchEvent(new FakeEvent('blur'));
    doc.activeElement = this;
    this.dispatchEvent(new FakeEvent('focus'));
  }
  blur() {
    if (doc.activeElement === this) doc.activeElement = doc.body;
  }
  click() { this.dispatchEvent(new FakeEvent('click', { bubbles: true })); }
  select() {}
  scrollIntoView() { this.scrolledIntoView = (this.scrolledIntoView || 0) + 1; }
  getBoundingClientRect() { return { left: 0, top: 0, width: 100, height: 20, right: 100, bottom: 20 }; }
  setPointerCapture() {}
  getContext() { return null; }
}

// One compound selector: tag, id, classes, and attribute tests.
function parseCompound(s) {
  const c = { tag: null, id: null, classes: [], attrs: [] };
  const re = /^([a-zA-Z][\w-]*|\*)|#([\w-]+)|\.([\w-]+)|\[([\w-]+)(?:([~^$*|]?=)"?([^"\]]*)"?)?\]/g;
  let m;
  let used = 0;
  while ((m = re.exec(s)) && m[0]) {
    if (m.index !== used) throw new Error(`fakedom: unsupported selector "${s}"`);
    used += m[0].length;
    if (m[1]) c.tag = m[1] === '*' ? null : m[1].toLowerCase();
    else if (m[2]) c.id = m[2];
    else if (m[3]) c.classes.push(m[3]);
    else c.attrs.push([m[4], m[5], m[6]]);
    re.lastIndex = used;
    if (used === s.length) break;
  }
  if (used !== s.length) throw new Error(`fakedom: unsupported selector "${s}"`);
  return c;
}

// A list of chains; each chain is [compound, combinator, compound, ...] read left to right.
function parseList(sel) {
  return sel.split(',').map((part) => {
    const tokens = part.trim().replace(/\s*>\s*/g, ' > ').split(/\s+/);
    const chain = [];
    for (const t of tokens) {
      if (t === '>') chain.push('>');
      else {
        if (chain.length && chain[chain.length - 1] !== '>') chain.push(' ');
        chain.push(parseCompound(t));
      }
    }
    return chain;
  });
}

function matchCompound(el, c) {
  if (!(el instanceof FakeElement)) return false;
  if (c.tag && el.localName !== c.tag) return false;
  if (c.id && el.id !== c.id) return false;
  for (const k of c.classes) if (!el.classList.contains(k)) return false;
  for (const [name, op, v] of c.attrs) {
    const a = name === 'type' ? el.type : el.getAttribute(name);
    if (a === null || a === undefined) return false;
    if (op === '=' && a !== v) return false;
  }
  return true;
}

// Matches a chain right to left; scope, when given, bounds the ancestors a descendant combinator may climb to.
function matchChain(el, chain, scope = null) {
  const at = (node, i) => {
    if (!matchCompound(node, chain[i])) return false;
    if (i === 0) return true;
    const comb = chain[i - 1];
    if (comb === '>') {
      const p = node.parentNode;
      return p instanceof FakeElement && p !== scope && at(p, i - 2);
    }
    for (let p = node.parentNode; p instanceof FakeElement && p !== scope; p = p.parentNode) if (at(p, i - 2)) return true;
    return false;
  };
  return at(el, chain.length - 1);
}

class FakeDocument extends FakeNode {
  constructor() {
    super();
    this.documentElement = new FakeElement('html');
    this.documentElement.parentNode = this;
    this.body = new FakeElement('body');
    this.documentElement.append(this.body);
    this.activeElement = this.body;
  }
  createElement(tag) { return new FakeElement(tag); }
  createElementNS(_ns, tag) { return new FakeElement(tag); }
  createTextNode(t) { return new FakeText(t); }
  getElementById(id) { return this.documentElement.querySelector(`#${id}`); }
  querySelector(sel) { return this.documentElement.querySelector(sel); }
  querySelectorAll(sel) { return this.documentElement.querySelectorAll(sel); }
}

let doc = null;

// The globals installFakeDom sets; tests/index.js runs every test file in one process, so each is put back when its test ends (fakeDomTest).
export const FAKE_DOM_GLOBALS = ['document', 'Node', 'Element', 'HTMLElement', 'HTMLInputElement', 'HTMLSelectElement', 'HTMLTextAreaElement', 'CustomEvent', 'CSS', 'localStorage'];

// The globals any test of tests/ sets, with their descriptors as they were when this module loaded, before any test ran; tests/zz_globals.test.js checks each is back after the other files' tests.
export const WATCHED_GLOBALS = [...FAKE_DOM_GLOBALS, 'fetch', 'Worker', 'window', 'requestAnimationFrame', 'ResizeObserver'];
export const ORIGINAL_GLOBALS = new Map(WATCHED_GLOBALS.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]));

// Saves the property descriptors of globals by name and returns a function that puts them back, deleting a name that had none.
export function keepGlobals(names) {
  const saved = names.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  return () => {
    for (const [name, desc] of saved) {
      if (desc) Object.defineProperty(globalThis, name, desc);
      else delete globalThis[name];
    }
  };
}

// Sets globals by name for the length of a test and returns the function that puts the previous ones back.
export function swapGlobals(values) {
  const restore = keepGlobals(Object.keys(values));
  for (const [name, value] of Object.entries(values)) Object.defineProperty(globalThis, name, { value, configurable: true, writable: true, enumerable: false });
  return restore;
}

// Installs a fresh document on globalThis, with the globals the panes read; returns it.
// Call it inside a test that fakeDomTest runs, which puts the globals back when the test ends.
export function installFakeDom() {
  doc = new FakeDocument();
  const store = new Map();
  swapGlobals({
    document: doc,
    Node: FakeNode,
    Element: FakeElement,
    HTMLElement: FakeElement,
    HTMLInputElement: FakeElement,
    HTMLSelectElement: FakeElement,
    HTMLTextAreaElement: FakeElement,
    CustomEvent: FakeEvent,
    CSS: { escape: (s) => String(s) },
    localStorage: {
      getItem: (k) => (store.has(k) ? store.get(k) : null),
      setItem: (k, v) => store.set(k, String(v)),
      removeItem: (k) => store.delete(k),
      clear: () => store.clear(),
    },
  });
  return doc;
}

// Runs a test with the stand in DOM: installs it before the test body and puts every global it set back after, also when the test fails.
// The body's own promise callbacks (a preset file read, for instance) run before the globals go back, since the restore waits for the next turn of the event loop.
export function fakeDomTest(name, fn) {
  return test(name, async (t) => {
    const restore = keepGlobals(FAKE_DOM_GLOBALS);
    try {
      installFakeDom();
      return await fn(t);
    } finally {
      await new Promise((r) => setImmediate(r));
      restore();
    }
  });
}

// Sends an event of a type from an element, bubbling, with optional fields such as altKey.
export function fire(el, type, init = {}) {
  return el.dispatchEvent(new FakeEvent(type, { bubbles: true, ...init }));
}

// Sets a select's value and sends its change event, as a user's choice does.
export function choose(selectEl, value) {
  selectEl.value = value;
  if (selectEl.value !== String(value)) throw new Error(`fakedom: no option ${value}`);
  fire(selectEl, 'change');
}
