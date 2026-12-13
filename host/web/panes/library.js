// Lens library: a searchable, filterable list of lenses/ grouped by meta.tags.use then meta.tags.brand, opened from the top bar.
// Rows come from GET /api/lenses, which returns each file with its title and meta, including meta.tags (docs/schema/meta.md, Tag schema).
// Choosing a row hands the entry to the app's loader; the detail strip shows the current rig's meta.
// The Gallery button shows the same entries as a grid of previews, each lens with one source near the top right of the frame (panes/lensPreview.js).
// The lenses of installed lens packs follow in one group per pack, then the user's own lenses under "My lenses" (docs/PACKS.md); each such entry carries `ref`, its reference.
// Install chooses a lens pack zip (the shell's dialog in the desktop app, a file input in a browser) and installs it into the user lens folder; Remove on a pack group removes a pack installed there.
// Packs opens the Lens packs panel (panes/packs.js); a pack lens carries a "pack" badge, and the Pack menu shows the lenses of one pack.
// Install and Packs show only where an API answers, so a page with no API has neither.

import { h, fmt, prefs } from '../ui/dom.js';
import { SURFACE_TYPES } from '../../../core/rig.js';
import { previewUrl, cancelPreviews, PREVIEW_COLS, PREVIEW_ROWS, PREVIEW_VERSION } from './lensPreview.js';
import { openLiveLens, liveLensOpen } from './lensLive.js';
import { sidecar } from '../io/sidecar.js';
import { isNative, openDialog, confirmAction } from '../io/native.js';
import { createPacksPanel } from './packs.js';

// Top level grouping, by meta.tags.use; anything else (a pbrt stub, which carries no tags) lands in "other".
const USE_GROUPS = [
  ['cinema', 'Cinema'],
  ['photo', 'Photo'],
  ['both', 'Cinema and photo'],
  ['other', 'Other'],
];

// Fixed display order for the small, closed vocabularies; anything else sorts after, alphabetically.
const PROJECTION_ORDER = ['spherical', 'anamorphic'];
const KIND_ORDER = ['prime', 'zoom'];
const FORMAT_ORDER = ['16mm', 'super35', 'fullframe', 'apsc', 'mft', 'mediumformat', 'largeformat', '65mm', '1inch'];
const FORMAT_LABELS = {
  '16mm': '16 mm', super35: 'Super 35', fullframe: 'Full frame', apsc: 'APS-C', mft: 'MFT',
  mediumformat: 'Medium format', largeformat: 'Large format', '65mm': '65 mm', '1inch': '1 inch',
};

// Detail strip fields in display order, as [key, label].
// Other meta keys are listed under a closed "more" section, each as a one line summary.
const DETAIL_FIELDS = [
  ['maker', 'maker'],
  ['designer', 'designer'],
  ['year', 'year'],
  ['type', 'type'],
  ['nominalEflMm', 'focal length'],
  ['nominalFNumber', 'f number'],
  ['format', 'format'],
  ['category', 'category'],
  ['status', 'status'],
  ['pack', 'lens pack'],
  ['license', 'license'],
  ['coating', 'coating'],
  ['requires', 'requires'],
  ['source', 'source'],
  ['notes', 'notes'],
];

// Preference key for the collapsed state of the detail strip.
const DETAIL_PREFS_KEY = 'lib.detailCollapsed';

const URL_RE = /https?:\/\/[^\s)]+/g;

// Preference key for the saved filter state (host/web/ui/dom.js prefs, localStorage wrapped in try/catch).
const FILTER_PREFS_KEY = 'lib.filters';

// Preference key for whether the library shows the gallery of previews or the list.
const GALLERY_PREFS_KEY = 'lib.gallery';

// A fresh, empty filter state. `specialty` is the set of specialty chips currently selected (OR within the facet).
function emptyFilters() {
  return { search: '', brand: '', use: '', projection: '', kind: '', format: '', era: '', pack: '', specialty: [], focalMin: '', focalMax: '', maxFNumber: '' };
}

// Surface types the lens needs that the renderer does not support, from meta.requires.
// Types in SURFACE_TYPES of core/rig.js are supported and left out.
export function requiredTypes(meta) {
  const r = meta?.requires;
  const list = Array.isArray(r) ? r.map(String) : (typeof r === 'string' ? [r] : []);
  return list.filter((t) => t && !SURFACE_TYPES.includes(t));
}

function tagsOf(entry) {
  return (entry.meta && typeof entry.meta.tags === 'object' && entry.meta.tags) || {};
}

function useOf(entry) {
  const u = tagsOf(entry).use;
  return USE_GROUPS.some(([key]) => key === u) ? u : 'other';
}

function brandOf(entry) {
  return tagsOf(entry).brand || entry.meta?.maker || '';
}

