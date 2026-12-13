// Documentation view: the prose pages, a reference of every control built from the documentation text and host/web/docs/controls.json, and a search over both.
// Used by docs.html on its own and by the in-app overlay (openDocs below).

import { PARTS, DOCS, partOf } from './index.js';
import { PAGES } from './pages.js';
import { defaultRig, normalizeRig } from '../../../core/rig.js';

let controlsPromise = null;
function loadControls() {
  controlsPromise ??= fetch(new URL('./controls.json', import.meta.url)).then((r) => (r.ok ? r.json() : {})).catch(() => ({}));
  return controlsPromise;
}

const DEFAULTS = (() => {
  try {
    return normalizeRig(defaultRig());
  } catch {
    return defaultRig();
  }
})();

function esc(s) {
  return String(s ?? '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
}

// Returns the default of a rig path doc key from the default rig, with [] read as the first element, or '' when the key is not a rig path.
function defaultOf(key) {
  let o = DEFAULTS;
  for (const part of key.replace(/\[\]/g, '.0').split('.')) {
    if (o == null || typeof o !== 'object' || !(part in o)) return '';
    o = o[part];
  }
  if (o == null) return '';
  if (typeof o === 'boolean') return o ? 'on' : 'off';
  if (typeof o === 'object') return Array.isArray(o) && o.length && o.every((v) => typeof v === 'number') ? o.join(', ') : '';
  return String(o);
}

function rangeOf(c) {
  if (!c) return '';
  if (c.options) return c.options.join(', ');
  if (c.min !== undefined && c.max !== undefined) return `${c.min} to ${c.max}`;
  if (c.min !== undefined) return `${c.min} or more`;
  if (c.max !== undefined) return `up to ${c.max}`;
  return '';
}

// Returns a name made from the last part of a doc key, for a control that shows no label of its own (an icon button, a row repeated per item): ghosts.allOn reads "all on", ghosts.overrides[].gain reads "gain".
function nameFromKey(key) {
  const last = key.replace(/\[\]/g, '').split('.').filter(Boolean).pop() || key;
  return last.replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/Mm$/, ' (mm)').toLowerCase();
}

// Returns the name a control is listed under: its label, unless it has none or the label belongs to one item of a repeated row.
function nameOf(key, c) {
  if (!c?.label || c.label === key || (key.includes('[]') && /\d/.test(c.label))) return nameFromKey(key);
  return c.label;
}

const anchor = (key) => 'k-' + key.replace(/[^a-zA-Z0-9]+/g, '-');

// Builds the search index: one entry per control and one per page section.
function buildIndex(controls) {
  const entries = [];
  for (const [key, text] of Object.entries(DOCS)) {
    if (key.endsWith('.switch')) continue;
    const c = controls[key] || {};
    const part = PARTS.find((p) => p.id === partOf(key));
    const groupTitle = c.group ? controls[`group.${c.group}`]?.label : '';
    entries.push({ kind: 'control', key, label: nameOf(key, c), text, where: [part?.title, groupTitle].filter(Boolean).join(' / '), target: key });
  }
  for (const page of PAGES) {
    const div = document.createElement('div');
    div.innerHTML = page.html;
    let title = page.title;
    let id = page.id;
    let body = [];
    const flush = () => { if (body.length) entries.push({ kind: 'page', key: id, label: title, text: body.join(' '), where: page.title, target: id }); };
    for (const el of div.children) {
      if (el.tagName === 'H2') {
        flush();
        title = el.textContent;
        id = el.id || `${page.id}-${el.textContent.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`;
        body = [];
      } else if (el.tagName !== 'H1') body.push(el.textContent);
    }
    flush();
  }
  return entries;
}

// Returns the entries that hold every word of the query, best matches first: label, then key, then text.
function search(index, query) {
  const q = query.toLowerCase();
  const words = q.split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  const scored = [];
  for (const e of index) {
    const label = e.label.toLowerCase();
    const key = e.key.toLowerCase();
    const hay = `${label} ${key} ${e.text.toLowerCase()} ${e.where.toLowerCase()}`;
    if (!words.every((w) => hay.includes(w))) continue;
    let score = 0;
    for (const w of words) score += label.includes(w) ? 4 : key.includes(w) ? 2 : 1;
    if (label === q) score += 10;
    if (e.kind === 'page') score += 1;
    scored.push([score, e]);
  }
  return scored.sort((a, b) => b[0] - a[0]).map(([, e]) => e);
}

// Gives each h2 of a page an id the search results and links can point at.
function withSectionIds(page) {
  return page.html.replace(/<h2>([^<]*)<\/h2>/g, (m, t) => `<h2 id="${page.id}-${t.toLowerCase().replace(/[^a-z0-9]+/g, '-')}">${t}</h2>`);
}

