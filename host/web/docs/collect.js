// Collects every control on the page with its doc key, label, kind, range, options, and place, for tools/doccheck.mjs.
// Runs in the page; opens every group and the Render and Library panels first so their controls exist.

// Controls must carry a doc key; any other element that names one (a table, a readout, an indicator) is collected too.
const CONTROLS = 'button, input, select, textarea, [role=button], .ghead, [data-doc]';

function wait(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

// Returns the label a control shows or is shown beside.
// Returns the text of an element without its cost tags (ui/costs.js).
function textOf(el) {
  const copy = el.cloneNode(true);
  for (const c of copy.querySelectorAll('.cost, .count')) c.remove();
  return copy.textContent.trim();
}

function labelOf(el) {
  if (el.classList.contains('ghead')) return textOf(el.querySelector('span') ?? el);
  const prev = el.previousElementSibling;
  if (prev && prev.tagName === 'LABEL' && el.parentElement?.classList.contains('props')) return textOf(prev);
  const wrap = el.closest('label');
  if (wrap) return textOf(wrap);
  if (el.getAttribute('aria-label')) return el.getAttribute('aria-label');
  if (el.tagName === 'BUTTON') return textOf(el);
  if (el.tagName === 'INPUT' && (el.type === 'checkbox' || el.type === 'radio')) {
    const next = el.nextSibling;
    if (next && next.textContent.trim()) return next.textContent.trim();
  }
  return el.placeholder || '';
}

function kindOf(el) {
  if (el.classList.contains('ghead')) return 'group';
  if (el.tagName === 'SELECT') return 'menu';
  if (el.tagName === 'TEXTAREA') return 'text';
  if (el.tagName === 'INPUT') {
    if (el.classList.contains('scrub')) return 'number';
    if (el.type === 'checkbox') return 'switch';
    if (el.type === 'range') return 'slider';
    if (el.type === 'color') return 'color';
    if (el.type === 'file') return 'file';
    return el.type === 'number' ? 'number' : 'text';
  }
  return 'button';
}

// Returns a short path that finds a control without a doc key: its pane, group, and label or id.
function whereOf(el) {
  const pane = el.closest('.pane, dialog, [role=dialog], .modal, header')?.id || el.closest('.pane, dialog, [role=dialog], .modal, header')?.className || 'page';
  const group = el.closest('.group')?.dataset.groupKey || '';
  return [pane, group, el.id || labelOf(el) || el.title || el.className].filter(Boolean).join(' / ');
}

function snapshot(into, missing, scope) {
  for (const el of document.querySelectorAll(CONTROLS)) {
    if (el.matches('.ghead') === false && el.closest('.ghead') && el.type !== 'checkbox') continue;
    const key = el.dataset.doc;
    const groupEl = el.classList.contains('ghead') ? el.parentElement?.parentElement?.closest('.group') : el.closest('.group');
    if (!key) {
      missing.add(whereOf(el));
      continue;
    }
    if (into[key]) continue;
    const entry = {
      label: labelOf(el),
      kind: kindOf(el),
      scope,
      pane: el.closest('.pane')?.id || scope,
      group: groupEl?.dataset.groupKey || null,
    };
    if (el.dataset.min !== undefined) entry.min = Number(el.dataset.min);
    if (el.dataset.max !== undefined) entry.max = Number(el.dataset.max);
    if (el.min !== undefined && el.min !== '' && entry.min === undefined && el.type === 'range') entry.min = Number(el.min);
    if (el.max !== undefined && el.max !== '' && entry.max === undefined && el.type === 'range') entry.max = Number(el.max);
    if (el.tagName === 'SELECT') entry.options = [...el.options].map((o) => o.textContent.trim());
    into[key] = entry;
  }
}

// Sets a select by its doc key (the nth one on the page) to a value and fires its change.
function choose(key, value, nth = 0) {
  const el = document.querySelectorAll(`select[data-doc="${key}"]`)[nth];
  if (!el || ![...el.options].some((o) => o.value === value)) return false;
  el.value = value;
  el.dispatchEvent(new Event('change', { bubbles: true }));
  return true;
}

function press(key) {
  document.querySelector(`button[data-doc="${key}"], input[data-doc="${key}"]`)?.click();
}

// Drives the rig panel through the states that build other controls: each surface type, glass kind, and the quarter wave coating on the selected first surface, own walls, a sensor plate, and a fixed active area; then restores the rig.
async function rigStates(controls, missing) {
  const app = window.lensed;
  if (!app?.doc) return;
  const saved = structuredClone(app.doc);
  const step = async (fn) => {
    fn();
    await wait(250);
    for (const g of document.querySelectorAll('.group.closed')) g.classList.remove('closed');
    snapshot(controls, missing, 'rig');
  };
  // The first surface that is not the stop, since a rig must keep exactly one stop.
  const k = Math.max(0, app.doc.lens.surfaces.findIndex((x) => x.type !== 'stop'));
  app.setView({ selSurface: k });
  for (const type of ['asphere', 'cylinder', 'biconic', 'flat', 'sphere']) {
    await step(() => { choose('lens.surfaces[].type', type, k); app.setView({ selSurface: k }); });
  }
  for (const glass of ['__nv', '__sellmeier']) {
    await step(() => { choose('lens.surfaces[].glass', glass, k); app.setView({ selSurface: k }); });
  }
  await step(() => { choose('lens.surfaces[].coating', 'quarterwave', k); app.setView({ selSurface: k }); });
  await step(() => press('rig.walls.add'));
  await step(() => press('rig.stack.add'));
  await step(() => { press('rig.sensor.activeArea.widthAuto'); press('rig.sensor.activeArea.heightAuto'); });
  app.replaceDoc(saved);
  await wait(250);
}

// With the sidecar on, reads the USD fixture stage, so the light rows of the sources pane exist.
async function usdState(controls, missing) {
  const app = window.lensed;
  const saved = app?.doc ? structuredClone(app.doc) : null;
  if (!choose('sources.mode', 'usd')) return;
  await wait(300);
  const path = document.querySelector('input[data-doc="sources.usd.path"]');
  if (!path) return;
  path.value = 'tests/fixtures/usd/street_night.usda';
  path.dispatchEvent(new Event('input', { bubbles: true }));
  path.dispatchEvent(new Event('change', { bubbles: true }));
  press('src.input.usdScan');
  await wait(3000);
  press('src.input.usdExtract');
  await wait(3000);
  snapshot(controls, missing, 'usd');
  if (saved) app.replaceDoc(saved);
  await wait(300);
}

// Opens everything that hides controls, collects, and returns { controls: { key: entry }, missing: [where] }.
export async function collect() {
  const controls = {};
  const missing = new Set();
  for (const g of document.querySelectorAll('.group.closed')) g.classList.remove('closed');
  await wait(300);
  snapshot(controls, missing, 'main');

  await rigStates(controls, missing);
  await usdState(controls, missing);

  const panels = [['render', '#cmd-render'], ['library', '#lens-library']];
  for (const [scope, sel] of panels) {
    const btn = document.querySelector(sel);
    if (!btn) continue;
    btn.click();
    await wait(1500);
    for (const g of document.querySelectorAll('.group.closed')) g.classList.remove('closed');
    snapshot(controls, missing, scope);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await wait(500);
  }
  return { controls, missing: [...missing].sort() };
}