// Returns "spherical" or "anamorphic" from a projection tag, whether it is a bare string or {type, squeeze}.
function projectionOf(entry) {
  const p = tagsOf(entry).projection;
  if (!p) return '';
  return typeof p === 'object' ? p.type : p;
}

// The part of a format description before its first parenthesis or semicolon.
function shortFormat(text) {
  return String(text || '').split(/[(;]/)[0].trim();
}

function focalText(meta) {
  const parts = [];
  if (typeof meta?.nominalEflMm === 'number') parts.push(`${fmt(meta.nominalEflMm, 1)} mm`);
  if (typeof meta?.nominalFNumber === 'number') parts.push(`f/${fmt(meta.nominalFNumber, 2)}`);
  return parts.join(' ');
}

// Renders text with every URL in it as a link that opens in a new tab.
function linkify(text) {
  const out = [];
  let last = 0;
  const s = String(text);
  for (const m of s.matchAll(URL_RE)) {
    if (m.index > last) out.push(s.slice(last, m.index));
    out.push(h('a', { href: m[0], target: '_blank', rel: 'noopener noreferrer' }, m[0]));
    last = m.index + m[0].length;
  }
  if (last < s.length) out.push(s.slice(last));
  return out;
}

function detailValue(key, value) {
  if (Array.isArray(value)) return value.join(', ');
  if (key === 'pack' && value && typeof value === 'object') return [value.name || value.id, value.version].filter(Boolean).join(' ');
  if (key === 'nominalEflMm' && typeof value === 'number') return `${fmt(value, 2)} mm`;
  if (key === 'nominalFNumber' && typeof value === 'number') return `f/${fmt(value, 2)}`;
  if (value && typeof value === 'object') return summarizeObject(value);
  return String(value);
}

// One line summary of a structured meta value: its name or its scalar fields, never the whole object.
function summarizeObject(value) {
  if (typeof value.name === 'string') return value.name;
  const parts = [];
  for (const [k, v] of Object.entries(value)) {
    if (typeof v === 'number') parts.push(`${k} ${fmt(v, 3)}`);
    else if (typeof v === 'string' && v.length <= 40) parts.push(`${k} ${v}`);
    else if (typeof v === 'boolean') parts.push(`${k} ${v ? 'yes' : 'no'}`);
    if (parts.length === 4) break;
  }
  return parts.length ? parts.join(', ') : `${Object.keys(value).length} fields`;
}

// Returns a comparator over a fixed value order, with anything else sorted after it, alphabetically.
function orderedCompare(order) {
  return (a, b) => {
    const ia = order.indexOf(a);
    const ib = order.indexOf(b);
    if (ia !== -1 || ib !== -1) return (ia === -1 ? order.length : ia) - (ib === -1 ? order.length : ib);
    return String(a).localeCompare(String(b));
  };
}

// Sorts era labels chronologically: "pre-1930" first, then "1930s", "1940s", ... by their leading number.
function eraCompare(a, b) {
  const na = a === 'pre-1930' ? -Infinity : parseInt(a, 10);
  const nb = b === 'pre-1930' ? -Infinity : parseInt(b, 10);
  return na - nb;
}

// The group name of the user's own lenses (MY_LENSES of engine/lensed-library).
export const MY_LENSES = 'My lenses';

// The group a pack or user lens lists under: its pack's name, or "My lenses".
function addedGroupOf(entry) {
  return entry.pack ? String(entry.pack.name || entry.pack.id) : MY_LENSES;
}

// The name of the pack a lens comes from, or an empty string for a lens of no pack.
function packOf(entry) {
  return entry.pack ? String(entry.pack.name || entry.pack.id) : '';
}

// The pack badge of a row or a card, with the pack's name and version as its tooltip.
function packBadge(entry) {
  return h('span', { class: 'lib-tag lib-pack', title: [packOf(entry), entry.pack.version].filter(Boolean).join(' ') }, 'pack');
}

// Creates the library on a top bar button; attach(button) opens the same panel from another button, such as the quick panel's lens name.
// open(entry) loads the entry through the app and resolves when done; status(text, isError) writes the status line.
// Returns {load(), setOffline(text), installPack(file), choosePack(), removePack(pack), packsPanel}.
export function createLibrary(button, app, { open, status = () => {} }) {
  let entries = [];
  let visible = [];
  let cursor = -1;
  let offline = 'Library: serve.py is not reachable, so lenses/ cannot be listed.';
  let loading = null;
  const filters = { ...emptyFilters(), ...prefs.get(FILTER_PREFS_KEY, {}) };
  let gallery = !!prefs.get(GALLERY_PREFS_KEY, false);
  // Gallery cards whose preview has not been asked for, each with the function that asks; a card asks once it scrolls into view.
  const pendingCards = new WeakMap();
  let cardObserver = null;

  const search = h('input', {
    type: 'text',
    class: 'lib-search',
    spellcheck: false,
    placeholder: 'filter by name, maker, type, notes',
    doc: 'library.search',
    value: filters.search,
  });
  const count = h('span', { class: 'num dim' });
  const galleryBtn = h('button', {
    type: 'button',
    class: 'lib-mode',
    doc: 'library.gallery',
    onclick: () => setGallery(!gallery),
  }, 'Gallery');
  // The installed packs of GET /api/packs, for the license line of the detail strip.
  let packList = [];
  const packInput = h('input', { type: 'file', accept: '.zip,application/zip', class: 'hidden', doc: 'library.installPack' });
  packInput.addEventListener('change', () => {
    const file = packInput.files?.[0];
    packInput.value = '';
    if (file) installPack(file);
  });
  const installBtn = h('button', {
    type: 'button',
    class: 'lib-mode hidden',
    doc: 'library.installPack',
    onclick: () => choosePack(),
  }, 'Install');
  const packsPanel = createPacksPanel({ choose: () => choosePack(), remove: (pack) => removePack(pack), status });
  const packsBtn = h('button', {
    type: 'button',
    class: 'lib-mode hidden',
    doc: 'library.packs',
    onclick: () => (packsPanel.isOpen() ? packsPanel.close() : packsPanel.open(packsBtn)),
  }, 'Packs');
  const filterBar = h('div', { class: 'lib-filters' });
  const list = h('div', { class: 'lib-list', role: 'listbox' });
  const detail = h('div', { class: 'lib-detail' });
  const panel = h('div', { class: 'library hidden' },
    h('div', { class: 'lib-head' }, search, count, galleryBtn, installBtn, packsBtn, packInput),
    filterBar,
    list,
    detail,
  );
  document.body.append(panel);

  const isOpen = () => !panel.classList.contains('hidden');
  // The buttons that open the panel, and the one it was last opened from, which it is placed against.
  const anchors = [button];
  let anchor = button;

  // Below the anchor, or above it when the anchor sits low in the window and there is more room above; the gallery is centered in the window.
  function place() {
    if (gallery) {
      panel.style.left = `${Math.round(Math.max(4, (window.innerWidth - panel.offsetWidth) / 2))}px`;
      panel.style.top = '36px';
      panel.style.maxHeight = `${Math.max(200, window.innerHeight - 48)}px`;
      return;
    }
    const r = anchor.getBoundingClientRect();
    const left = Math.min(r.left, window.innerWidth - panel.offsetWidth - 4);
    panel.style.left = `${Math.round(Math.max(4, left))}px`;
    const below = window.innerHeight - r.bottom - 12;
    const above = r.top - 12;
    if (below < 320 && above > below) {
      panel.style.maxHeight = `${Math.max(200, above)}px`;
      panel.style.top = `${Math.round(Math.max(4, r.top - 2 - panel.offsetHeight))}px`;
    } else {
      panel.style.maxHeight = `${Math.max(200, below)}px`;
      panel.style.top = `${Math.round(r.bottom + 2)}px`;
    }
  }

  function show(from = button) {
    anchor.classList.remove('on');
    anchor = from;
    panel.classList.remove('hidden');
    anchor.classList.add('on');
    renderFilters();
    renderList();
    renderDetail();
    place();
    search.focus();
    search.select();
    list.querySelector('.lib-row.current')?.scrollIntoView({ block: 'nearest' });
    // The list is fetched again on every open, so files added to lenses/ show up without a reload.
    if (!loading) load();
  }

  function setGallery(on) {
    gallery = on;
    prefs.set(GALLERY_PREFS_KEY, on);
    cancelPreviews();
    renderList();
    place();
    list.querySelector('.lib-row.current')?.scrollIntoView({ block: 'nearest' });
  }

  function hide() {
    cancelPreviews();
    packsPanel.close();
    panel.classList.add('hidden');
    anchor.classList.remove('on');
  }

  function attach(btn) {
    if (btn !== button) anchors.push(btn);
    btn.addEventListener('click', () => (isOpen() && anchor === btn ? hide() : show(btn)));
  }
  attach(button);
  document.addEventListener('pointerdown', (e) => {
    if (isOpen() && !panel.contains(e.target) && !packsPanel.el.contains(e.target) && !anchors.some((b) => b.contains(e.target)) && !liveLensOpen()) hide();
  });
  window.addEventListener('resize', () => { if (isOpen()) place(); });

  function saveFilters() {
    prefs.set(FILTER_PREFS_KEY, filters);
  }

  function setFilter(key, value) {
    filters[key] = value;
    saveFilters();
    cursor = -1;
    renderFilters();
    renderList();
  }

  function toggleSpecialty(name) {
    const i = filters.specialty.indexOf(name);
    if (i === -1) filters.specialty = [...filters.specialty, name];
    else filters.specialty = filters.specialty.filter((s) => s !== name);
    saveFilters();
    cursor = -1;
    renderFilters();
    renderList();
  }

  search.addEventListener('input', () => {
    filters.search = search.value;
    saveFilters();
    cursor = -1;
    renderList();
  });
  search.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!visible.length) return;
      const step = e.key === 'ArrowDown' ? 1 : -1;
      cursor = cursor < 0 ? (step > 0 ? 0 : visible.length - 1) : (cursor + step + visible.length) % visible.length;
      paintCursor();
    } else if (e.key === 'Enter') {
      const entry = visible[cursor >= 0 ? cursor : 0];
      if (entry) choose(entry);
    }
  });

  // Escape clears the filter text first (while the filter box has focus and has text), then closes the panel.
  // Handled on the document, not just the search box, so Escape closes the panel from any control inside it.
  document.addEventListener('keydown', (e) => {
    if (!isOpen() || e.key !== 'Escape') return;
    if (document.activeElement === search && search.value) {
      search.value = '';
      filters.search = '';
      saveFilters();
      cursor = -1;
      renderList();
    } else {
      hide();
      anchor.focus();
    }
  });

  // The entry for the rig in the editor: same title, and same source when the rig has one.
  function currentEntry() {
    const doc = app.doc;
    if (!doc) return null;
    return entries.find((e) => e.title === doc.name && (e.meta?.source || '') === (doc.meta?.source || ''))
      || entries.find((e) => e.title === doc.name) || null;
  }

  function matchesSearch(entry, words) {
    if (!words.length) return true;
    const m = entry.meta || {};
    const t = tagsOf(entry);
    const hay = [entry.title, entry.name, m.maker, m.type, m.notes, t.brand, t.line].filter(Boolean).join(' ').toLowerCase();
    return words.every((w) => hay.includes(w));
  }

  // The entry's effective focal range in millimeters, a point for a prime: [focalMm, focalMm].
  function focalRangeOf(entry) {
    const t = tagsOf(entry);
    if (t.kind === 'zoom' && Array.isArray(t.focalRangeMm)) return t.focalRangeMm;
    if (Number.isFinite(t.focalMm)) return [t.focalMm, t.focalMm];
    return null;
  }

  // Tests one entry against every active filter other than `exceptKey` (which computes facet counts that narrow the other facets without a selection on this one hiding its own other values), plus the text search always.
  function passesFilters(entry, exceptKey) {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    if (!matchesSearch(entry, words)) return false;
    const t = tagsOf(entry);
    if (exceptKey !== 'brand' && filters.brand && brandOf(entry) !== filters.brand) return false;
    if (exceptKey !== 'use' && filters.use && useOf(entry) !== filters.use) return false;
    if (exceptKey !== 'projection' && filters.projection && projectionOf(entry) !== filters.projection) return false;
    if (exceptKey !== 'kind' && filters.kind && t.kind !== filters.kind) return false;
    if (exceptKey !== 'format' && filters.format && t.format !== filters.format) return false;
    if (exceptKey !== 'era' && filters.era && t.era !== filters.era) return false;
    if (exceptKey !== 'pack' && filters.pack && packOf(entry) !== filters.pack) return false;
    if (exceptKey !== 'specialty' && filters.specialty.length) {
      const has = Array.isArray(t.specialty) && t.specialty.some((s) => filters.specialty.includes(s));
      if (!has) return false;
    }
    if (exceptKey !== 'focal' && (filters.focalMin !== '' || filters.focalMax !== '')) {
      const range = focalRangeOf(entry);
      if (!range) return false;
      const min = filters.focalMin === '' ? -Infinity : Number(filters.focalMin);
      const max = filters.focalMax === '' ? Infinity : Number(filters.focalMax);
      if (range[1] < min || range[0] > max) return false;
    }
    if (exceptKey !== 'maxFNumber' && filters.maxFNumber !== '') {
      const f = t.aperture?.fNumber;
      if (!Number.isFinite(f) || f > Number(filters.maxFNumber)) return false;
    }
    return true;
  }

  // Counts entries by a single valued field (brand, use, projection, kind, format, era), ignoring that field's own filter so every other current value still shows its count.
  function facetCounts(key, valueOf) {
    const counts = new Map();
    for (const entry of entries) {
      if (!passesFilters(entry, key)) continue;
      const v = valueOf(entry);
      if (!v) continue;
      counts.set(v, (counts.get(v) || 0) + 1);
    }
    return counts;
  }

  // Counts entries by specialty, ignoring the specialty filter itself, one count per value a rig's specialty list carries.
  function specialtyCounts() {
    const counts = new Map();
    for (const entry of entries) {
      if (!passesFilters(entry, 'specialty')) continue;
      const list = tagsOf(entry).specialty;
      if (!Array.isArray(list)) continue;
      for (const s of list) counts.set(s, (counts.get(s) || 0) + 1);
    }
    return counts;
  }

  // Builds a <select> bound to filters[key], with an "All" option and one option per facet value with its count.
  function facetSelect(key, label, counts, compare, labelOf = (v) => v) {
    const values = [...counts.keys()].sort(compare);
    const select = h('select', {
      class: 'lib-facet',
      doc: `library.facet.${key}`,
      onchange: (e) => setFilter(key, e.target.value),
    },
      h('option', { value: '' }, `${label} (${[...counts.values()].reduce((a, b) => a + b, 0)})`),
      ...values.map((v) => h('option', { value: v, selected: v === filters[key] }, `${labelOf(v)} (${counts.get(v)})`)),
    );
    return select;
  }

  function hasActiveFilters() {
    const f = filters;
    return !!(f.brand || f.use || f.projection || f.kind || f.format || f.era || f.pack || f.specialty.length || f.focalMin !== '' || f.focalMax !== '' || f.maxFNumber !== '');
  }

  function renderFilters() {
    filterBar.textContent = '';
    if (!entries.length) return;

    const brandSelect = facetSelect('brand', 'Brand', facetCounts('brand', brandOf), (a, b) => a.localeCompare(b));
    const useSelect = facetSelect('use', 'Use', facetCounts('use', useOf), orderedCompare(USE_GROUPS.map(([k]) => k)),
      (v) => USE_GROUPS.find(([k]) => k === v)?.[1] || v);
    const projectionSelect = facetSelect('projection', 'Projection', facetCounts('projection', projectionOf), orderedCompare(PROJECTION_ORDER));
    const kindSelect = facetSelect('kind', 'Kind', facetCounts('kind', (e) => tagsOf(e).kind), orderedCompare(KIND_ORDER));
    const formatSelect = facetSelect('format', 'Format', facetCounts('format', (e) => tagsOf(e).format), orderedCompare(FORMAT_ORDER),
      (v) => FORMAT_LABELS[v] || v);
    const eraSelect = facetSelect('era', 'Era', facetCounts('era', (e) => tagsOf(e).era), eraCompare);
    // The Pack menu shows only while a pack lens is listed, or while it holds a choice.
    const packCounts = facetCounts('pack', packOf);
    const packSelect = packCounts.size || filters.pack ? facetSelect('pack', 'Pack', packCounts, (a, b) => a.toLowerCase().localeCompare(b.toLowerCase())) : '';

    const focalMin = h('input', {
      type: 'number', class: 'lib-num', placeholder: 'min mm', doc: 'library.focalMin', value: filters.focalMin,
      onchange: (e) => setFilter('focalMin', e.target.value),
    });
    const focalMax = h('input', {
      type: 'number', class: 'lib-num', placeholder: 'max mm', doc: 'library.focalMax', value: filters.focalMax,
      onchange: (e) => setFilter('focalMax', e.target.value),
    });
    const maxF = h('input', {
      type: 'number', class: 'lib-num', placeholder: 'max f/', doc: 'library.maxFNumber', step: '0.1', value: filters.maxFNumber,
      onchange: (e) => setFilter('maxFNumber', e.target.value),
    });

    const specialty = specialtyCounts();
    const chips = [...specialty.keys()].sort().map((name) => h('button', {
      class: 'lib-chip' + (filters.specialty.includes(name) ? ' on' : ''),
      type: 'button',
      doc: 'library.facet.specialty',
      onclick: () => toggleSpecialty(name),
    }, `${name} (${specialty.get(name)})`));

    const clear = h('button', {
      class: 'lib-clear',
      type: 'button',
      doc: 'library.clear',
      disabled: !hasActiveFilters(),
      onclick: () => {
        Object.assign(filters, emptyFilters());
        search.value = '';
        saveFilters();
        cursor = -1;
        renderFilters();
        renderList();
      },
    }, 'Clear filters');

    filterBar.append(
      h('div', { class: 'lib-facets' }, brandSelect, useSelect, projectionSelect, kindSelect, formatSelect, eraSelect, packSelect, focalMin, focalMax, maxF, clear),
      chips.length ? h('div', { class: 'lib-chips' }, chips) : '',
    );
  }

  // The entries that pass the filters in the order the list shows them: the built in lenses grouped by use and then by brand, then one group per lens pack by name, then "My lenses".
  function grouped() {
    const shown = entries.filter((e) => passesFilters(e, null));
    const builtin = shown.filter((e) => !e.ref);
    const groups = [];
    for (const [useKey, useLabel] of USE_GROUPS) {
      const inUse = builtin.filter((e) => useOf(e) === useKey);
      if (!inUse.length) continue;
      const brands = [...new Set(inUse.map((e) => brandOf(e) || 'Unknown'))].sort((a, b) => (a === 'Unknown') - (b === 'Unknown') || a.localeCompare(b));
      groups.push({
        useLabel,
        count: inUse.length,
        brands: brands.map((brand) => ({
          brand,
          rows: inUse.filter((e) => (brandOf(e) || 'Unknown') === brand)
            .sort((a, b) => (a.meta?.tags?.year ?? a.meta?.year ?? 1e4) - (b.meta?.tags?.year ?? b.meta?.year ?? 1e4) || a.title.localeCompare(b.title)),
        })),
      });
    }
    const added = shown.filter((e) => e.ref);
    const names = [...new Set(added.map(addedGroupOf))].sort((a, b) => (a === MY_LENSES) - (b === MY_LENSES) || a.toLowerCase().localeCompare(b.toLowerCase()));
    for (const name of names) {
      const rows = added.filter((e) => addedGroupOf(e) === name)
        .sort((a, b) => (focalRangeOf(a)?.[0] ?? a.meta?.nominalEflMm ?? 0) - (focalRangeOf(b)?.[0] ?? b.meta?.nominalEflMm ?? 0) || a.title.localeCompare(b.title));
      const pack = rows.find((e) => e.pack)?.pack || null;
      groups.push({ useLabel: name, count: rows.length, pack, root: rows[0].root, brands: [{ brand: pack ? `${pack.version}` : 'user lens folder', rows }] });
    }
    return { shown, groups };
  }

  function renderList() {
    list.textContent = '';
    panel.classList.toggle('gallery', gallery);
    galleryBtn.classList.toggle('on', gallery);
    cardObserver?.disconnect();
    cardObserver = gallery ? new IntersectionObserver(seen, { root: list, rootMargin: '200px' }) : null;
    if (!entries.length) {
      list.append(h('div', { class: 'lib-empty' }, loading ? 'Listing lenses/' : offline));
      count.textContent = '';
      visible = [];
      return;
    }
    const { shown, groups } = grouped();
    count.textContent = `${shown.length} / ${entries.length}`;
    visible = [];
    const current = currentEntry();
    for (const g of groups) {
      const head = h('div', { class: 'lib-ghead' }, h('span', null, g.useLabel), h('span', { class: 'num dim' }, String(g.count)));
      if (g.pack && g.root === 'user') {
        head.append(h('button', { type: 'button', class: 'lib-mode lib-remove', doc: 'library.removePack', onclick: (e) => { e.stopPropagation(); removePack(g.pack); } }, 'Remove'));
      }
      if (g.pack) head.dataset.pack = g.pack.id;
      const useGroup = h('div', { class: 'lib-group' }, head);
      for (const { brand, rows } of g.brands) {
        useGroup.append(h('div', { class: 'lib-bhead' }, h('span', null, brand), h('span', { class: 'num dim' }, String(rows.length))));
        const grid = gallery ? h('div', { class: 'lib-grid' }) : useGroup;
        for (const entry of rows) {
          visible.push(entry);
          grid.append(gallery ? card(entry, entry === current) : row(entry, entry === current));
        }
        if (gallery) useGroup.append(grid);
      }
      list.append(useGroup);
    }
    if (!shown.length) list.append(h('div', { class: 'lib-empty' }, 'No lens matches the filter.'));
    if (cursor >= visible.length) cursor = -1;
    paintCursor();
  }

  function row(entry, isCurrent) {
    const m = entry.meta || {};
    const needs = requiredTypes(m);
    const name = h('span', { class: 'lib-name' }, entry.title);
    const tags = [];
    if (needs.length) tags.push(h('span', { class: 'lib-tag warn' }, `needs ${needs.join(', ')}`));
    if (entry.error) tags.push(h('span', { class: 'lib-tag warn' }, 'unreadable'));
    if (entry.pack) tags.push(packBadge(entry));
    const title = [
      entry.name,
      needs.length ? `Needs ${needs.join(', ')} surfaces: loads into the editor but does not render.` : '',
      entry.error || '',
    ].filter(Boolean).join('\n');
    const t = tagsOf(entry);
    const year = t.year ?? m.year;
    const el = h('div', {
      class: 'lib-row' + (isCurrent ? ' current' : '') + (needs.length ? ' needs' : ''),
      role: 'option',
      title,
      onclick: () => choose(entry),
    },
      h('span', { class: 'lib-cell lib-namecell' }, name, tags),
      h('span', { class: 'lib-cell' }, brandOf(entry)),
      h('span', { class: 'lib-cell num' }, year != null ? String(year) : ''),
      h('span', { class: 'lib-cell num' }, focalText(m)),
      h('span', { class: 'lib-cell dim', title: m.format || '' }, FORMAT_LABELS[t.format] || shortFormat(m.format)),
    );
    el.dataset.path = entry.path;
    return el;
  }

  // A gallery card: the lens's preview, its name, and its brand and focal length.
  function card(entry, isCurrent) {
    const m = entry.meta || {};
    const needs = requiredTypes(m);
    const img = h('img', { class: 'lib-thumb', alt: '', width: PREVIEW_COLS, height: PREVIEW_ROWS, draggable: false });
    const note = h('span', { class: 'lib-thumbnote' }, needs.length ? `needs ${needs.join(', ')}` : entry.error ? 'unreadable' : '');
    const el = h('div', {
      class: 'lib-row lib-card' + (isCurrent ? ' current' : '') + (needs.length ? ' needs' : ''),
      role: 'option',
      title: [`${entry.name}: click for a live view to move the source in`, entry.error || ''].filter(Boolean).join('\n'),
      onclick: () => {
        cursor = visible.indexOf(entry);
        paintCursor();
        if (needs.length || entry.error) choose(entry);
        else openLiveLens(entry, { onUse: () => choose(entry) });
      },
    },
      h('div', { class: 'lib-thumbbox' }, img, note, entry.pack ? packBadge(entry) : ''),
      h('div', { class: 'lib-name' }, entry.title),
      h('div', { class: 'lib-cardinfo dim' }, [brandOf(entry), focalText(m)].filter(Boolean).join('  ')),
    );
    el.dataset.path = entry.path;
    if (!needs.length && !entry.error) {
      // A stored preview loads as an image when the card nears the view; a missing one is queued at once, in list order, and moves ahead of the queue once its card is in view.
      if (entry.thumb) img.loading = 'lazy';
      else note.textContent = 'queued';
      previewUrl(entry).then((url) => {
        img.src = url;
        note.textContent = '';
      }, (err) => {
        note.textContent = err.message === 'canceled' ? '' : 'no preview';
        note.title = err.message;
      });
      if (!entry.thumb) {
        pendingCards.set(el, () => {
          note.textContent = 'rendering';
          previewUrl(entry, { soon: true }).catch(() => {});
        });
        cardObserver.observe(el);
      }
    }
    return el;
  }

  // Asks for the previews of the cards that scrolled into view.
  function seen(records) {
    for (const r of records) {
      if (!r.isIntersecting) continue;
      cardObserver.unobserve(r.target);
      const ask = pendingCards.get(r.target);
      pendingCards.delete(r.target);
      ask?.();
    }
  }

  function paintCursor() {
    const rows = list.querySelectorAll('.lib-row');
    rows.forEach((el, k) => el.classList.toggle('cursor', k === cursor));
    if (cursor >= 0) rows[cursor]?.scrollIntoView({ block: 'nearest' });
  }

  function renderDetail() {
    detail.textContent = '';
    const doc = app.doc;
    if (!doc) return;
    const collapsed = !!prefs.get(DETAIL_PREFS_KEY, false);
    detail.classList.toggle('collapsed', collapsed);
    const meta = doc.meta && typeof doc.meta === 'object' ? doc.meta : null;
    const toggle = h('span', { class: 'lib-dtoggle dim' }, collapsed ? 'show details' : 'hide details');
    const head = h('div', { class: 'lib-dhead', doc: 'library.details' }, h('span', { class: 'lib-dname' }, doc.name || 'untitled'), toggle);
    head.addEventListener('click', () => {
      prefs.set(DETAIL_PREFS_KEY, !collapsed);
      renderDetail();
    });
    if (meta?.stub) head.append(h('span', { class: 'dim' }, 'meta generated from the pbrt header'));
    detail.append(head);
    if (collapsed) return;
    if (!meta || !Object.keys(meta).length) {
      detail.append(h('div', { class: 'dim' }, 'This rig has no meta.'));
      return;
    }
    const pack = meta?.pack && typeof meta.pack === 'object' ? packList.find((p) => p.id === meta.pack.id && !p.shadowed) : null;
    const row = (grid, key, label) => {
      const v = key === 'license' ? pack?.licenseLine ?? meta.license : meta[key];
      if (v === undefined || v === null || v === '' || (Array.isArray(v) && !v.length)) return;
      const text = detailValue(key, v);
      const cls = key === 'requires' ? 'warn' : key === 'notes' ? 'lib-notes' : '';
      const value = h('span', { class: cls, title: key === 'notes' ? text : '' }, key === 'source' ? linkify(text) : text);
      grid.append(h('label', null, label), value);
    };
    const grid = h('div', { class: 'lib-props' });
    const shown = new Set(['stub', 'tags', 'license']);
    for (const [key, label] of DETAIL_FIELDS) {
      shown.add(key);
      row(grid, key, label);
    }
    detail.append(grid);
    const rest = Object.keys(meta).filter((key) => !shown.has(key));
    if (rest.length) {
      const more = h('div', { class: 'lib-props' });
      for (const key of rest) row(more, key, key);
      detail.append(h('details', { class: 'lib-more' }, h('summary', { class: 'dim' }, `more (${rest.length})`), more));
    }
  }

  // Installs a lens pack zip into the user lens folder, lists the library and the Lens packs panel again, and writes the install summary or the refusal in the status line.
  async function installPack(file) {
    status(`Installing ${file.name}`);
    try {
      const done = await sidecar.installPack(file);
      status(done.replaced ? `${done.summary}, replacing ${done.replaced}` : done.summary);
    } catch (err) {
      status(err.message, true);
      return null;
    }
    await Promise.all([load(), packsPanel.isOpen() ? packsPanel.refresh() : null]);
    return true;
  }

  // Asks for a lens pack zip and installs it: the shell's Open dialog in the desktop app, the zip input in a browser, whose change installs the file.
  // The Install buttons of the library and of the Lens packs panel and the File menu's Install Lens Pack run it.
  async function choosePack() {
    if (!isNative()) {
      packInput.click();
      return null;
    }
    let opened;
    try {
      opened = await openDialog('pack');
    } catch (err) {
      status(err.message, true);
      return null;
    }
    if (!opened) return null;
    return installPack(new File([new Uint8Array(opened.bytes || [])], opened.name, { type: 'application/zip' }));
  }

  // Asks before it removes a lens pack ({id, name, version}, or an id) from the user lens folder, then lists the library and the Lens packs panel again; null when not removed.
  async function removePack(pack) {
    const { id, name, version } = typeof pack === 'string' ? { id: pack } : pack;
    const named = [name || id, version].filter(Boolean).join(' ');
    if (!(await confirmAction('Remove lens pack', `Remove ${named} from the user lens folder?`, 'Remove'))) return null;
    try {
      const done = await sidecar.removePack(id);
      status(done.summary);
    } catch (err) {
      status(err.message, true);
      return null;
    }
    await Promise.all([load(), packsPanel.isOpen() ? packsPanel.refresh() : null]);
    return true;
  }

  async function choose(entry) {
    cursor = visible.indexOf(entry);
    paintCursor();
    await open(entry);
    hide();
    anchor.focus();
  }

  // Opens the lens delta places from the current one in the list's order under the current filters, wrapping at the ends; the first or last when the current lens is not listed.
  async function step(delta) {
    if (!entries.length) await (loading || load());
    const order = grouped().groups.flatMap((g) => g.brands.flatMap((b) => b.rows));
    if (!order.length) return;
    const i = order.indexOf(currentEntry());
    const next = i < 0 ? (delta > 0 ? 0 : order.length - 1) : (i + delta + order.length) % order.length;
    await open(order[next]);
  }

  // The number of the last fetch of the list asked for.
  let loadGen = 0;
  // Fetches the list with meta from serve.py; when several fetches overlap, only the one asked for last is shown.
  async function load() {
    const gen = ++loadGen;
    const mine = (async () => {
      try {
        // The packs are asked for with the listing, for the license line of the detail strip.
        const [json, packs] = await Promise.all([
          sidecar.lensListing(PREVIEW_VERSION),
          sidecar.server ? sidecar.packs().catch(() => ({ packs: [] })) : { packs: [] },
        ]);
        if (gen !== loadGen) return;
        entries = (json.lenses || [])
          .filter((e) => e.kind === 'rig' || e.kind === 'pbrt')
          .map((e) => ({ ...e, title: e.title || e.name, meta: e.meta && typeof e.meta === 'object' ? e.meta : {} }));
        if (!entries.length) offline = 'lenses/ holds no rigs or pbrt files.';
        installBtn.classList.toggle('hidden', !sidecar.server);
        packsBtn.classList.toggle('hidden', !sidecar.server);
        packList = packs.packs || [];
      } catch (err) {
        if (gen !== loadGen) return;
        entries = [];
        offline = `Library: the lens listing failed (${err.message}).`;
      }
    })();
    loading = mine;
    renderFilters();
    renderList();
    await mine;
    if (gen !== loadGen) return;
    loading = null;
    button.disabled = false;
    if (isOpen()) {
      renderFilters();
      renderList();
      renderDetail();
    }
  }

  app.on((kinds) => {
    if (!kinds.has('rig') || !isOpen()) return;
    renderDetail();
    const current = currentEntry();
    list.querySelectorAll('.lib-row').forEach((el) => el.classList.toggle('current', el.dataset.path === current?.path));
  });

  return {
    load,
    attach,
    step,
    installPack,
    choosePack,
    removePack,
    packsPanel,
    current: currentEntry,
    // Opens the panel with `text` as the filter text and every other filter cleared, as the gallery or the list when `view` names one; the saved filters and view stay as they are.
    openFiltered(text, view) {
      Object.assign(filters, emptyFilters(), { search: text });
      search.value = text;
      if (view === 'gallery' || view === 'list') gallery = view === 'gallery';
      cursor = -1;
      show();
    },
    setOffline(text) {
      offline = text;
      entries = [];
      if (isOpen()) renderList();
    },
  };
}