function referenceHtml(part, controls) {
  const keys = Object.keys(part.text);
  const ordered = [...Object.keys(controls).filter((k) => k in part.text), ...keys.filter((k) => !(k in controls))];
  const groups = new Map([['', []]]);
  for (const key of ordered) {
    if (key.endsWith('.switch')) continue;
    if (key.startsWith('group.')) {
      const g = key.slice(6);
      if (!groups.has(g)) groups.set(g, []);
      continue;
    }
    const g = controls[key]?.group ?? '';
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g).push(key);
  }
  let html = `<h1>${esc(part.title)}</h1>`;
  for (const [g, rows] of groups) {
    const gkey = `group.${g}`;
    if (g) html += `<h2 id="${anchor(gkey)}">${esc(controls[gkey]?.label || g)}</h2>${DOCS[gkey] ? `<p>${esc(DOCS[gkey])}</p>` : ''}`;
    const switchKey = `${gkey}.switch`;
    const list = g && DOCS[switchKey] ? [switchKey, ...rows] : rows;
    if (!list.length) continue;
    html += '<table class="dref"><tr><th>Control</th><th>What it does</th><th>Default</th><th>Range or choices</th></tr>';
    for (const key of list) {
      const c = controls[key];
      const label = key === switchKey ? 'On and off' : nameOf(key, c);
      html += `<tr id="${anchor(key)}"><td class="k">${esc(label)}<div class="key">${esc(key)}</div></td><td>${esc(DOCS[key] || '')}</td><td class="n">${esc(defaultOf(key))}</td><td class="n">${esc(rangeOf(c))}</td></tr>`;
    }
    html += '</table>';
  }
  return html;
}

// Mounts the documentation into `root` and returns { show(target), focusSearch() }, target being a page id, a section id, a part id, or a doc key.
export async function mountDocs(root, { onClose = null } = {}) {
  const controls = await loadControls();
  const index = buildIndex(controls);
  root.classList.add('docsview');
  root.innerHTML = `
    <nav class="dnav">
      ${onClose ? '<button type="button" class="btn flat dclose" title="Closes the documentation (Escape)">Close</button>' : '<a class="dback" href="index.html">Back to Lensed</a>'}
      <input type="search" class="dsearch" placeholder="Search every control and page" spellcheck="false">
      <div class="dlinks"></div>
    </nav>
    <div class="dcontent"><div class="dpage"></div></div>`;
  const links = root.querySelector('.dlinks');
  const page = root.querySelector('.dpage');
  const content = root.querySelector('.dcontent');
  const input = root.querySelector('.dsearch');
  root.querySelector('.dclose')?.addEventListener('click', onClose);

  const items = [...PAGES.map((p) => [p.id, p.title]), ['-', 'Reference'], ...PARTS.map((p) => [p.id, p.title])];
  for (const [id, title] of items) {
    if (id === '-') {
      const head = document.createElement('div');
      head.className = 'dhead';
      head.textContent = title;
      links.append(head);
      continue;
    }
    const a = document.createElement('a');
    a.href = `#${id}`;
    a.textContent = title;
    a.dataset.id = id;
    a.addEventListener('click', (e) => { e.preventDefault(); show(id); });
    links.append(a);
  }

  let current = null;
  function render(id) {
    if (id === current) return;
    current = id;
    const p = PAGES.find((x) => x.id === id);
    const part = PARTS.find((x) => x.id === id);
    page.innerHTML = p ? withSectionIds(p) : part ? referenceHtml(part, controls) : '';
    content.scrollTop = 0;
    for (const a of links.querySelectorAll('a')) a.classList.toggle('on', a.dataset.id === id);
  }

  function flash(el) {
    el.scrollIntoView({ block: 'center' });
    el.classList.add('flash');
    setTimeout(() => el.classList.remove('flash'), 1200);
  }

  function show(target) {
    input.value = '';
    if (!target) target = PAGES[0].id;
    if (target in DOCS) {
      render(partOf(target));
      const el = page.querySelector(`#${anchor(target)}`);
      if (el) flash(el);
      return;
    }
    const pageId = PAGES.find((p) => target === p.id || target.startsWith(p.id + '-'))?.id;
    render(pageId || target);
    const el = page.querySelector(`#${CSS.escape(target)}`);
    if (el && target !== pageId) el.scrollIntoView({ block: 'start' });
  }

  function showResults(query) {
    current = null;
    const hits = search(index, query);
    page.innerHTML = `<h1>${hits.length} result${hits.length === 1 ? '' : 's'} for "${esc(query)}"</h1>` + hits.slice(0, 200).map((e) =>
      `<a class="dhit" href="#${esc(e.target)}" data-target="${esc(e.target)}"><span class="dhl">${esc(e.label)}</span><span class="dhw">${esc(e.where)}</span><span class="dht">${esc(e.text.slice(0, 240))}</span></a>`).join('');
    for (const a of page.querySelectorAll('.dhit')) a.addEventListener('click', (ev) => { ev.preventDefault(); show(a.dataset.target); });
  }

  input.addEventListener('input', () => (input.value.trim() ? showResults(input.value.trim()) : show(PAGES[0].id)));
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') page.querySelector('.dhit')?.click();
  });
  return { show, focusSearch: () => input.focus() };
}

let overlay = null;

// Opens the documentation over the app at a target (a page id, a part id, or a doc key); Escape or Close shuts it.
export async function openDocs(target) {
  if (!overlay) {
    const el = document.createElement('div');
    el.className = 'docsoverlay';
    el.tabIndex = -1;
    document.body.append(el);
    const close = () => el.classList.add('hidden');
    const view = await mountDocs(el, { onClose: close });
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        close();
      }
    });
    overlay = { el, view };
  }
  overlay.el.classList.remove('hidden');
  overlay.view.show(target);
  if (!target || !(target in DOCS)) overlay.view.focusSearch();
  else overlay.el.focus();
}

// Returns true while the overlay is open.
export function docsOpen() {
  return !!overlay && !overlay.el.classList.contains('hidden');
}
