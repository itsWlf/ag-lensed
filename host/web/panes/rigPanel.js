// Rig panel: edits the fields of the rig document in groups under five headings (RIG_SECTIONS); the sources and flicker fields are in the sources pane.
// The DOM is rebuilt only when the structure changes (surface count, types, glass kinds, ghost list).
// Otherwise each bound control is refreshed in place so a drag in progress is never interrupted.

import { CATALOG, indexAt, ndVd, isAir } from '../../../core/glass.js';
import { COATING_PRESETS, COATING_PRESET_NAMES } from '../../../core/coatings.js';
import { coatingFromFile, describeTable } from '../io/coatingFile.js';
import {
  SURFACE_TYPES as SUPPORTED_SURFACE_TYPES, ASPHERE_MAX_COEFFICIENTS, ASPHERE_MAX_ODD_COEFFICIENTS, RESPONSE_MAX_OLPF_PX,
  LENS_BLUR_MAX_FIELD_SAMPLES, LENS_BLUR_MIN_PUPIL_SAMPLES, LENS_BLUR_MAX_PUPIL_SAMPLES, LENS_BLUR_MAX_RADIUS_PX, LENS_BLUR_EDGES, WALL_DEFAULTS,
  EDGE_FINISHES, EDGE_SCATTER_MIN_PUPIL_SAMPLES, EDGE_SCATTER_MAX_PUPIL_SAMPLES, EDGE_SCATTER_MAX_SAMPLES, EDGE_SCATTER_MAX_NEIGHBORS,
  SENSOR_STACK_MAX_PLATES, defaultPlate, normalizeRig, FIGURE_DEFAULTS,
  DEPTH_OF_FIELD_MODES, DEPTH_OF_FIELD_QUALITIES, depthOfFieldRung, DEPTH_OF_FIELD_MIN_NODE_PX, DEPTH_OF_FIELD_MAX_NODE_PX, DEPTH_OF_FIELD_MIN_PUPIL_SAMPLES, DEPTH_OF_FIELD_MAX_PUPIL_SAMPLES,
  DEPTH_OF_FIELD_MIN_CONV_RADIUS_PX, DEPTH_OF_FIELD_MAX_CONV_RADIUS_PX, DEPTH_OF_FIELD_MAX_OVERSCAN, BARREL_DEFAULTS, HOOD_DEFAULTS, THROAT_DEFAULTS, THROAT_FIELDS,
} from '../../../core/rig.js';
import { MOSAIC_PATTERNS, DEMOSAIC_METHODS } from '../../../core/response.js';
import { nominalSqueeze } from '../../../core/sensor.js';
import { h, icon, ICONS, select, setOptions, iconButton, button, checkbox, fmt } from '../ui/dom.js';
import { ghostGroups, enumerateGhosts, remapGhostOverrides } from '../../../core/ghosts.js';
import { scrub } from '../ui/scrub.js';
import { setKey, removeChannel, followCamera, animationMode, setAnimated } from '../../../core/animation.js';
import { group, props, openGroup } from '../ui/layout.js';
import { costLabel } from '../ui/costs.js';
import { WALL_SURFACE_DEFAULTS } from '../../../core/wallsurface.js';
import { BARREL_PRESETS, barrelPresetOf, withBarrelPreset } from '../../../core/barrels.js';
import { CONTAMINATION_PRESETS, contaminationPresetOf, withContaminationPreset } from '../../../core/contaminationpresets.js';
import { conditionControls } from './condition.js';
import { rowSwitch } from '../switches.js';
import { presetEntries, presetOf, presetMatches, applyPreset } from '../../../core/sensorpresets.js';
import { depthMissing, depthNoteTip, NO_DEPTH_NOTE } from './sourcesDepth.js';

// The sensor noise and film grain presets, read once from core/sensorpresets.json; null when the file cannot be read.
const SENSOR_PRESETS = fetch(new URL('../../../core/sensorpresets.json', import.meta.url)).then((r) => (r.ok ? r.json() : null)).catch(() => null);

// Every group of the rig panel starts closed when the app or a host's window opens, and its open state is not remembered between launches.
const RIG_GROUP = { open: false, remember: false };

// The headings of the rig panel and the groups under each, by group key (ui/layout.js group), in panel order.
export const RIG_SECTIONS = [
  ['Lens', ['lens', 'iris', 'barrel']],
  ['Condition', ['imperfections', 'edgeScatter', 'contamination']],
  ['Effects', ['ghosts', 'starburst', 'glare', 'lensBlur', 'depthOfField']],
  ['Camera and sensor', ['camera', 'sensor', 'sensorArtifacts', 'sensorResponse']],
  ['Render', ['render']],
];

const DEG = 180 / Math.PI;
const SURFACE_TYPES = [['sphere', 'sphere'], ['asphere', 'asphere'], ['cylinder', 'cylinder'], ['biconic', 'biconic'], ['flat', 'flat'], ['stop', 'stop']];
// Surface types with a radius column.
const RADIUS_TYPES = ['sphere', 'asphere', 'cylinder'];
const GLASS_NV = '__nv';
const GLASS_SELLMEIER = '__sellmeier';
// Ghost layer resolutions offered for render.ghostScale, as [value, label].
const GHOST_SCALES = [['1', '1'], ['0.5', '1/2'], ['0.25', '1/4'], ['0.125', '1/8'], ['0.0625', '1/16']];
// Output scales of render.flareOutput and render.plateEffectsOutput (OUTPUT_SCALES of core/rig.js), as [value, label].
const OUTPUT_SCALE_CHOICES = [['1', 'Full'], ['0.5', '1/2'], ['0.25', '1/4'], ['0.125', '1/8']];
const UNIT_PRESETS = [['1', 'millimeters'], ['10', 'centimeters'], ['1000', 'meters'], ['25.4', 'inches']];
// Coating choices per surface: none, the single quarter wave model, every preset of core/coatings.js, and a measured reflectance table; "stack" stands for an embedded stack that names no preset.
const PRESET_PREFIX = 'preset:';
const COATING_CHOICES = [['none', 'none'], ['quarterwave', 'QW'], ...COATING_PRESET_NAMES.map((n) => [PRESET_PREFIX + n, n]), ['table', 'measured']];
// What the coat air to glass dropdown shows when the air to glass surfaces carry different coatings.
const MIXED_COATINGS = 'mixed';

// Returns the coating choice a surface coating shows as.
function coatingChoice(c) {
  if (!c || c.type === 'none') return 'none';
  if (c.type === 'quarterwave') return 'quarterwave';
  if (c.type === 'preset') return PRESET_PREFIX + c.name;
  if (c.type === 'stack' && c.preset in COATING_PRESETS) return PRESET_PREFIX + c.preset;
  return c.type;
}

// Returns true when surface k separates air from glass, the stop excluded.
function airToGlass(surfaces, k) {
  const before = k === 0 ? 'air' : surfaces[k - 1].glass;
  return surfaces[k].type !== 'stop' && isAir(before) !== isAir(surfaces[k].glass);
}

// Seed coefficients when switching a surface to Sellmeier input without a catalog glass to copy: Schott N-BK7 datasheet.
const BK7_SELLMEIER = [1.03961212, 0.231792344, 1.01046945, 0.00600069867, 0.0200179144, 103.560653];

// Where an animatable field's value comes from, as the rig panel lists it.
const ANIMATION_MODES = [['fixed', 'fixed'], ['keys', 'keys'], ['camera', 'camera']];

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

function glassKind(glass) {
  if (typeof glass === 'string') return glass;
  if (glass && Array.isArray(glass.sellmeier)) return GLASS_SELLMEIER;
  if (glass && typeof glass.n === 'number') return GLASS_NV;
  return 'air';
}

// Returns six Sellmeier coefficients for a catalog entry, whatever its stored shape.
function catalogSellmeier(name) {
  const c = CATALOG[name];
  if (!c) return null;
  const arr = Array.isArray(c) ? c : (c.sellmeier || (c.B && c.C ? [...c.B, ...c.C] : null)
    || (c.B1 !== undefined ? [c.B1, c.B2, c.B3, c.C1, c.C2, c.C3] : null));
  return Array.isArray(arr) && arr.length === 6 ? arr.slice() : null;
}

// Converts any glass value to index and Abbe number at the d line.
function glassNV(glass) {
  try {
    const { nd, vd } = ndVd(glass);
    return { n: Number(nd.toFixed(5)), v: Number((Number.isFinite(vd) ? vd : 60).toFixed(2)) };
  } catch {
    return { n: 1.5168, v: 64.17 };
  }
}

export function createRigPanel(root, app) {
  // Exposes a hook the quick panel uses to open one of this panel's groups by key, scroll it into view, and focus it (panes/quickbar.js).
  // The group elements and the open/scroll/focus logic are generic (ui/layout.js); this only publishes the hook where another pane can reach it.
  app.focusRigGroup = openGroup;

  const nameInput = h('input', {
    type: 'text',
    spellcheck: false,
    style: { flex: '1' },
    doc: 'rig.name',
    onchange: () => app.edit((d) => { d.name = nameInput.value; }),
  });
  root.append(h('header', null, h('h2', null, 'Rig'), nameInput));
  const body = h('div', { class: 'body scroll' });
  root.append(body);

  let bindings = [];
  let detailBindings = [];
  let detailHost = null;
  let detailSig = '';
  let signature = '';
  let surfaceRows = [];
  let ghostRows = new Map();
  // Ghost groups (core/ghosts.js ghostGroups) open in the ghost table, by key; they start closed and stay as set across rebuilds.
  const openGhostGroups = new Set();
  // Opens the group holding a ghost id, so a ghost picked in the lens view shows its row.
  let revealGhost = () => {};

  const doc = () => app.doc;

  // Binds a control so refresh() keeps it in sync with the document.
  let bindTarget = null;
  function bind(refresh) {
    (bindTarget || bindings).push(refresh);
  }

  // A scrub field bound to a document path.
  // toUI and fromUI convert units, for example radians in the rig to degrees on screen.
  function num(path, opts = {}) {
    const toUI = opts.toUI || ((v) => v);
    const fromUI = opts.fromUI || ((v) => v);
    const field = scrub({
      ...opts,
      value: toUI(getPath(doc(), path)),
      onChange: (v, final) => {
        const applied = app.edit((d) => {
          setPath(d, path, typeof v === 'number' ? fromUI(v) : v);
          if (opts.after) opts.after(d);
        }, path);
        if (final) field.el.blur();
        return applied;
      },
    });
    bind(() => field.set(toUI(getPath(doc(), path))));
    return field.el;
  }

  // A scrub field bound to a document path that can be animated (docs/schema/animation.md), with the choice of where its value comes from: fixed, keys at frames, or the host's camera.
  // While the path has keys the field shows the value of the current frame, and an edit sets the key of that frame; while it follows the camera the field shows the rig's value, the document's where the host gives no camera.
  function keyed(path, opts = {}) {
    const mode = (d) => animationMode(d, path);
    const shown = () => getPath(mode(doc()) === 'fixed' ? doc() : app.rig, path);
    const field = scrub({
      ...opts,
      value: shown(),
      onChange: (v, final) => {
        const applied = app.edit((d) => setAnimated(d, path, app.frameNumber(), v), path);
        if (final) field.el.blur();
        return applied;
      },
    });
    const choice = select(ANIMATION_MODES, mode(doc()), (m) => app.edit((d) => {
      removeChannel(d, path);
      if (m === 'keys') setKey(d, path, app.frameNumber(), getPath(app.rig, path));
      else if (m === 'camera') followCamera(d, path);
    }), { doc: `animation.${path}` });
    bind(() => {
      field.set(shown());
      choice.value = mode(doc());
    });
    return h('div', { class: 'inline' }, choice, field.el);
  }

  // Field for even asphere coefficient j of surface k, or odd coefficient j when `odd` is set; an edit past the end of the array pads it with zeros, and an edit to an odd term of a surface without them creates the array.
  function coefficient(k, j, odd = false) {
    const key = odd ? 'oddCoefficients' : 'coefficients';
    const power = odd ? 2 * j + 3 : 2 * j + 4;
    const path = `lens.surfaces.${k}.${key}.${j}`;
    const field = scrub({
      step: 10 ** -(1.5 * power + 1),
      doc: odd ? 'lens.surfaces[].oddCoefficients[]' : 'lens.surfaces[].coefficients[]',
      value: getPath(doc(), path) || 0,
      onChange: (v, final) => {
        app.edit((d) => {
          const s = d.lens.surfaces[k];
          if (!Array.isArray(s[key])) s[key] = [];
          const co = s[key];
          while (co.length <= j) co.push(0);
          co[j] = v;
        }, path);
        if (final) field.el.blur();
      },
    });
    bind(() => field.set(getPath(doc(), path) || 0));
    return field.el;
  }

  // attrs may add a doc key (ui/dom.js checkbox).
  function bool(path, title, attrs = {}) {
    const el = checkbox(getPath(doc(), path), (v) => app.edit((d) => setPath(d, path, v)), title, attrs);
    bind(() => { el.checked = !!getPath(doc(), path); });
    return el;
  }

  // The switch of a section header over effect rows (core/switches.js ROW_SWITCHES keys): the same rig state the quick panel's Mix rows show and set (host/web/switches.js rowSwitch).
  function sectionSwitch(keys) {
    return rowSwitch(keys, { read: () => app.rig, edit: (fn, key) => app.edit(fn, key) });
  }

  // A plain checkbox that is the switch of one effect row (primary, hood), as a section header is.
  function rowCheck(key, attrs = {}) {
    const sw = sectionSwitch([key]);
    const el = checkbox(sw.on(), (v) => sw.set(v), '', attrs);
    bind(() => { el.checked = sw.on(); });
    return el;
  }

  // A finish select for an optional document path (lens.edgeFinish, surface.edgeFinish, a wall's finish): `unset` labels the empty choice, which removes the field.
  // docName names its documentation entry (host/web/docs/index.js).
  function finishChoice(path, unset, title, docName) {
    const value = () => {
      const v = getPath(doc(), path);
      return v === undefined ? '' : String(v);
    };
    const options = [['', unset], ...EDGE_FINISHES.filter((f) => f !== 'none' || unset !== 'none').map((f) => [f, f])];
    const el = select(options, value(), (v) => app.edit((d) => {
      const at = path.split('.');
      const key = at.pop();
      const parent = getPath(d, at.join('.'));
      if (v === '') delete parent[key];
      else parent[key] = v;
    }, path), docName ? { doc: docName } : {});
    if (title) el.title = title;
    bind(() => { if (document.activeElement !== el) el.value = value(); });
    return el;
  }

  // `doc` names the select's documentation entry (host/web/docs/index.js).
  function choice(path, options, { parse = (v) => v, doc: docName } = {}) {
    const el = select(options, String(getPath(doc(), path)), (v) => app.edit((d) => setPath(d, path, parse(v))), docName ? { doc: docName } : {});
    bind(() => { if (document.activeElement !== el) el.value = String(getPath(doc(), path)); });
    return el;
  }

  // A text field bound to a document path, committed on change.
  function text(path, title) {
    const el = h('input', { type: 'text', spellcheck: false, title, onchange: () => app.edit((d) => setPath(d, path, el.value.trim())) });
    bind(() => { if (document.activeElement !== el) el.value = getPath(doc(), path) || ''; });
    return el;
  }

  // The field of lens.squeeze: the stated squeeze, else the lens's traced squeeze without focus travel; an edit writes lens.squeeze.
  function squeezeField() {
    const shown = () => doc().lens.squeeze ?? nominalSqueeze(app.rig.lens);
    const field = scrub({
      value: shown(),
      step: 0.005,
      digits: 3,
      min: 0.01,
      doc: 'lens.squeeze',
      onChange: (v, final) => {
        const applied = app.edit((d) => { d.lens.squeeze = v; }, 'lens.squeeze');
        if (final) field.el.blur();
        return applied;
      },
    });
    bind(() => field.set(shown()));
    return field.el;
  }

  function readout(fn) {
    const el = h('span', { class: 'readout' });
    bind(() => { el.textContent = fn(); });
    return el;
  }

  // Structure signature: anything that changes which controls exist.
  function structure() {
    const d = doc();
    const s = d.lens.surfaces.map((x) => `${x.type}:${glassKind(x.glass)}:${coatingChoice(x.coating)}`).join(',');
    const g = app.ghosts.map((x) => x.id).join(',');
    const st = (d.sensor.stack || []).map((p) => `${glassKind(p.glass)}:${coatingChoice(p.coating)}`).join(',');
    return [s, g, d.sensor.z === 'auto', st, (d.sensor.activeArea?.widthMm ?? null) === null, (d.sensor.activeArea?.heightMm ?? null) === null, d.iris.barrelRadius === undefined || d.iris.barrelRadius === 'auto', (d.lens.walls || []).length, Array.isArray(d.lens.walls), Boolean(d.lens.barrel?.enabled), d.lens.squeeze !== undefined].join('|');
  }

  // The selected surface detail is rebuilt on its own so selecting a row never destroys the control being dragged.
  function renderDetail() {
    const k = app.view.selSurface;
    const s = doc().lens.surfaces[k];
    const sig = s ? `${k}:${s.type}:${glassKind(s.glass)}:${coatingChoice(s.coating)}` : '';
    if (sig === detailSig || !detailHost) return;
    detailSig = sig;
    detailBindings = [];
    detailHost.textContent = '';
    if (!s) return;
    bindTarget = detailBindings;
    detailHost.append(surfaceDetail(k));
    bindTarget = null;
    for (const fn of detailBindings) fn();
  }

  // The builder of each group, by its key (ui/layout.js group), for RIG_SECTIONS.
  const GROUP_BUILDERS = {
    lens: lensGroup, iris: irisGroup, barrel: barrelGroup,
    imperfections: imperfectionsGroup, edgeScatter: edgeScatterGroup, contamination: contaminationGroup,
    ghosts: ghostsGroup, starburst: starburstGroup, glare: glareGroup, lensBlur: lensBlurGroup, depthOfField: depthOfFieldGroup,
    camera: cameraGroup, sensor: sensorGroup, sensorArtifacts: sensorArtifactsGroup, sensorResponse: sensorResponseGroup,
    render: renderGroup,
  };

  // A heading over a run of groups; it divides the panel and does not open or close.
  function heading(title) {
    return h('div', { class: 'rig-heading', role: 'heading', 'aria-level': '3' }, title);
  }

  function rebuild() {
    bindings = [];
    surfaceRows = [];
    ghostRows = new Map();
    const scroll = body.scrollTop;
    body.textContent = '';
    body.append(requiresNotice());
    for (const [title, groups] of RIG_SECTIONS) body.append(heading(title), ...groups.map((key) => GROUP_BUILDERS[key]()));
    detailSig = null;
    renderDetail();
    body.scrollTop = scroll;
    refresh();
  }

  function refresh() {
    if (document.activeElement !== nameInput) nameInput.value = doc().name || '';
    renderDetail();
    for (const fn of bindings) fn();
    for (const fn of detailBindings) fn();
    paintRows();
  }

  function paintRows() {
    const v = app.view;
    surfaceRows.forEach((tr, k) => {
      tr.classList.toggle('hover', k === v.hoverSurface);
      tr.classList.toggle('sel', k === v.selSurface);
    });
    if (v.selGhost) revealGhost(v.selGhost);
    for (const [id, tr] of ghostRows) {
      tr.classList.toggle('hover', id === v.hoverGhost);
      tr.classList.toggle('sel', id === v.selGhost);
    }
  }

  // A notice for rigs whose meta.requires lists surface types the renderer does not support.
  // Types the tracer supports (SURFACE_TYPES in core/rig.js) are not listed even when a rig still names them.
  function requiresNotice() {
    const el = h('div', { class: 'notice hidden' });
    bind(() => {
      const r = doc().meta?.requires;
      const needs = (Array.isArray(r) ? r : (r ? [String(r)] : [])).filter((t) => !SUPPORTED_SURFACE_TYPES.includes(t));
      el.classList.toggle('hidden', !needs.length);
      el.textContent = needs.length
        ? `This lens needs ${needs.join(', ')} surfaces, which the renderer does not support yet.` + (app.error ? ' The lens view and viewport show the last rig that loaded.' : '')
        : '';
    });
    return el;
  }

  // Lens surfaces.

  function lensGroup() {
    const g = group('lens', 'Lens', RIG_GROUP);
    const surfaces = doc().lens.surfaces;
    g.setCount(`${surfaces.length}`);

    const selLabel = h('span', { class: 'label' });
    bind(() => {
      const k = app.view.selSurface;
      selLabel.textContent = k >= 0 ? `surface ${k}` : 'no selection';
    });
    const tools = h('div', { class: 'toolbar' },
      iconButton('plus', '', addSurface, { doc: 'rig.surfaces.add' }),
      iconButton('minus', '', removeSurface, { doc: 'rig.surfaces.remove' }),
      iconButton('up', '', () => moveSurface(-1), { doc: 'rig.surfaces.moveUp' }),
      iconButton('down', '', () => moveSurface(1), { doc: 'rig.surfaces.moveDown' }),
      h('span', { class: 'grow' }),
      selLabel,
    );

    // Gives every air to glass surface the chosen coating; cemented surfaces and the stop keep theirs.
    // The dropdown shows the coating the air to glass surfaces have: the one they share, or mixed when they differ.
    const coatAllSel = select(COATING_CHOICES, PRESET_PREFIX + 'multicoat-1970s', () => {}, { doc: 'rig.coatAll' });
    bind(() => {
      const surfaces = doc().lens.surfaces;
      const found = new Set(surfaces.filter((_, k) => airToGlass(surfaces, k)).map((s) => coatingChoice(s.coating)));
      const shown = found.size === 1 ? [...found][0] : found.size ? MIXED_COATINGS : PRESET_PREFIX + 'multicoat-1970s';
      const choices = COATING_CHOICES.some(([v]) => v === shown) ? COATING_CHOICES : [[shown, shown === MIXED_COATINGS ? 'mixed' : shown], ...COATING_CHOICES];
      setOptions(coatAllSel, choices, shown);
    });
    // An anamorphic lens, or one that states lens.squeeze, shows the squeeze the plate is desqueezed at: the stated one, else the traced one (nominalSqueeze); an edit states it.
    const anamorphic = doc().lens.squeeze !== undefined || doc().lens.surfaces.some((s) => s.type === 'cylinder' || s.type === 'biconic');
    // For a lens with moving groups (docs/schema/motion.md): its zoom position and the travel its focus takes; the focus distance is in the Depth of field group.
    const focusRows = props([
      ...(anamorphic ? [['squeeze', squeezeField()]] : []),
      ...(doc().lens.zoom ? [['zoom position', keyed('lens.zoom.position', { step: 0.005, digits: 3, min: 0, max: 1, doc: 'lens.zoom.position' })]] : []),
      ...(doc().lens.focus ? [['focus travel', readout(() => {
        const f = app.rig.lens.focus;
        return f && Number.isFinite(f.travel) ? `${fmt(f.travel, 4)} mm` : '';
      })]] : []),
    ]);
    const coatAll = h('div', { class: 'toolbar' },
      h('span', { class: 'label' }, 'coat air to glass'),
      coatAllSel,
      iconButton('check', '', () => { if (coatAllSel.value !== MIXED_COATINGS) setCoatingAll(coatAllSel.value); }, { doc: 'rig.coatAll.apply' }),
    );

    const table = h('table', { class: 'grid' },
      h('colgroup', null,
        h('col', { style: { width: '22px' } }),
        h('col', { style: { width: '60px' } }),
        h('col'),
        h('col'),
        h('col', { style: { width: '27%' } }),
        h('col'),
        h('col', { style: { width: '64px' } }),
      ),
      h('thead', null, h('tr', null,
        h('th', { class: 'r' }, '#'),
        h('th', { doc: 'lens.surfaces[].type' }, 'type'),
        h('th', { class: 'r', doc: 'lens.surfaces[].radius' }, 'radius'),
        h('th', { class: 'r', doc: 'lens.surfaces[].thickness' }, 'thick'),
        h('th', { doc: 'lens.surfaces[].glass' }, 'glass'),
        h('th', { class: 'r', doc: 'lens.surfaces[].semiDiameter' }, 'semi D'),
        h('th', { doc: 'lens.surfaces[].coating' }, 'coat'),
      )),
    );
    const tbody = h('tbody');
    table.append(tbody);
    surfaces.forEach((s, k) => tbody.append(surfaceRow(s, k)));
    detailHost = h('div');
    g.body.append(focusRows, tools, table, coatAll, detailHost);
    return g.el;
  }

  function surfaceRow(s, k) {
    const p = `lens.surfaces.${k}`;
    const known = SURFACE_TYPES.some(([t]) => t === s.type);
    const typeSel = select(known ? SURFACE_TYPES : [...SURFACE_TYPES, [s.type, `${s.type} (unsupported)`]], s.type, (t) => setSurfaceType(k, t), { doc: 'lens.surfaces[].type' });
    let radiusCell;
    if (s.type === 'biconic') {
      radiusCell = h('div', { class: 'multi' },
        num(`${p}.radiusX`, { step: 0.1, digits: 3, doc: 'lens.surfaces[].radiusX' }),
        num(`${p}.radiusY`, { step: 0.1, digits: 3, doc: 'lens.surfaces[].radiusY' }),
      );
    } else if (RADIUS_TYPES.includes(s.type) || (!known && typeof s.radius === 'number')) radiusCell = num(`${p}.radius`, { step: 0.1, digits: 3, doc: 'lens.surfaces[].radius' });
    else radiusCell = h('span', { class: 'dim', style: { paddingLeft: '4px' } }, s.type === 'stop' ? 'stop' : 'flat');

    const glassSel = h('select', { doc: 'lens.surfaces[].glass' });
    const glassOptions = () => {
      const g = doc().lens.surfaces[k]?.glass;
      const kind = glassKind(g);
      const opts = [['air', 'air'], ...Object.keys(CATALOG).map((n) => [n, n])];
      if (typeof g === 'string' && g !== 'air' && !(g in CATALOG)) opts.push([g, g + ' (unknown)']);
      const nv = kind === GLASS_NV ? `n ${fmt(g.n, 4)} v ${fmt(g.v, 1)}` : 'custom n, v';
      opts.push([GLASS_NV, nv], [GLASS_SELLMEIER, 'Sellmeier']);
      return [opts, kind];
    };
    let optsKey = '';
    const syncGlass = () => {
      if (document.activeElement === glassSel) return;
      const [opts, kind] = glassOptions();
      const key = JSON.stringify(opts);
      if (key !== optsKey) {
        optsKey = key;
        setOptions(glassSel, opts, kind);
      } else {
        glassSel.value = kind;
      }
    };
    syncGlass();
    glassSel.addEventListener('change', () => setGlass(k, glassSel.value));
    bind(syncGlass);

    const choice = coatingChoice(s.coating);
    const choices = COATING_CHOICES.some(([v]) => v === choice) ? COATING_CHOICES : [...COATING_CHOICES, [choice, choice]];
    const coatSel = select(choices, choice, (v) => {
      // Choosing measured on a surface without a table opens a reflectance file; the menu shows the current coating until one is read.
      if (v === 'table' && doc().lens.surfaces[k].coating?.type !== 'table') {
        coatSel.value = choice;
        importTable(k);
      } else setCoating(k, v);
    }, { doc: 'lens.surfaces[].coating' });

    const tr = h('tr', { class: s.type === 'stop' ? 'stop' : '' },
      h('td', { class: 'idx' }, String(k)),
      h('td', null, typeSel),
      h('td', null, radiusCell),
      h('td', null, num(`${p}.thickness`, { step: 0.02, digits: 3, min: 0, doc: 'lens.surfaces[].thickness' })),
      h('td', null, glassSel),
      h('td', null, num(`${p}.semiDiameter`, { step: 0.02, digits: 3, min: 0.01, doc: 'lens.surfaces[].semiDiameter' })),
      h('td', null, coatSel),
    );
    tr.addEventListener('mouseenter', () => app.setView({ hoverSurface: k }));
    tr.addEventListener('mouseleave', () => { if (app.view.hoverSurface === k) app.setView({ hoverSurface: -1 }); });
    tr.addEventListener('pointerdown', () => { if (app.view.selSurface !== k) app.setView({ selSurface: k }); });
    surfaceRows.push(tr);
    return tr;
  }

  function surfaceDetail(k) {
    const s = doc().lens.surfaces[k];
    const p = `lens.surfaces.${k}`;
    const rows = [
      ['vertex z', readout(() => {
        const z = app.rig.lens.surfaces[k]?.vertexZ;
        return typeof z === 'number' ? fmt(z, 3) + ' mm' : '';
      })],
      ['index', readout(() => {
        try {
          return fmt(indexAt(doc().lens.surfaces[k].glass, app.lambdaNm), 5) + ` at ${fmt(app.lambdaNm, 1)} nm`;
        } catch (err) {
          return err.message;
        }
      })],
    ];
    const kind = glassKind(s.glass);
    if (kind === GLASS_NV) {
      rows.push(['n, v', h('div', { class: 'multi' },
        num(`${p}.glass.n`, { step: 0.0005, digits: 5, min: 1, doc: 'lens.surfaces[].glass.n' }),
        num(`${p}.glass.v`, { step: 0.05, digits: 2, min: 1, doc: 'lens.surfaces[].glass.v' }),
      )]);
    } else if (kind === GLASS_SELLMEIER) {
      rows.push(['B1, B2, B3', h('div', { class: 'multi' },
        num(`${p}.glass.sellmeier.0`, { step: 0.0005, digits: 6, doc: 'lens.surfaces[].glass.sellmeier[]' }),
        num(`${p}.glass.sellmeier.1`, { step: 0.0005, digits: 6, doc: 'lens.surfaces[].glass.sellmeier[]' }),
        num(`${p}.glass.sellmeier.2`, { step: 0.0005, digits: 6, doc: 'lens.surfaces[].glass.sellmeier[]' }),
      )]);
      rows.push(['C1, C2, C3', h('div', { class: 'multi' },
        num(`${p}.glass.sellmeier.3`, { step: 0.00005, digits: 6, doc: 'lens.surfaces[].glass.sellmeier[]' }),
        num(`${p}.glass.sellmeier.4`, { step: 0.00005, digits: 6, doc: 'lens.surfaces[].glass.sellmeier[]' }),
        num(`${p}.glass.sellmeier.5`, { step: 0.05, digits: 4, doc: 'lens.surfaces[].glass.sellmeier[]' }),
      )]);
    }
    if (s.type === 'asphere') {
      rows.push(['conic k', num(`${p}.conic`, { step: 0.01, digits: 4, doc: 'lens.surfaces[].conic' })]);
      // Coefficient j is A(2j + 4) in mm^(-2j - 3); the panel shows them in pairs, A4 to A22.
      rows.push(['A2', num(`${p}.a2`, { step: 1e-4, digits: 8, toUI: (v) => v || 0, doc: 'lens.surfaces[].a2' })]);
      for (let j = 0; j < ASPHERE_MAX_COEFFICIENTS; j += 2) {
        rows.push([`A${2 * j + 4}, A${2 * j + 6}`, h('div', { class: 'multi' }, coefficient(k, j), coefficient(k, j + 1))]);
      }
      // Odd coefficient j is A(2j + 3) in mm^(-2j - 2); the panel shows them in pairs, A3 to A21.
      for (let j = 0; j < ASPHERE_MAX_ODD_COEFFICIENTS; j += 2) {
        rows.push([`A${2 * j + 3}, A${2 * j + 5}`, h('div', { class: 'multi' }, coefficient(k, j, true), coefficient(k, j + 1, true))]);
      }
    }
    if (s.type === 'cylinder') {
      rows.push(['axis (deg)', num(`${p}.axis`, { step: 0.5, digits: 2, toUI: (r) => (r || 0) * DEG, fromUI: (d) => d / DEG, doc: 'lens.surfaces[].axis' })]);
    }
    if (s.type === 'biconic') {
      rows.push(['conic x, y', h('div', { class: 'multi' },
        num(`${p}.conicX`, { step: 0.01, digits: 4, doc: 'lens.surfaces[].conicX' }),
        num(`${p}.conicY`, { step: 0.01, digits: 4, doc: 'lens.surfaces[].conicY' }),
      )]);
      rows.push(['axis (deg)', num(`${p}.axis`, { step: 0.5, digits: 2, toUI: (r) => (r || 0) * DEG, fromUI: (d) => d / DEG, doc: 'lens.surfaces[].axis' })]);
    }
    if (s.coating?.type === 'quarterwave') {
      rows.push(['coating n, lambda', h('div', { class: 'multi' },
        num(`${p}.coating.n`, { step: 0.001, digits: 4, min: 1, doc: 'lens.surfaces[].coating.n' }),
        num(`${p}.coating.lambda`, { step: 1, digits: 1, min: 300, max: 1000, doc: 'lens.surfaces[].coating.lambda' }),
      )]);
    }
    const c = s.coating;
    const presetName = c?.type === 'preset' ? c.name : (c?.type === 'stack' ? c.preset : undefined);
    const preset = COATING_PRESETS[presetName];
    if (preset) {
      rows.push(['coating', h('span', { class: 'readout', title: preset.source }, `${preset.label}, ${preset.era}`)]);
      rows.push(['', h('span', { class: 'dim' }, preset.notes)]);
    }
    if (s.type !== 'stop') {
      const readout = c?.type === 'table'
        ? `${c.wavelengthsNm.length} points, ${fmt(c.wavelengthsNm[0], 1)} to ${fmt(c.wavelengthsNm[c.wavelengthsNm.length - 1], 1)} nm`
        : 'none';
      rows.push(['measured coating', h('div', { class: 'toolbar' },
        h('span', { class: 'readout', title: c?.type === 'table' ? c.source || '' : '' }, readout),
        h('span', { class: 'grow' }),
        button('import', () => importTable(k), { class: 'btn', doc: 'rig.surfaces.importCoating' }),
      )]);
    }
    if (s.type !== 'stop') rows.push([costLabel('edge finish', 'lens.edgeFinish'), finishChoice(`${p}.edgeFinish`, 'lens default', '', 'lens.surfaces[].edgeFinish')]);
    const layers = c?.type === 'stack' ? c.layers : (preset ? preset.layers : null);
    if (layers) {
      const text = layers.length
        ? layers.map((l) => `${l.material ?? `n ${fmt(l.n, 4)}`} ${fmt(l.thicknessNm, 2)} nm`).join(', ')
        : 'no layers';
      rows.push(['layers, air side first', h('span', { class: 'readout' }, text)]);
    }
    rows.push(['rim loss', rimLossTable(k)]);
    return h('div', { class: 'detail' }, props(rows));
  }

  // Read only table of the rim loss ledger at surface k for the first few current emitters (renderer.stats.rimLoss through app.viewportEngine).
  // It is read when the button is pressed, never on its own: the first read of every ghost traces their ledgers on the main thread, up to about a second per source on a lens with hundreds of ghosts.
  function rimLossTable(k) {
    const body = h('tbody', null, h('tr', null, h('td', { colspan: 5, class: 'dim' }, 'press read')));
    const update = button('read', () => fill(), { class: 'btn', doc: 'rig.surfaces.rimLoss' });
    const fill = () => {
      body.textContent = '';
      const list = app.viewportEngine ? app.viewportEngine.rimLoss : [];
      const isStop = doc().lens.surfaces[k]?.type === 'stop';
      const pct = (v) => `${fmt(100 * v, 3)} %`;
      for (const r of list) {
        body.append(h('tr', null,
          h('td', { class: 'r' }, `#${r.emitter}`),
          h('td', { class: 'r' }, `${fmt(r.fieldDeg, 1)} deg`),
          h('td', { class: 'r', title: 'Direct path' }, pct(r.direct[k] || 0)),
          h('td', { class: 'r', title: r.complete ? 'Enabled ghosts, summed' : 'Enabled ghosts whose probes have arrived, summed' }, pct(r.ghosts[k] || 0) + (r.complete ? '' : ' *')),
          h('td', { class: 'r', title: 'Blocked by the iris (direct path)' }, isStop ? pct(r.iris) : ''),
        ));
      }
      if (!list.length) body.append(h('tr', null, h('td', { colspan: 5, class: 'dim' }, 'no sources')));
    };
    const table = h('table', { class: 'grid' },
      h('thead', null, h('tr', null, h('th', { class: 'r' }, 'src'), h('th', { class: 'r' }, 'field'), h('th', { class: 'r' }, 'direct'), h('th', { class: 'r' }, 'ghosts'), h('th', { class: 'r' }, 'iris'))),
      body,
    );
    return h('div', null, table, h('div', { class: 'toolbar' }, h('span', { class: 'grow' }), update));
  }

  // Whether the Condition group's Advanced disclosure, the per surface table, is open; it starts closed.
  let figureListOpen = false;

  // The Condition group, keyed imperfections (surface.figure, docs/schema/surfaces.md): the figure error of every surface but the stop, one row each, under a row that sets every surface at once.
  // An absent field shows its default (FIGURE_DEFAULTS); the reset button removes a surface's figure.
  const FIGURE_FIELDS = [
    ['ringsNm', { step: 1, digits: 1, min: 0 }],
    ['ringsPeriodMm', { step: 0.01, digits: 3, min: 0.001 }],
    ['irregularityNm', { step: 1, digits: 1, min: 0 }],
    ['irregularityMm', { step: 0.05, digits: 2, min: 0.01 }],
    ['seed', { integer: true, step: 0.5, min: 0, max: 2 ** 32 - 1 }],
  ];

  // The top of the group is the condition of the lens (core/conditionpresets.js): a build quality, a wear level, and one seed for both.
  // Build writes the figures and the rim finish of the Edge scatter group, wear the Contamination group's dust, marks, smear, and film; each reads custom when its fields match no level.
  // The per surface table sits under a disclosure, closed until opened and kept as set across rebuilds.
  function imperfectionsGroup() {
    const g = group('imperfections', 'Condition', RIG_GROUP);
    const surfaces = doc().lens.surfaces;
    const figured = () => doc().lens.surfaces.filter((s) => s.type !== 'stop' && s.figure).length;
    bind(() => g.setCount(`${figured()}`));
    const shown = (k, key) => ({ ...FIGURE_DEFAULTS, ...doc().lens.surfaces[k]?.figure })[key];

    // The controls are those of the quick panel too (panes/condition.js).
    const condition = conditionControls(app);
    bind(() => condition.refresh());
    g.body.append(props([['build', condition.build], ['wear', condition.wear], ['seed', condition.seed]]));

    // The all row shows the first glass surface's value; an edit sets every surface but the stop, and its seed gives surface k the seed plus k.
    const first = surfaces.findIndex((s) => s.type !== 'stop');
    const allField = (key, opts) => {
      const field = scrub({
        ...opts,
        value: first >= 0 ? shown(first, key) : FIGURE_DEFAULTS[key],
        doc: key === 'seed' ? 'rig.figure.allSeed' : `lens.surfaces[].figure.${key}`,
        onChange: (v, final) => {
          const applied = app.edit((d) => d.lens.surfaces.forEach((s, k) => {
            if (s.type === 'stop') return;
            s.figure = { ...s.figure, [key]: key === 'seed' ? v + k : v };
          }), `lens.surfaces.figure.${key}`);
          if (final) field.el.blur();
          return applied;
        },
      });
      bind(() => field.set(first >= 0 ? shown(first, key) : FIGURE_DEFAULTS[key]));
      return field.el;
    };
    const resetAll = () => app.edit((d) => d.lens.surfaces.forEach((s) => { delete s.figure; }));

    const table = h('table', { class: 'grid' },
      h('thead', null, h('tr', null,
        h('th', { class: 'r' }, '#'),
        h('th', { class: 'r', doc: 'lens.surfaces[].figure.ringsNm' }, 'rings nm'),
        h('th', { class: 'r', doc: 'lens.surfaces[].figure.ringsPeriodMm' }, 'period'),
        h('th', { class: 'r', doc: 'lens.surfaces[].figure.irregularityNm' }, 'irreg nm'),
        h('th', { class: 'r', doc: 'lens.surfaces[].figure.irregularityMm' }, 'cell mm'),
        h('th', { class: 'r', doc: 'lens.surfaces[].figure.seed' }, 'seed'),
        h('th', null, ''),
      )),
    );
    const tbody = h('tbody');
    tbody.append(h('tr', null,
      h('td', { class: 'r' }, 'all'),
      ...FIGURE_FIELDS.map(([key, opts]) => h('td', null, allField(key, opts))),
      h('td', null, iconButton('reset', '', resetAll, { doc: 'rig.figure.resetAll' })),
    ));
    surfaces.forEach((s, k) => {
      if (s.type === 'stop') return;
      const p = `lens.surfaces.${k}.figure`;
      const reset = () => app.edit((d) => { delete d.lens.surfaces[k].figure; });
      const tr = h('tr', null,
        h('td', { class: 'idx' }, String(k)),
        ...FIGURE_FIELDS.map(([key, opts]) => h('td', null, num(`${p}.${key}`, { ...opts, toUI: (v) => (v === undefined ? FIGURE_DEFAULTS[key] : v), doc: `lens.surfaces[].figure.${key}` }))),
        h('td', null, iconButton('reset', '', reset, { doc: 'rig.figure.reset' })),
      );
      tr.addEventListener('mouseenter', () => app.setView({ hoverSurface: k }));
      tr.addEventListener('mouseleave', () => { if (app.view.hoverSurface === k) app.setView({ hoverSurface: -1 }); });
      tbody.append(tr);
    });
    table.append(tbody);
    const advanced = h('details', { class: 'figure-list' }, h('summary', { class: 'label', doc: 'rig.figure.surfaces' }, 'Advanced'), h('div', { class: 'figure-title' }, 'Surface figure'), table);
    advanced.open = figureListOpen;
    advanced.addEventListener('toggle', () => { figureListOpen = advanced.open; });
    g.body.append(advanced);
    return g.el;
  }

  function setSurfaceType(k, type) {
    app.edit((d) => {
      const s = d.lens.surfaces[k];
      if (type === 'biconic' && s.type !== 'biconic') {
        // A sphere becomes a biconic with both radii equal, a cylinder one with its radius in x and the frame turned by its axis.
        const r = s.radius || 4 * Math.max(1, s.semiDiameter || 1);
        s.radiusX = r;
        s.radiusY = s.type === 'cylinder' ? 0 : r;
        s.conicX = 0;
        s.conicY = 0;
        if (s.axis === undefined) s.axis = 0;
        s.radius = 0;
      } else if (type !== 'biconic' && s.type === 'biconic' && type !== 'flat' && type !== 'stop') {
        s.radius = s.radiusY || s.radiusX;
      }
      if (type !== 'biconic') {
        delete s.radiusX;
        delete s.radiusY;
        delete s.conicX;
        delete s.conicY;
      }
      if (type === 'stop') {
        for (const other of d.lens.surfaces) {
          if (other !== s && other.type === 'stop') other.type = 'flat';
        }
        s.radius = 0;
        s.glass = 'air';
        s.coating = { type: 'none' };
      } else if (type === 'flat') {
        s.radius = 0;
      } else if ((type === 'sphere' || type === 'cylinder') && !s.radius) {
        s.radius = 4 * Math.max(1, s.semiDiameter || 1);
      }
      // Fields of the other surface types are dropped; an asphere and a cylinder start with no aspheric terms and the axis along y.
      if (type === 'asphere') {
        if (s.conic === undefined) s.conic = 0;
        if (!Array.isArray(s.coefficients)) s.coefficients = [0, 0, 0, 0];
      } else {
        delete s.conic;
        delete s.coefficients;
        delete s.oddCoefficients;
        delete s.a2;
      }
      if (type === 'cylinder' || type === 'biconic') {
        if (s.axis === undefined) s.axis = 0;
      } else {
        delete s.axis;
      }
      s.type = type;
    });
  }

  function setGlass(k, value) {
    app.edit((d) => {
      const s = d.lens.surfaces[k];
      if (value === GLASS_NV) s.glass = glassNV(s.glass);
      else if (value === GLASS_SELLMEIER) {
        s.glass = { sellmeier: (typeof s.glass === 'string' && catalogSellmeier(s.glass)) || BK7_SELLMEIER.slice() };
      } else s.glass = value;
    });
  }

  // Returns the coating document for a coating choice, given the current coating.
  function coatingFor(choice, current) {
    if (choice.startsWith(PRESET_PREFIX)) return { type: 'preset', name: choice.slice(PRESET_PREFIX.length) };
    if (choice === 'quarterwave') return { type: 'quarterwave', n: current?.n ?? 1.38, lambda: current?.lambda ?? 550 };
    if (choice === 'none') return { type: 'none' };
    return current;
  }

  function setCoating(k, choice) {
    app.edit((d) => {
      const s = d.lens.surfaces[k];
      s.coating = coatingFor(choice, s.coating);
    });
  }

  function setCoatingAll(choice) {
    if (choice === 'table') {
      importTable(-1);
      return;
    }
    app.edit((d) => {
      d.lens.surfaces.forEach((s, k) => {
        if (airToGlass(d.lens.surfaces, k)) s.coating = coatingFor(choice, s.coating);
      });
    });
  }

  // Opens a CSV file of reflectance against wavelength (host/web/io/coatingFile.js) and sets it as the coating of surface k, or of every air to glass surface when k is -1.
  function importTable(k) {
    const input = h('input', { type: 'file', accept: '.csv,.tsv,.txt,text/csv,text/plain', class: 'hidden', doc: 'rig.surfaces.importCoating' });
    input.addEventListener('cancel', () => input.remove());
    input.addEventListener('change', async () => {
      const file = input.files?.[0];
      input.remove();
      if (!file) return;
      let coating;
      try {
        coating = coatingFromFile(await file.text(), file.name);
      } catch (err) {
        app.status(`Coating not imported: ${err.message}`, true);
        return;
      }
      app.edit((d) => {
        d.lens.surfaces.forEach((s, j) => {
          if (k >= 0 ? j === k : airToGlass(d.lens.surfaces, j)) s.coating = structuredClone(coating);
        });
      });
      app.status(`Coating imported: ${describeTable(coating)}`);
    });
    document.body.append(input);
    input.click();
  }

  // Carries the ghost overrides of a document across an edit of its surface or wall list (remapGhostOverrides): ids follow the moved indices, and ids of removed surfaces or walls, or of ghosts the edited lens no longer has, are dropped.
  function carryOverrides(d, maps) {
    let ghosts = null;
    try {
      const n = normalizeRig(d);
      ghosts = enumerateGhosts(n.lens, n.ghosts.maxReflections).map((g) => g.id);
    } catch {
      // An edit that leaves the document invalid is refused by app.edit, so the ids are only remapped.
    }
    d.ghosts.overrides = remapGhostOverrides(d.ghosts.overrides, { ...maps, ghosts });
  }

  function addSurface() {
    const surfaces = doc().lens.surfaces;
    const at = app.view.selSurface >= 0 ? app.view.selSurface + 1 : surfaces.length;
    const ref = surfaces[Math.min(at, surfaces.length) - 1] || surfaces[0];
    app.edit((d) => {
      d.lens.surfaces.splice(at, 0, {
        type: 'flat',
        radius: 0,
        thickness: 2,
        glass: 'air',
        semiDiameter: ref ? ref.semiDiameter : 10,
        coating: { type: 'none' },
      });
      carryOverrides(d, { surface: (k) => (k >= at ? k + 1 : k) });
    });
    app.setView({ selSurface: at });
  }

  function removeSurface() {
    const k = app.view.selSurface;
    if (k < 0) return;
    app.edit((d) => {
      d.lens.surfaces.splice(k, 1);
      carryOverrides(d, { surface: (i) => (i === k ? null : i > k ? i - 1 : i) });
    });
    app.setView({ selSurface: Math.min(k, doc().lens.surfaces.length - 1), hoverSurface: -1 });
  }

  function moveSurface(dir) {
    const k = app.view.selSurface;
    const j = k + dir;
    if (k < 0 || j < 0 || j >= doc().lens.surfaces.length) return;
    app.edit((d) => {
      const list = d.lens.surfaces;
      [list[k], list[j]] = [list[j], list[k]];
      carryOverrides(d, { surface: (i) => (i === k ? j : i === j ? k : i) });
    });
    app.setView({ selSurface: j });
  }

  // Barrel (lens.barrel): one object for the whole lens, from which the engine derives a wall around every air gap and a mount throat (core/rig.js barrelWalls) while the rig has no wall list.
  function barrelGroup() {
    // The switch shows on while the rig draws walls, the barrel's or its own list (core/switches.js rowOn); off switches the barrel off, which switches every wall off (core/rig.js normalizeRig).
    const sw = sectionSwitch(['barrel']);
    const g = group('barrel', 'Barrel and hood', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    const barrel = () => doc().lens.barrel || {};
    // The summary: the barrel's preset (or "list" for an own wall list, "off"), and whether the hood is on.
    bind(() => {
      const own = Array.isArray(doc().lens.walls);
      const on = Boolean(doc().lens.barrel?.enabled);
      g.setCount(`${own ? 'list' : on ? barrelPresetOf(doc().lens.barrel) : 'off'}${doc().lens.hood?.enabled ? ', hood' : ''}`);
    });
    // The preset menu (core/barrels.js) sets the barrel's look in one choice; any field edited by hand after it reads as custom.
    const presetOptions = [...Object.entries(BARREL_PRESETS).map(([k, p]) => [k, p.label]), ['custom', 'custom']];
    const presetSel = select(presetOptions, barrelPresetOf(doc().lens.barrel), (v) => {
      if (v === 'custom') return;
      app.edit((d) => { d.lens.barrel = withBarrelPreset(d.lens.barrel, v); }, 'lens.barrel');
    }, { doc: 'rig.barrel.preset' });
    const presetTitle = () => {
      const p = BARREL_PRESETS[barrelPresetOf(doc().lens.barrel)];
      return p ? p.note : 'The barrel fields set by hand';
    };
    presetSel.title = presetTitle();
    bind(() => {
      if (document.activeElement !== presetSel) presetSel.value = barrelPresetOf(doc().lens.barrel);
      presetSel.title = presetTitle();
    });
    const hood = () => doc().lens.hood || {};
    const hoodField = (key, opts) => num(`lens.hood.${key}`, { ...opts, toUI: (v) => (v === undefined ? HOOD_DEFAULTS[key] : v) });
    // The opening radius: "auto" clears the frame's field of view by the margin; unchecking auto writes the derived radius as a number to edit.
    const autoOpening = checkbox(hood().openingRadiusMm === undefined || hood().openingRadiusMm === 'auto', (v) => app.edit((d) => {
      d.lens.hood = { ...HOOD_DEFAULTS, ...(d.lens.hood || {}) };
      d.lens.hood.openingRadiusMm = v ? 'auto' : Number((app.rig.lens.hoodAperture ? app.rig.lens.hoodAperture.radius : 40).toFixed(2));
    }, 'lens.hood.openingRadiusMm'), '', { doc: 'rig.hood.autoOpening' });
    bind(() => { autoOpening.checked = hood().openingRadiusMm === undefined || hood().openingRadiusMm === 'auto'; });
    const opening = num('lens.hood.openingRadiusMm', { step: 0.1, digits: 2, min: 0.1, toUI: (v) => (typeof v === 'number' ? v : (app.rig?.lens.hoodAperture ? Number(app.rig.lens.hoodAperture.radius.toFixed(2)) : '')), doc: 'lens.hood.openingRadiusMm' });
    bind(() => { opening.disabled = autoOpening.checked; });
    const field = (key, opts) => num(`lens.barrel.${key}`, { ...opts, toUI: (v) => (v === undefined ? BARREL_DEFAULTS[key] : v) });
    const finishSel = select(EDGE_FINISHES.map((x) => [x, x]), barrel().finish || BARREL_DEFAULTS.finish, (v) => app.edit((d) => setPath(d, 'lens.barrel.finish', v), 'lens.barrel.finish'), { doc: 'lens.barrel.finish' });
    bind(() => { if (document.activeElement !== finishSel) finishSel.value = barrel().finish || BARREL_DEFAULTS.finish; });
    // The mount throat (lens.barrel.throat): off, it takes the barrel's fields; turning it on starts each field it does not set from the barrel's, so the render does not change until a field is edited.
    const throat = () => barrel().throat || {};
    const throatOn = checkbox(Boolean(throat().enabled), (v) => app.edit((d) => {
      const b = { ...BARREL_DEFAULTS, ...(d.lens.barrel || {}) };
      const fromBarrel = Object.fromEntries(THROAT_FIELDS.map((k) => [k, b[k]]));
      const own = d.lens.barrel?.throat && typeof d.lens.barrel.throat === 'object' ? d.lens.barrel.throat : {};
      d.lens.barrel = { ...(d.lens.barrel || {}), throat: { ...(v ? fromBarrel : {}), ...own, enabled: v } };
    }, 'lens.barrel.throat.enabled'), '', { doc: 'lens.barrel.throat.enabled' });
    bind(() => { throatOn.checked = Boolean(throat().enabled); });
    const throatField = (key, opts) => {
      const el = num(`lens.barrel.throat.${key}`, { ...opts, toUI: (v) => (v === undefined ? THROAT_DEFAULTS[key] : v) });
      bind(() => { el.style.opacity = throat().enabled ? '' : '0.45'; });
      return el;
    };
    const throatFinish = select(EDGE_FINISHES.map((x) => [x, x]), throat().finish || THROAT_DEFAULTS.finish, (v) => app.edit((d) => setPath(d, 'lens.barrel.throat.finish', v), 'lens.barrel.throat.finish'), { doc: 'lens.barrel.throat.finish' });
    bind(() => { if (document.activeElement !== throatFinish) throatFinish.value = throat().finish || THROAT_DEFAULTS.finish; throatFinish.disabled = !throat().enabled; });
    g.body.append(props([
      ['preset', presetSel],
      ['barrel', bool('lens.barrel.enabled', '', { doc: 'lens.barrel.enabled' })],
      ['gain', field('gain', { log: true, digits: 4, min: 0, max: 1e4, doc: 'lens.barrel.gain' })],
      ['clearance (mm)', field('clearanceMm', { step: 0.01, digits: 3, min: 0.001, doc: 'lens.barrel.clearanceMm' })],
      ['reflectance', field('reflectance', { step: 0.001, digits: 3, min: 0, max: 0.999, doc: 'lens.barrel.reflectance' })],
      ['roughness (nm)', field('roughnessNm', { step: 0.5, digits: 1, min: 0, doc: 'lens.barrel.roughnessNm' })],
      [costLabel('waviness (rad)', 'lens.barrel.wavinessRad'), field('wavinessRad', { step: 0.001, digits: 4, min: 0, max: 0.5, doc: 'lens.barrel.wavinessRad' })],
      ['waviness size (mm)', field('wavinessMm', { step: 0.05, digits: 2, min: 0.01, doc: 'lens.barrel.wavinessMm' })],
      [costLabel('grooves (um)', 'lens.barrel.grooveDepthUm'), field('grooveDepthUm', { step: 0.05, digits: 2, min: 0, doc: 'lens.barrel.grooveDepthUm' })],
      ['groove pitch (mm)', field('grooveMm', { step: 0.005, digits: 3, min: 0.001, doc: 'lens.barrel.grooveMm' })],
      ['groove orders', field('grooveOrders', { integer: true, step: 0.5, min: 0, max: 64, doc: 'lens.barrel.grooveOrders' })],
      ['seed', field('seed', { integer: true, step: 0.5, min: 0, doc: 'lens.barrel.seed' })],
      [costLabel('finish', 'lens.edgeFinish'), finishSel],
      ['walls', readout(() => {
        if (Array.isArray(doc().lens.walls)) return 'the wall list overrides the barrel';
        if (!doc().lens.barrel?.enabled) return 'off';
        const n = (app.rig?.lens.walls || []).length;
        return `${n} derived`;
      })],
      ['own throat', throatOn],
      ['throat clearance (mm)', throatField('clearanceMm', { step: 0.01, digits: 3, min: 0.001, doc: 'lens.barrel.throat.clearanceMm' })],
      ['throat reflectance', throatField('reflectance', { step: 0.001, digits: 3, min: 0, max: 0.999, doc: 'lens.barrel.throat.reflectance' })],
      ['throat roughness (nm)', throatField('roughnessNm', { step: 0.5, digits: 1, min: 0, doc: 'lens.barrel.throat.roughnessNm' })],
      ['throat waviness (rad)', throatField('wavinessRad', { step: 0.001, digits: 4, min: 0, max: 0.5, doc: 'lens.barrel.throat.wavinessRad' })],
      ['throat waviness size (mm)', throatField('wavinessMm', { step: 0.05, digits: 2, min: 0.01, doc: 'lens.barrel.throat.wavinessMm' })],
      ['throat grooves (um)', throatField('grooveDepthUm', { step: 0.05, digits: 2, min: 0, doc: 'lens.barrel.throat.grooveDepthUm' })],
      ['throat groove pitch (mm)', throatField('grooveMm', { step: 0.005, digits: 3, min: 0.001, doc: 'lens.barrel.throat.grooveMm' })],
      ['throat groove orders', throatField('grooveOrders', { integer: true, step: 0.5, min: 0, max: 64, doc: 'lens.barrel.throat.grooveOrders' })],
      ['throat finish', throatFinish],
      ['hood', rowCheck('hood', { doc: 'lens.hood.enabled' })],
      ['hood length (mm)', hoodField('lengthMm', { step: 1, digits: 1, min: 0.1, doc: 'lens.hood.lengthMm' })],
      ['auto opening', autoOpening],
      ['opening (mm)', opening],
      ['margin (deg)', hoodField('marginDeg', { step: 0.5, digits: 1, min: 0, max: 44, doc: 'lens.hood.marginDeg' })],
    ]));
    g.body.append(wallList());
    return g.el;
  }

  // Walls (lens.walls): coaxial cylinders in the air gaps and the mount throat, each adding a wall path "w-n" and blocking light past its radius.
  // A wall list, even an empty one, overrides the walls lens.barrel derives; it is the path for walls taken from a cutaway.
  function wallList() {
    const walls = doc().lens.walls || [];
    const listBody = h('div');
    const details = h('details', { class: 'wall-list' }, h('summary', { class: 'label', doc: 'rig.walls.list' }, `own wall list (${walls.length})`), listBody);
    if (walls.length) details.open = true;
    const g = { body: listBody, el: details };
    // A new wall goes in the air gap after the selected surface; with no surface selected, in the last gap, from the last surface to the sensor (the mount throat).
    // Its radius is 1 mm past the larger semi diameter of the gap, from vertex to vertex.
    const addWall = () => {
      const surfaces = app.rig.lens.surfaces;
      let k = app.view.selSurface >= 0 ? app.view.selSurface : surfaces.length - 1;
      while (k < surfaces.length - 1 && surfaces[k].glass !== 'air') k++;
      const a = surfaces[k];
      const b = surfaces[k + 1];
      const zEnd = b ? b.vertexZ : app.rig.sensor.z;
      app.edit((d) => {
        d.lens.walls = [...(d.lens.walls || []), {
          radiusMm: Number((Math.max(a.semiDiameter, b ? b.semiDiameter : 0) + 1).toFixed(4)),
          zStartMm: Number(a.vertexZ.toFixed(4)),
          zEndMm: Math.floor((zEnd - 1e-4) * 1e4) / 1e4,
          ...WALL_DEFAULTS,
        }];
        carryOverrides(d, {});
      });
    };
    // Removing the last wall keeps the empty list, which overrides the barrel, so the barrel does not derive its walls again; the reset button gives the walls back to the barrel.
    const removeWall = (n) => app.edit((d) => {
      d.lens.walls.splice(n, 1);
      carryOverrides(d, { wall: (i) => (i === n ? null : i > n ? i - 1 : i) });
    });
    const dropList = () => app.edit((d) => {
      delete d.lens.walls;
      carryOverrides(d, { wall: () => null });
    });
    const tools = h('div', { class: 'toolbar' },
      iconButton('plus', '', addWall, { doc: 'rig.walls.add' }),
      Array.isArray(doc().lens.walls) ? iconButton('reset', '', dropList, { doc: 'rig.walls.reset' }) : null,
      h('span', { class: 'grow' }),
      h('span', { class: 'label' }, 'adds a wall path w-n per wall'),
    );
    const table = h('table', { class: 'grid' },
      h('thead', null, h('tr', null,
        h('th', { class: 'r' }, '#'),
        h('th', { class: 'r', doc: 'lens.walls[].radiusMm' }, 'radius'),
        h('th', { class: 'r', doc: 'lens.walls[].zStartMm' }, 'z start'),
        h('th', { class: 'r', doc: 'lens.walls[].zEndMm' }, 'z end'),
        h('th', { class: 'r', doc: 'lens.walls[].reflectance' }, 'refl'),
        h('th', { class: 'r', doc: 'lens.walls[].roughnessNm' }, 'rough nm'),
        h('th', { doc: 'lens.walls[].finish' }, costLabel('finish', 'lens.edgeFinish')),
        h('th', null, ''),
      )),
    );
    const tbody = h('tbody');
    walls.forEach((w, n) => {
      tbody.append(h('tr', null,
        h('td', { class: 'r' }, String(n)),
        h('td', null, num(`lens.walls.${n}.radiusMm`, { step: 0.05, digits: 3, min: 0.01, doc: 'lens.walls[].radiusMm' })),
        h('td', null, num(`lens.walls.${n}.zStartMm`, { step: 0.05, digits: 3, doc: 'lens.walls[].zStartMm' })),
        h('td', null, num(`lens.walls.${n}.zEndMm`, { step: 0.05, digits: 3, doc: 'lens.walls[].zEndMm' })),
        h('td', null, num(`lens.walls.${n}.reflectance`, { step: 0.001, digits: 3, min: 0, max: 0.999, doc: 'lens.walls[].reflectance' })),
        h('td', null, num(`lens.walls.${n}.roughnessNm`, { step: 0.5, digits: 1, min: 0, doc: 'lens.walls[].roughnessNm' })),
        h('td', null, finishChoice(`lens.walls.${n}.finish`, 'none', '', 'lens.walls[].finish')),
        h('td', null, iconButton('trash', '', () => removeWall(n), { doc: 'rig.walls.remove' })),
      ));
      // The wall's surface (core/wallsurface.js) on a second row.
      tbody.append(h('tr', null,
        h('td', null, ''),
        h('td', { colspan: 7 }, h('div', { class: 'toolbar' },
          h('span', { class: 'label', doc: 'lens.walls[].wavinessRad' }, 'wavy'), num(`lens.walls.${n}.wavinessRad`, { toUI: (v) => (v === undefined ? WALL_SURFACE_DEFAULTS.wavinessRad : v), step: 0.001, digits: 4, min: 0, max: 0.5, doc: 'lens.walls[].wavinessRad' }),
          h('span', { class: 'label', doc: 'lens.walls[].wavinessMm' }, 'mm'), num(`lens.walls.${n}.wavinessMm`, { toUI: (v) => (v === undefined ? WALL_SURFACE_DEFAULTS.wavinessMm : v), step: 0.05, digits: 2, min: 0.01, doc: 'lens.walls[].wavinessMm' }),
          h('span', { class: 'label', doc: 'lens.walls[].grooveDepthUm' }, 'grooves um'), num(`lens.walls.${n}.grooveDepthUm`, { toUI: (v) => (v === undefined ? WALL_SURFACE_DEFAULTS.grooveDepthUm : v), step: 0.05, digits: 2, min: 0, doc: 'lens.walls[].grooveDepthUm' }),
          h('span', { class: 'label', doc: 'lens.walls[].grooveMm' }, 'pitch'), num(`lens.walls.${n}.grooveMm`, { toUI: (v) => (v === undefined ? WALL_SURFACE_DEFAULTS.grooveMm : v), step: 0.005, digits: 3, min: 0.001, doc: 'lens.walls[].grooveMm' }),
          h('span', { class: 'label', doc: 'lens.walls[].grooveOrders' }, 'orders'), num(`lens.walls.${n}.grooveOrders`, { toUI: (v) => (v === undefined ? WALL_SURFACE_DEFAULTS.grooveOrders : v), integer: true, step: 0.5, min: 0, max: 64, doc: 'lens.walls[].grooveOrders' }),
          h('span', { class: 'label', doc: 'lens.walls[].seed' }, 'seed'), num(`lens.walls.${n}.seed`, { toUI: (v) => (v === undefined ? WALL_SURFACE_DEFAULTS.seed : v), integer: true, step: 0.5, min: 0, doc: 'lens.walls[].seed' }),
        )),
      ));
    });
    table.append(tbody);
    const emptyList = 'The wall list is empty and overrides the barrel. The reset button returns the walls to the barrel.';
    g.body.append(tools, walls.length ? table : h('p', { class: 'label' }, Array.isArray(doc().lens.walls) ? emptyList : doc().lens.barrel?.enabled ? 'The walls come from the barrel. Adding a wall starts a list that overrides the barrel.' : 'The lens has no walls.'));
    return g.el;
  }

  // Edge scatter (lens.edgeFinish, core/edgescatter.js): the diffuse scatter of the light that dies at the rims and walls, off while no rim or wall has a finish.
  function edgeScatterGroup() {
    const sw = sectionSwitch(['edgeScatter']);
    const g = group('edgeScatter', 'Edge scatter', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    g.body.append(props([
      [costLabel('rim finish', 'lens.edgeFinish'), finishChoice('lens.edgeFinish', 'none', '', 'lens.edgeFinish')],
      ['gain', num('edgeScatter.gain', { log: true, digits: 4, min: 0, max: 1e4, doc: 'edgeScatter.gain' })],
      ['pupil samples', num('edgeScatter.pupilSamples', { integer: true, step: 0.5, min: EDGE_SCATTER_MIN_PUPIL_SAMPLES, max: EDGE_SCATTER_MAX_PUPIL_SAMPLES, doc: 'edgeScatter.pupilSamples' })],
      ['max samples', num('edgeScatter.maxSamples', { integer: true, log: true, digits: 0, min: 1, max: EDGE_SCATTER_MAX_SAMPLES, doc: 'edgeScatter.maxSamples' })],
      ['neighbors', num('edgeScatter.neighbors', { integer: true, step: 0.5, min: 1, max: EDGE_SCATTER_MAX_NEIGHBORS, doc: 'edgeScatter.neighbors' })],
      ['min splat (px)', num('edgeScatter.splatPixels', { step: 0.05, digits: 2, min: 0.01, doc: 'edgeScatter.splatPixels' })],
    ]));
    return g.el;
  }

  // Other groups.

  function irisGroup() {
    const g = group('iris', 'Iris', RIG_GROUP);
    // The barrel radius at the stop, the outer edge of the iris face: "auto" is the stop's semi diameter.
    const stopSd = () => (app.rig.lens.surfaces.find((x) => x.type === 'stop') || { semiDiameter: 1 }).semiDiameter;
    const barrelIsAuto = doc().iris.barrelRadius === undefined || doc().iris.barrelRadius === 'auto';
    const barrelAuto = checkbox(barrelIsAuto, (on) => app.edit((d) => {
      d.iris.barrelRadius = on ? 'auto' : Number(stopSd().toFixed(4));
    }), '', { doc: 'rig.iris.barrelAuto' });
    let barrelField;
    if (barrelIsAuto) {
      const resolved = scrub({ value: stopSd(), readonly: true, digits: 4, doc: 'iris.barrelRadius' });
      bind(() => resolved.set(stopSd()));
      barrelField = resolved.el;
    } else {
      barrelField = num('iris.barrelRadius', { step: 0.01, digits: 4, min: 0.01, doc: 'iris.barrelRadius' });
    }
    // With iris.mechanism on, normalization sets the rotation and the roundness from the blades' geometry at the f-number (docs/schema/iris.md), so those fields show the rig's values and do not edit.
    const rotation = num('iris.rotation', { step: 0.5, digits: 2, toUI: (r) => r * DEG, fromUI: (d) => d / DEG, doc: 'iris.rotation' });
    const roundness = num('iris.roundness', { step: 0.005, digits: 3, min: 0, max: 1, doc: 'iris.roundness' });
    const mechanismOn = () => !!getPath(doc(), 'iris.mechanism.enabled');
    const shaped = readout(() => (mechanismOn() && app.rig ? `${fmt(app.rig.iris.rotation * DEG, 2)} deg, roundness ${fmt(app.rig.iris.roundness, 3)}` : ''));
    bind(() => {
      for (const el of [rotation, roundness]) {
        if ('disabled' in el) el.disabled = mechanismOn();
        el.classList.toggle('dim', mechanismOn());
      }
    });
    const mech = (field, opts) => num(`iris.mechanism.${field}`, { step: 0.01, digits: 3, doc: `iris.mechanism.${field}`, ...opts });
    g.body.append(props([
      ['blades', num('iris.blades', { integer: true, step: 0.1, min: 0, max: 32, doc: 'iris.blades' })],
      ['f-number', keyed('iris.fNumber', { step: 0.02, digits: 2, min: 0.5, max: 64, doc: 'iris.fNumber' })],
      ['rotation (deg)', rotation],
      ['roundness', roundness],
      ['mechanism', bool('iris.mechanism.enabled', '', { doc: 'iris.mechanism.enabled' })],
      ['pivot radius', mech('pivotRadius', { min: 0.01 })],
      ['arm length', mech('armLength', { min: 0.01 })],
      ['edge radius', mech('edgeRadius', { min: 0.01 })],
      ['pivot rotation (deg)', num('iris.mechanism.rotation', { step: 0.5, digits: 2, toUI: (r) => r * DEG, fromUI: (d) => d / DEG, doc: 'iris.mechanism.rotation' })],
      ['opening', shaped],
      ['face reflectance', num('iris.faceReflectance', { step: 0.001, digits: 3, min: 0, max: 1, doc: 'iris.faceReflectance' })],
      ['barrel radius (mm)', h('div', { class: 'inline' }, barrelAuto, h('span', { class: 'label' }, 'auto'), barrelField)],
      ['entrance pupil', readout(() => {
        const p = app.paraxial;
        return p ? `${fmt(2 * p.entrancePupilRadius, 3)} mm at full stop` : '';
      })],
    ]));
    return g.el;
  }

  // The current frame number: with a sequence it moves to the nearest listed frame.
  function frameField() {
    const field = scrub({ value: app.frameNumber(), integer: true, step: 0.1, min: 0, doc: 'rig.animation.frame', onChange: (v) => { app.setFreeFrame(v); return true; } });
    bind(() => field.set(app.frameNumber()));
    return field.el;
  }

  function sensorGroup() {
    const g = group('sensor', 'Sensor', RIG_GROUP);
    const auto = doc().sensor.z === 'auto';
    const autoBox = checkbox(auto, (on) => app.edit((d) => {
      d.sensor.z = on ? 'auto' : Number(app.rig.sensor.z.toFixed(4));
    }), '', { doc: 'rig.sensor.zAuto' });
    let zField;
    if (auto) {
      const resolved = scrub({ value: app.rig.sensor.z, readonly: true, digits: 4, doc: 'sensor.z' });
      bind(() => resolved.set(app.rig.sensor.z));
      zField = resolved.el;
    } else {
      zField = num('sensor.z', { step: 0.01, digits: 4, doc: 'sensor.z' });
    }
    g.body.append(props([
      ['width, height (mm)', h('div', { class: 'multi' },
        num('sensor.width', { step: 0.05, digits: 3, min: 0.1, doc: 'sensor.width' }),
        num('sensor.height', { step: 0.05, digits: 3, min: 0.1, doc: 'sensor.height' }))],
      [costLabel('cols, rows', 'sensor.cols'), h('div', { class: 'multi' },
        num('sensor.cols', { integer: true, step: 1, min: 1, max: 16384, doc: 'sensor.cols' }),
        num('sensor.rows', { integer: true, step: 1, min: 1, max: 16384, doc: 'sensor.rows' }))],
      ['z (mm)', h('div', { class: 'inline' }, autoBox, h('span', { class: 'label' }, 'auto'), zField)],
      ['efl, bfl', readout(() => {
        const p = app.paraxial;
        return p ? `${fmt(p.efl, 3)}  ${fmt(p.bfl, 3)} mm` : '';
      })],
      // The frame the keyed values are read at; a loaded sequence sets it.
      ['frame', frameField()],
      h('div', { class: 'subhead' }, 'Active area'),
      ['enabled', bool('sensor.activeArea.enabled', '', { doc: 'sensor.activeArea.enabled' })],
      ['width, height (mm)', h('div', { class: 'multi' }, areaSize('widthMm', 'width', 'rig.sensor.activeArea.widthAuto', 'sensor.activeArea.widthMm'), areaSize('heightMm', 'height', 'rig.sensor.activeArea.heightAuto', 'sensor.activeArea.heightMm'))],
      ['offset x, y (mm)', h('div', { class: 'multi' },
        num('sensor.activeArea.offsetXMm', { step: 0.01, digits: 3, doc: 'sensor.activeArea.offsetXMm' }),
        num('sensor.activeArea.offsetYMm', { step: 0.01, digits: 3, doc: 'sensor.activeArea.offsetYMm' }))],
      h('div', { class: 'subhead' }, 'Sensor stack'),
      plateTable(),
    ]));
    return g.el;
  }

  // An active area size field: a number, or "auto" (null) for the sensor's own size, with a checkbox that switches between them.
  // autoDoc and fieldDoc name the documentation entries of the checkbox and the field.
  function areaSize(key, what, autoDoc, fieldDoc) {
    const path = `sensor.activeArea.${key}`;
    const auto = getPath(doc(), path) === null || getPath(doc(), path) === undefined;
    const box = checkbox(auto, (on) => app.edit((d) => setPath(d, path, on ? null : d.sensor[what])), '', { doc: autoDoc });
    const field = auto ? h('span', { class: 'dim' }, 'auto') : num(path, { step: 0.05, digits: 3, min: 0.1, doc: fieldDoc });
    return h('div', { class: 'inline' }, box, field);
  }

  // The plates of sensor.stack, scene side first, as a table: thickness, glass, coating, and gap to the next plate or the sensor.
  function plateTable() {
    const plates = doc().sensor.stack || [];
    const tbody = h('tbody');
    plates.forEach((p, k) => {
      const at = `sensor.stack.${k}`;
      const glassSel = select(Object.keys(CATALOG).map((n) => [n, n]).concat(typeof p.glass === 'string' && !(p.glass in CATALOG) ? [[p.glass, `${p.glass} (unknown)`]] : []).concat(typeof p.glass === 'object' ? [['__custom', 'custom']] : []),
        typeof p.glass === 'string' ? p.glass : '__custom', (v) => { if (v !== '__custom') app.edit((d) => { d.sensor.stack[k].glass = v; }); }, { doc: 'sensor.stack[].glass' });
      const choice = coatingChoice(p.coating);
      const choices = COATING_CHOICES.some(([v]) => v === choice) ? COATING_CHOICES : [...COATING_CHOICES, [choice, choice]];
      const coatSel = select(choices, choice, (v) => app.edit((d) => { d.sensor.stack[k].coating = coatingFor(v, d.sensor.stack[k].coating); }), { doc: 'sensor.stack[].coating' });
      tbody.append(h('tr', null,
        h('td', { class: 'idx' }, String(k)),
        h('td', null, num(`${at}.thicknessMm`, { step: 0.01, digits: 3, min: 0.001, doc: 'sensor.stack[].thicknessMm' })),
        h('td', null, glassSel),
        h('td', null, coatSel),
        h('td', null, num(`${at}.gapMm`, { step: 0.01, digits: 3, min: 0, doc: 'sensor.stack[].gapMm' })),
        h('td', null, iconButton('minus', '', () => app.edit((d) => { d.sensor.stack.splice(k, 1); }), { doc: 'rig.stack.remove' })),
      ));
    });
    const add = iconButton('plus', '', () => app.edit((d) => {
      if (!Array.isArray(d.sensor.stack)) d.sensor.stack = [];
      if (d.sensor.stack.length < SENSOR_STACK_MAX_PLATES) d.sensor.stack.push(defaultPlate());
    }), { doc: 'rig.stack.add' });
    const table = h('table', { class: 'grid', doc: 'sensor.stack' },
      h('thead', null, h('tr', null, h('th', { class: 'r' }, '#'), h('th', { class: 'r' }, 'thick'), h('th', null, 'glass'), h('th', null, 'coat'), h('th', { class: 'r' }, 'gap'), h('th'))),
      tbody,
    );
    return h('div', { style: { gridColumn: '1 / -1' } }, table, h('div', { class: 'toolbar' }, add, h('span', { class: 'label' }, plates.length ? `${plates.length} plates` : 'no plates')));
  }

  // The camera.fit select: the sources pane sizes the sensor from the camera again (app.applyLensFit), else the field alone changes.
  function fitChoice() {
    const el = select([['camera', 'Fit to camera'], ['physical', 'Physical']], String(getPath(doc(), 'camera.fit')), (v) => {
      if (app.applyLensFit) app.applyLensFit(v);
      else app.edit((d) => { d.camera.fit = v; }, 'camera.fit');
    }, { doc: 'camera.fit' });
    bind(() => { if (document.activeElement !== el) el.value = String(getPath(doc(), 'camera.fit')); });
    return el;
  }

  function cameraGroup() {
    const g = group('camera', 'Camera', RIG_GROUP);
    const presets = select([['', 'preset'], ...UNIT_PRESETS], '', (v) => {
      if (v) app.edit((d) => { d.camera.sceneUnitToMm = Number(v); });
      presets.value = '';
    }, { doc: 'rig.camera.unitPreset' });
    g.body.append(props([
      ['scene unit (mm)', h('div', { class: 'inline' }, num('camera.sceneUnitToMm', { log: true, digits: 4, min: 1e-6, doc: 'camera.sceneUnitToMm' }), presets)],
      ['lens fit', fitChoice()],
    ]));
    return g.el;
  }

  // A checkbox bound to a document path, with the doc key opts.doc.
  function docBool(path, { doc: key }) {
    const el = checkbox(getPath(doc(), path), (v) => app.edit((d) => setPath(d, path, v)), undefined, { doc: key });
    bind(() => { el.checked = !!getPath(doc(), path); });
    return el;
  }

  // A menu bound to a document path, with the doc key opts.doc.
  // opts.after(d), when given, runs on the document after the value is set, in the same edit.
  function docChoice(path, options, { parse = (v) => v, doc: key, after = null }) {
    const el = select(options, String(getPath(doc(), path)), (v) => app.edit((d) => {
      setPath(d, path, parse(v));
      if (after) after(d);
    }), { doc: key });
    bind(() => { if (document.activeElement !== el) el.value = String(getPath(doc(), path)); });
    return el;
  }

  // A text field bound to a document path, committed on change, with the doc key opts.doc.
  function docText(path, { doc: key }) {
    const el = h('input', { type: 'text', spellcheck: false, doc: key, onchange: () => app.edit((d) => setPath(d, path, el.value.trim())) });
    bind(() => { if (document.activeElement !== el) el.value = getPath(doc(), path) || ''; });
    return el;
  }

  function ghostsGroup() {
    const sw = sectionSwitch(['ghosts']);
    const g = group('ghosts', 'Ghosts', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    const list = app.ghosts;
    bind(() => g.setCount(`${app.ghosts.filter((x) => x.enabled).length} / ${app.ghosts.length}`));
    g.body.append(props([
      ['max reflections', docChoice('ghosts.maxReflections', [['0', '0'], ['2', '2'], ['4', '4'], ['6', '6']], { parse: Number, doc: 'ghosts.maxReflections' })],
      [costLabel('min energy', 'ghosts.minEnergy'), num('ghosts.minEnergy', { log: true, digits: 4, min: 1e-12, doc: 'ghosts.minEnergy' })],
      [costLabel('grid size', 'ghosts.gridSize'), num('ghosts.gridSize', { integer: true, step: 0.5, min: 2, max: 512, doc: 'ghosts.gridSize' })],
      ['culled grid size', num('ghosts.culledGridSize', { integer: true, step: 0.5, min: 0, max: 512, doc: 'ghosts.culledGridSize' })],
      ['cull fade (stops)', num('ghosts.cullFadeStops', { step: 0.25, min: 0, max: 8, doc: 'ghosts.cullFadeStops' })],
      ['cell pixels', num('ghosts.cellPixels', { step: 0.5, min: 0, max: 64, doc: 'ghosts.cellPixels' })],
      ['edge diffraction', docBool('ghosts.edgeDiffraction', { doc: 'ghosts.edgeDiffraction' })],
    ]));
    const tools = h('div', { class: 'toolbar' },
      iconButton('eye', '', () => setAllGhosts(true), { doc: 'ghosts.allOn' }),
      iconButton('eyeOff', '', () => setAllGhosts(false), { doc: 'ghosts.allOff' }),
      iconButton('reset', '', () => app.edit((d) => { d.ghosts.overrides = {}; }), { doc: 'ghosts.resetOverrides' }),
      h('span', { class: 'grow' }),
    );
    const table = h('table', { class: 'grid', doc: 'ghosts.list' },
      h('colgroup', null,
        h('col', { style: { width: '54px' } }),
        h('col', { style: { width: '26px' } }),
        h('col', { style: { width: '70px' } }),
        h('col'),
      ),
      h('thead', null, h('tr', null,
        h('th', null, 'id'),
        h('th', { class: 'c' }, 'on'),
        h('th', { class: 'r' }, 'gain'),
        h('th', null, 'tint r g b'),
      )),
    );
    const tbody = h('tbody');
    const groupOf = new Map();
    for (const grp of ghostGroups(list.map((x) => x.id), app.rig?.lens)) {
      const rows = grp.ids.map((id) => ghostRow(id));
      const chev = icon(ICONS.chevron, 'chev');
      const ghostsOf = () => grp.ids.map((id) => app.ghosts.find((x) => x.id === id)).filter(Boolean);
      const on = checkbox(true, (v) => app.edit((d) => { for (const id of grp.ids) override(d, id).enabled = v; }), undefined, { doc: 'ghosts.group.enabled' });
      const count = h('span', { class: 'label' });
      const tr = h('tr', { class: 'ghost-group' },
        h('td', { colspan: 4 }, h('div', { class: 'inline' }, chev, on, h('span', { class: 'txt' }, grp.label), count)));
      const setOpen = (open) => {
        if (open) openGhostGroups.add(grp.key);
        else openGhostGroups.delete(grp.key);
        tr.classList.toggle('closed', !open);
        for (const r of rows) r.classList.toggle('hidden', !open);
      };
      setOpen(openGhostGroups.has(grp.key));
      tr.addEventListener('click', (e) => {
        if (e.target.closest('input')) return;
        setOpen(!openGhostGroups.has(grp.key));
      });
      bind(() => {
        const gs = ghostsOf();
        const enabled = gs.filter((x) => x.enabled).length;
        on.checked = enabled === gs.length;
        on.indeterminate = enabled > 0 && enabled < gs.length;
        count.textContent = `${enabled} / ${gs.length}`;
      });
      for (const id of grp.ids) groupOf.set(id, () => setOpen(true));
      tbody.append(tr, ...rows);
    }
    revealGhost = (id) => groupOf.get(id)?.();
    table.append(tbody);
    g.body.append(tools, h('div', { class: 'ghostlist' }, table));
    return g.el;
  }

  function override(d, id) {
    if (!d.ghosts.overrides || typeof d.ghosts.overrides !== 'object') d.ghosts.overrides = {};
    const cur = app.ghosts.find((x) => x.id === id) || { enabled: true, gain: 1, tint: [1, 1, 1] };
    if (!d.ghosts.overrides[id]) {
      d.ghosts.overrides[id] = { enabled: cur.enabled, gain: cur.gain, tint: cur.tint.slice() };
    }
    return d.ghosts.overrides[id];
  }

  function ghostField(id, read, write, opts) {
    const field = scrub({
      ...opts,
      value: read(),
      onChange: (v, final) => {
        app.edit((d) => write(override(d, id), v), `ghost.${id}.${opts.key}`);
        if (final) field.el.blur();
      },
    });
    bind(() => field.set(read()));
    return field.el;
  }

  function ghostRow(id) {
    const ghost = () => app.ghosts.find((x) => x.id === id) || { enabled: true, gain: 1, tint: [1, 1, 1] };
    const on = checkbox(ghost().enabled, (v) => app.edit((d) => { override(d, id).enabled = v; }), undefined, { doc: 'ghosts.overrides[].enabled' });
    const swatch = h('span', { class: 'swatch' });
    const tintField = (c) => ghostField(id, () => ghost().tint[c], (o, v) => { o.tint[c] = v; },
      { key: 'tint' + c, step: 0.005, digits: 3, min: 0, doc: 'ghosts.overrides[].tint[]' });
    const tr = h('tr', null,
      h('td', { class: 'txt' }, id),
      h('td', { class: 'c' }, on),
      h('td', null, ghostField(id, () => ghost().gain, (o, v) => { o.gain = v; }, { key: 'gain', step: 0.01, digits: 3, min: 0, doc: 'ghosts.overrides[].gain' })),
      h('td', null, h('div', { class: 'tint' }, swatch, tintField(0), tintField(1), tintField(2))),
    );
    bind(() => {
      const g = ghost();
      on.checked = g.enabled;
      tr.classList.toggle('off', !g.enabled);
      const max = Math.max(1e-6, ...g.tint);
      const c = g.tint.map((x) => Math.round(255 * Math.pow(Math.max(0, x) / max, 1 / 2.2)));
      swatch.style.background = `rgb(${c[0]}, ${c[1]}, ${c[2]})`;
    });
    tr.addEventListener('mouseenter', () => app.setView({ hoverGhost: id }));
    tr.addEventListener('mouseleave', () => { if (app.view.hoverGhost === id) app.setView({ hoverGhost: null }); });
    tr.addEventListener('click', (e) => {
      if (e.target.closest('input')) return;
      app.setView({ selGhost: app.view.selGhost === id ? null : id });
    });
    ghostRows.set(id, tr);
    return tr;
  }

  function setAllGhosts(enabled) {
    app.edit((d) => {
      for (const g of app.ghosts) override(d, g.id).enabled = enabled;
    });
  }

  function starburstGroup() {
    const sw = sectionSwitch(['starburst']);
    const g = group('starburst', 'Starburst', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    // With render.waveImage on, the starburst draws each source's far field from its traced pupil (docs/schema/starburst.md), so the pattern's gain, size, falloff, and field dependence do not apply.
    const gain = num('starburst.gain', { step: 0.01, digits: 3, min: 0, doc: 'starburst.gain' });
    const size = num('starburst.size', { log: true, digits: 3, min: 0.01, max: 100, doc: 'starburst.size' });
    const falloff = num('starburst.falloff', { step: 0.02, digits: 2, min: 0, max: 64, doc: 'starburst.falloff' });
    const field = docBool('starburst.fieldDependent', { doc: 'starburst.fieldDependent' });
    const note = h('span', { class: 'dim' }, 'from the traced pupil while wave image is on');
    g.body.append(props([
      ['enabled', docBool('starburst.enabled', { doc: 'starburst.enabled' })],
      ['far field', note],
      ['gain', gain],
      ['size', size],
      ['falloff', falloff],
      [costLabel('field dependent', 'starburst.fieldDependent'), field],
    ]));
    bind(() => {
      const wave = !!getPath(doc(), 'render.waveImage');
      for (const el of [gain, size, falloff, field]) {
        if ('disabled' in el) el.disabled = wave;
        el.classList.toggle('dim', wave);
      }
      note.closest('tr')?.classList.toggle('hidden', !wave);
    });
    return g.el;
  }

  function glareGroup() {
    const sw = sectionSwitch(['glare']);
    const g = group('glare', 'Glare', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    g.body.append(props([
      ['enabled', docBool('glare.enabled', { doc: 'glare.enabled' })],
      ['gain', num('glare.gain', { step: 0.01, digits: 3, min: 0, doc: 'glare.gain' })],
      ['fraction', num('glare.fraction', { log: true, digits: 4, min: 1e-5, max: 1, doc: 'glare.fraction' })],
      ['exponent', num('glare.exponent', { step: 0.01, digits: 2, min: 0.1, max: 8, doc: 'glare.exponent' })],
      ['theta0 (deg)', num('glare.thetaZero', { log: true, digits: 4, min: 1e-4, max: 10, doc: 'glare.thetaZero' })],
      ['veil', num('glare.veil', { log: true, digits: 4, min: 0, max: 1, doc: 'glare.veil' })],
    ]));
    return g.el;
  }

  // Dust, scratches, smudge, haze, and water drops on the front and rear elements, dust and drops on a pane in front of the lens, and dust on an inner surface (rig.contamination, core/contamination.js).
  // The front and rear rows share their doc keys, written contamination.elements[].<component>.<field>.
  function contaminationGroup() {
    const sw = sectionSwitch(['contamination']);
    const g = group('contamination', 'Contamination', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    const rows = [];
    const tex = (at, key) => ['texture', docText(`${at}.texture`, { doc: key })];
    const seed = (at, key) => ['seed', num(`${at}.seed`, { integer: true, step: 0.1, min: 0, max: 4294967295, doc: key })];
    // The preset menu (core/contaminationpresets.js) sets both elements in one choice; any field edited by hand after it reads as custom.
    const presetSel = select([...Object.entries(CONTAMINATION_PRESETS).map(([k, p]) => [k, p.label]), ['custom', 'custom']], contaminationPresetOf(app.doc.contamination), (v) => {
      if (v === 'custom') return;
      app.edit((d) => { d.contamination = withContaminationPreset(d.contamination, v); }, 'contamination');
    }, { doc: 'contamination.preset' });
    // The menu's tooltip is the note of the preset it shows, a live message that replaces its doc text.
    const presetTitle = () => CONTAMINATION_PRESETS[contaminationPresetOf(app.doc.contamination)]?.note || 'The contamination fields set by hand';
    presetSel.title = presetTitle();
    bind(() => {
      if (document.activeElement !== presetSel) presetSel.value = contaminationPresetOf(app.doc.contamination);
      presetSel.title = presetTitle();
    });
    rows.push(['preset', presetSel]);
    rows.push(['gain', num('contamination.gain', { log: true, digits: 4, min: 0, max: 1e4, doc: 'contamination.gain' })]);
    rows.push(['min value', num('contamination.minValue', { log: true, digits: 6, min: 0, max: 1, doc: 'contamination.minValue' })]);
    for (const [e, label] of [['front', 'Front element'], ['rear', 'Rear element']]) {
      const at = `contamination.${e}`;
      rows.push(
        h('div', { class: 'subhead' }, `${label}: dust`),
        ['enabled', docBool(`${at}.dust.enabled`, { doc: 'contamination.elements[].dust.enabled' })],
        ['level', num(`${at}.dust.level`, { log: true, digits: 0, min: 2, max: 5000, doc: 'contamination.elements[].dust.level' })],
        ['min size (um)', num(`${at}.dust.minSizeUm`, { log: true, digits: 1, min: 1, max: 1000, doc: 'contamination.elements[].dust.minSizeUm' })],
        ['diffuse', num(`${at}.dust.diffuse`, { step: 0.01, digits: 2, min: 0, max: 1, doc: 'contamination.elements[].dust.diffuse' })],
        seed(`${at}.dust`, 'contamination.elements[].dust.seed'), tex(`${at}.dust`, 'contamination.elements[].dust.texture'),
        h('div', { class: 'subhead' }, `${label}: scratches`),
        ['enabled', docBool(`${at}.scratches.enabled`, { doc: 'contamination.elements[].scratches.enabled' })],
        ['count', num(`${at}.scratches.count`, { integer: true, step: 0.1, min: 0, max: 256, doc: 'contamination.elements[].scratches.count' })],
        ['length (mm)', num(`${at}.scratches.lengthMm`, { log: true, digits: 2, min: 0.01, max: 200, doc: 'contamination.elements[].scratches.lengthMm' })],
        ['width (um)', num(`${at}.scratches.widthUm`, { log: true, digits: 2, min: 0.1, max: 1000, doc: 'contamination.elements[].scratches.widthUm' })],
        ['angle (deg)', num(`${at}.scratches.angle`, { step: 0.5, digits: 1, doc: 'contamination.elements[].scratches.angle' })],
        ['spread (deg)', num(`${at}.scratches.angleSpread`, { step: 0.5, digits: 1, min: 0, max: 180, doc: 'contamination.elements[].scratches.angleSpread' })],
        ['width variation', num(`${at}.scratches.widthVariation`, { step: 0.05, digits: 2, min: 0, max: 2, doc: 'contamination.elements[].scratches.widthVariation' })],
        ['arc radius (mm)', num(`${at}.scratches.arcRadiusMm`, { digits: 1, min: 0, max: 500, doc: 'contamination.elements[].scratches.arcRadiusMm' })],
        ['strength', num(`${at}.scratches.strength`, { step: 0.01, digits: 2, min: 0, max: 1, doc: 'contamination.elements[].scratches.strength' })],
        seed(`${at}.scratches`, 'contamination.elements[].scratches.seed'), tex(`${at}.scratches`, 'contamination.elements[].scratches.texture'),
        h('div', { class: 'subhead' }, `${label}: smudge`),
        ['enabled', docBool(`${at}.smudge.enabled`, { doc: 'contamination.elements[].smudge.enabled' })],
        ['radius (mm)', num(`${at}.smudge.radiusMm`, { log: true, digits: 2, min: 0.1, max: 200, doc: 'contamination.elements[].smudge.radiusMm' })],
        ['thickness (nm)', num(`${at}.smudge.thicknessNm`, { step: 1, digits: 0, min: 0, max: 10000, doc: 'contamination.elements[].smudge.thicknessNm' })],
        ['rms (nm)', num(`${at}.smudge.rmsNm`, { step: 0.5, digits: 1, min: 0, max: 1000, doc: 'contamination.elements[].smudge.rmsNm' })],
        ['streak width (um)', num(`${at}.smudge.streakWidthUm`, { log: true, digits: 2, min: 0.1, max: 1000, doc: 'contamination.elements[].smudge.streakWidthUm' })],
        ['streak length (um)', num(`${at}.smudge.streakLengthUm`, { log: true, digits: 1, min: 0.1, max: 100000, doc: 'contamination.elements[].smudge.streakLengthUm' })],
        ['wipe angle (deg)', num(`${at}.smudge.wipeAngle`, { step: 0.5, digits: 1, doc: 'contamination.elements[].smudge.wipeAngle' })],
        ['wipe radius (mm)', num(`${at}.smudge.wipeRadiusMm`, { digits: 1, min: 0, max: 500, doc: 'contamination.elements[].smudge.wipeRadiusMm' })],
        ['ridges', num(`${at}.smudge.ridgeCount`, { integer: true, step: 0.2, min: 0, max: 400, doc: 'contamination.elements[].smudge.ridgeCount' })],
        ['ridge thickness (nm)', num(`${at}.smudge.ridgeThicknessNm`, { step: 5, digits: 0, min: 0, max: 5000, doc: 'contamination.elements[].smudge.ridgeThicknessNm' })],
        ['ridge width (um)', num(`${at}.smudge.ridgeWidthUm`, { log: true, digits: 1, min: 1, max: 1000, doc: 'contamination.elements[].smudge.ridgeWidthUm' })],
        ['tail exponent', num(`${at}.smudge.tailExponent`, { step: 0.1, digits: 2, min: 0, max: 8, doc: 'contamination.elements[].smudge.tailExponent' })],
        ['index', num(`${at}.smudge.index`, { step: 0.001, digits: 3, min: 1, max: 3, doc: 'contamination.elements[].smudge.index' })],
        seed(`${at}.smudge`, 'contamination.elements[].smudge.seed'), tex(`${at}.smudge`, 'contamination.elements[].smudge.texture'),
        h('div', { class: 'subhead' }, `${label}: haze`),
        ['enabled', docBool(`${at}.haze.enabled`, { doc: 'contamination.elements[].haze.enabled' })],
        ['rms (nm)', num(`${at}.haze.rmsNm`, { step: 0.5, digits: 1, min: 0, max: 1000, doc: 'contamination.elements[].haze.rmsNm' })],
        ['correlation (um)', num(`${at}.haze.correlationUm`, { log: true, digits: 2, min: 0.1, max: 1000, doc: 'contamination.elements[].haze.correlationUm' })],
        ['index', num(`${at}.haze.index`, { step: 0.001, digits: 3, min: 1, max: 3, doc: 'contamination.elements[].haze.index' })],
        tex(`${at}.haze`, 'contamination.elements[].haze.texture'),
        h('div', { class: 'subhead' }, `${label}: drops`),
        ['enabled', docBool(`${at}.drops.enabled`, { doc: 'contamination.elements[].drops.enabled' })],
        ['coverage', num(`${at}.drops.coverage`, { step: 0.005, digits: 3, min: 0, max: 0.9, doc: 'contamination.elements[].drops.coverage' })],
        ['min radius (mm)', num(`${at}.drops.radiusMinMm`, { log: true, digits: 3, min: 0.01, max: 10, doc: 'contamination.elements[].drops.radiusMinMm' })],
        ['max radius (mm)', num(`${at}.drops.radiusMaxMm`, { log: true, digits: 3, min: 0.01, max: 10, doc: 'contamination.elements[].drops.radiusMaxMm' })],
        ['contact angle (deg)', num(`${at}.drops.contactAngle`, { step: 0.5, digits: 1, min: 1, max: 90, doc: 'contamination.elements[].drops.contactAngle' })],
        seed(`${at}.drops`, 'contamination.elements[].drops.seed'),
      );
    }
    rows.push(
      h('div', { class: 'subhead' }, 'Pane'),
      ['distance (mm)', num('contamination.pane.distanceMm', { log: true, digits: 1, min: 1, max: 10000, doc: 'contamination.pane.distanceMm' })],
      ['index', num('contamination.pane.index', { step: 0.001, digits: 3, min: 1, max: 3, doc: 'contamination.pane.index' })],
      h('div', { class: 'subhead' }, 'Pane: drops'),
      ['enabled', docBool('contamination.pane.drops.enabled', { doc: 'contamination.pane.drops.enabled' })],
      ['coverage', num('contamination.pane.drops.coverage', { step: 0.005, digits: 3, min: 0, max: 0.9, doc: 'contamination.pane.drops.coverage' })],
      ['min radius (mm)', num('contamination.pane.drops.radiusMinMm', { log: true, digits: 3, min: 0.01, max: 10, doc: 'contamination.pane.drops.radiusMinMm' })],
      ['max radius (mm)', num('contamination.pane.drops.radiusMaxMm', { log: true, digits: 3, min: 0.01, max: 10, doc: 'contamination.pane.drops.radiusMaxMm' })],
      ['contact angle (deg)', num('contamination.pane.drops.contactAngle', { step: 0.5, digits: 1, min: 1, max: 90, doc: 'contamination.pane.drops.contactAngle' })],
      seed('contamination.pane.drops', 'contamination.pane.drops.seed'),
      h('div', { class: 'subhead' }, 'Pane: dust'),
      ['enabled', docBool('contamination.pane.dust.enabled', { doc: 'contamination.pane.dust.enabled' })],
      ['level', num('contamination.pane.dust.level', { log: true, digits: 0, min: 2, max: 5000, doc: 'contamination.pane.dust.level' })],
      ['min size (um)', num('contamination.pane.dust.minSizeUm', { log: true, digits: 1, min: 1, max: 1000, doc: 'contamination.pane.dust.minSizeUm' })],
      ['diffuse', num('contamination.pane.dust.diffuse', { step: 0.01, digits: 2, min: 0, max: 1, doc: 'contamination.pane.dust.diffuse' })],
      seed('contamination.pane.dust', 'contamination.pane.dust.seed'),
      h('div', { class: 'subhead' }, 'Inner surface: dust'),
      ['surface', num('contamination.inner.surface', { integer: true, step: 0.5, min: 1, max: 200, doc: 'contamination.inner.surface' })],
      ['enabled', docBool('contamination.inner.dust.enabled', { doc: 'contamination.inner.dust.enabled' })],
      ['level', num('contamination.inner.dust.level', { log: true, digits: 0, min: 2, max: 5000, doc: 'contamination.inner.dust.level' })],
      ['min size (um)', num('contamination.inner.dust.minSizeUm', { log: true, digits: 1, min: 1, max: 1000, doc: 'contamination.inner.dust.minSizeUm' })],
      ['diffuse', num('contamination.inner.dust.diffuse', { step: 0.01, digits: 2, min: 0, max: 1, doc: 'contamination.inner.dust.diffuse' })],
      seed('contamination.inner.dust', 'contamination.inner.dust.seed'),
    );
    g.body.append(props(rows));
    return g.el;
  }

  // Sensor reflection ghosts, bloom, and halation (sensor.reflectance, sensor.bloom, sensor.halation).
  function sensorArtifactsGroup() {
    const sw = sectionSwitch(['bloom', 'halation', 'dust']);
    const g = group('sensorArtifacts', 'Sensor artifacts', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    const tint = (c) => num(`sensor.halation.tint.${c}`, { step: 0.005, digits: 3, min: 0, doc: 'sensor.halation.tint[]' });
    g.body.append(props([
      ['reflectance', num('sensor.reflectance', { step: 0.001, digits: 4, min: 0, max: 1, doc: 'sensor.reflectance' })],
      h('div', { class: 'subhead' }, 'IR cut filter'),
      ['enabled', docBool('sensor.irCut.enabled', { doc: 'sensor.irCut.enabled' })],
      ['edge (nm)', num('sensor.irCut.edgeNm', { step: 1, digits: 0, min: 380, max: 900, doc: 'sensor.irCut.edgeNm' })],
      ['width (nm)', num('sensor.irCut.widthNm', { step: 0.5, digits: 1, min: 0.5, max: 200, doc: 'sensor.irCut.widthNm' })],
      ['reflectance', num('sensor.irCut.reflectance', { step: 0.01, digits: 3, min: 0, max: 1, doc: 'sensor.irCut.reflectance' })],
      h('div', { class: 'subhead' }, 'Bloom'),
      ['enabled', docBool('sensor.bloom.enabled', { doc: 'sensor.bloom.enabled' })],
      ['gain', num('sensor.bloom.gain', { step: 0.005, digits: 3, min: 0, doc: 'sensor.bloom.gain' })],
      ['radius (px)', num('sensor.bloom.radiusPx', { log: true, digits: 3, min: 0.1, max: 256, doc: 'sensor.bloom.radiusPx' })],
      ['threshold', num('sensor.bloom.threshold', { log: true, digits: 4, min: 0, max: 1e6, doc: 'sensor.bloom.threshold' })],
      ['tail fraction', num('sensor.bloom.tailFraction', { step: 0.01, digits: 3, min: 0, max: 1, doc: 'sensor.bloom.tailFraction' })],
      ['tail exponent', num('sensor.bloom.tailExponent', { step: 0.05, digits: 2, min: 2.05, max: 8, doc: 'sensor.bloom.tailExponent' })],
      h('div', { class: 'subhead' }, 'Halation (film)'),
      ['enabled', docBool('sensor.halation.enabled', { doc: 'sensor.halation.enabled' })],
      ['gain', num('sensor.halation.gain', { step: 0.005, digits: 3, min: 0, doc: 'sensor.halation.gain' })],
      ['radius (px)', num('sensor.halation.radiusPx', { log: true, digits: 3, min: 2, max: 1024, doc: 'sensor.halation.radiusPx' })],
      ['tint r g b', h('div', { class: 'multi' }, tint(0), tint(1), tint(2))],
      h('div', { class: 'subhead' }, 'Sensor dust'),
      ['enabled', docBool('sensor.dust.enabled', { doc: 'sensor.dust.enabled' })],
      ['gain', num('sensor.dust.gain', { step: 0.01, digits: 2, min: 0, doc: 'sensor.dust.gain' })],
      ['level', num('sensor.dust.level', { log: true, digits: 0, min: 2, max: 5000, doc: 'sensor.dust.level' })],
      ['min size (um)', num('sensor.dust.minSizeUm', { log: true, digits: 1, min: 1, max: 1000, doc: 'sensor.dust.minSizeUm' })],
      ['distance (mm)', num('sensor.dust.distanceMm', { log: true, digits: 2, min: 0.01, max: 20, doc: 'sensor.dust.distanceMm' })],
      ['seed', num('sensor.dust.seed', { integer: true, step: 0.1, min: 0, max: 4294967295, doc: 'sensor.dust.seed' })],
      ['texture', docText('sensor.dust.texture', { doc: 'sensor.dust.texture' })],
      ['display', docChoice('sensor.dust.display', [['apply', 'apply to layers'], ['map', 'show gain map']], { doc: 'sensor.dust.display' })],
    ]));
    return g.el;
  }

  // In focus blur of the plate by the field varying PSF of the direct path (rig.lensBlur, core/psf.js).
  function lensBlurGroup() {
    const sw = sectionSwitch(['lensBlur']);
    const g = group('lensBlur', 'Lens blur', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    const field = (i) => num(`lensBlur.fieldSamples.${i}`, { integer: true, step: 0.1, min: 2, max: LENS_BLUR_MAX_FIELD_SAMPLES, doc: 'lensBlur.fieldSamples[]' });
    g.body.append(props([
      [costLabel('enabled', 'lensBlur.enabled'), docBool('lensBlur.enabled', { doc: 'lensBlur.enabled' })],
      ['mix', num('lensBlur.mix', { step: 0.01, digits: 3, min: 0, max: 1, doc: 'lensBlur.mix' })],
      ['field cols rows', h('div', { class: 'multi' }, field(0), field(1))],
      ['pupil samples', num('lensBlur.pupilSamples', { integer: true, step: 0.5, min: LENS_BLUR_MIN_PUPIL_SAMPLES, max: LENS_BLUR_MAX_PUPIL_SAMPLES, doc: 'lensBlur.pupilSamples' })],
      ['max radius (px)', num('lensBlur.maxRadiusPx', { integer: true, step: 0.1, min: 0, max: LENS_BLUR_MAX_RADIUS_PX, doc: 'lensBlur.maxRadiusPx' })],
      ['diffraction', docBool('lensBlur.diffraction', { doc: 'lensBlur.diffraction' })],
      ['edge', docChoice('lensBlur.edge', LENS_BLUR_EDGES.map((x) => [x, x]), { doc: 'lensBlur.edge' })],
    ]));
    return g.el;
  }

  // The focus distance, and the defocus of the layered plate of the scene's depth layers through the lens (rig.depthOfField, docs/schema/depthoffield.md).
  function depthOfFieldGroup() {
    const sw = sectionSwitch(['depthOfField']);
    const g = group('depthOfField', 'Depth of field', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    // The header says so while the stage reads depth and no depth layer is set or read (panes/sourcesDepth.js depthMissing).
    bind(() => {
      g.setSwitch(sw.on());
      const missing = depthMissing(app.doc, app.depth, app.depthError);
      g.setCount(missing ? NO_DEPTH_NOTE : '', missing ? depthNoteTip(app.depthError) : '');
    });
    // The quality menu sets mode and the sample fields to a rung (core/rig.js DEPTH_OF_FIELD_RUNGS); a field edited by hand after it makes the quality custom.
    const custom = (d) => { d.depthOfField.quality = 'custom'; };
    const quality = docChoice('depthOfField.quality', DEPTH_OF_FIELD_QUALITIES.map((x) => [x, x]), {
      doc: 'depthOfField.quality',
      after: (d) => Object.assign(d.depthOfField, depthOfFieldRung(d.depthOfField.quality) || {}),
    });
    // The focus distance field is followed by the focus picker's button (panes/focusPick.js, app.focusPicker).
    const focusField = () => {
      const field = keyed('sensor.focusDistanceMm', { log: true, digits: 4, min: 1, doc: 'sensor.focusDistanceMm' });
      if (app.focusPicker) field.append(app.focusPicker.button());
      return field;
    };
    g.body.append(props([
      ['focus distance (mm)', focusField()],
      ['enabled', docBool('depthOfField.enabled', { doc: 'depthOfField.enabled' })],
      ['use depth', docBool('depthOfField.useDepth', { doc: 'depthOfField.useDepth' })],
      ['flat depth (mm)', num('depthOfField.flatDepthMm', { log: true, digits: 4, min: 1, max: 1e6, doc: 'depthOfField.flatDepthMm' })],
      ['quality', quality],
      ['mode', docChoice('depthOfField.mode', DEPTH_OF_FIELD_MODES.map((x) => [x, x]), { doc: 'depthOfField.mode', after: custom })],
      ['band (px)', num('depthOfField.bandPx', { log: true, digits: 3, min: 0.05, max: 16, doc: 'depthOfField.bandPx', after: custom })],
      ['node spacing (px)', num('depthOfField.nodePx', { integer: true, step: 1, min: DEPTH_OF_FIELD_MIN_NODE_PX, max: DEPTH_OF_FIELD_MAX_NODE_PX, doc: 'depthOfField.nodePx', after: custom })],
      ['pupil samples', num('depthOfField.pupilSamples', { integer: true, step: 0.5, min: DEPTH_OF_FIELD_MIN_PUPIL_SAMPLES, max: DEPTH_OF_FIELD_MAX_PUPIL_SAMPLES, doc: 'depthOfField.pupilSamples', after: custom })],
      ['max conv radius (px)', num('depthOfField.maxConvRadiusPx', { integer: true, step: 1, min: DEPTH_OF_FIELD_MIN_CONV_RADIUS_PX, max: DEPTH_OF_FIELD_MAX_CONV_RADIUS_PX, doc: 'depthOfField.maxConvRadiusPx', after: custom })],
      ['exact threshold', num('depthOfField.exactThreshold', { log: true, digits: 3, min: 0.001, max: 1000, doc: 'depthOfField.exactThreshold', after: custom })],
      ['exact blur (px)', num('depthOfField.exactBlurPx', { step: 0.1, digits: 2, min: 0, max: 64, doc: 'depthOfField.exactBlurPx', after: custom })],
      ['plate overscan', num('depthOfField.plateOverscan', { step: 0.01, digits: 3, min: 0, max: DEPTH_OF_FIELD_MAX_OVERSCAN, doc: 'depthOfField.plateOverscan' })],
      ['extend edges', docBool('depthOfField.extendEdges', { doc: 'depthOfField.extendEdges' })],
      ['plate focal (mm)', num('depthOfField.plateFocalMm', { step: 0.1, digits: 2, min: 0, max: 2000, doc: 'depthOfField.plateFocalMm' })],
      ['compensate vignetting', docBool('depthOfField.compensateVignetting', { doc: 'depthOfField.compensateVignetting' })],
      ['compensate distortion', docBool('depthOfField.compensateDistortion', { doc: 'depthOfField.compensateDistortion' })],
      ['fill', docBool('depthOfField.fill', { doc: 'depthOfField.fill' })],
    ]));
    return g.el;
  }

  // How the camera records the light on the sensor: photosites, low pass filter, mosaic, noise, grain, and highlights (core/response.js).
  function sensorResponseGroup() {
    const sw = sectionSwitch(['sensorResponse', 'noise', 'grain']);
    const g = group('sensorResponse', 'Sensor response', { ...RIG_GROUP, onSwitch: (on) => sw.set(on) });
    bind(() => g.setSwitch(sw.on()));
    const radius = (c) => num(`sensor.grain.radiusUm.${c}`, { log: true, digits: 3, min: 0.001, max: 100, doc: 'sensor.grain.radiusUm[]' });
    const options = (list) => list.map((v) => [v, v]);
    // The noise and grain preset menus (core/sensorpresets.js) fill in when the preset file has loaded; any field edited by hand after a choice reads as custom.
    // A menu keeps its choice while the rig still matches it, since two presets can share their values.
    const presetMenu = (kind, doc) => {
      let data = null;
      const entries = () => (data ? presetEntries(data, kind) : []);
      const sel = select([['custom', 'custom']], 'custom', (v) => {
        if (v === 'custom' || !data) return;
        app.edit((d) => { applyPreset(d, data, kind, v); }, `sensor.${kind}.preset`);
      }, { doc });
      const shown = () => {
        const kept = entries().find((e) => e.key === sel.value);
        return kept && presetMatches(app.doc, kept) ? kept.key : (data ? presetOf(app.doc, data, kind) : 'custom');
      };
      const refresh = () => {
        if (document.activeElement !== sel) sel.value = shown();
        sel.title = entries().find((e) => e.key === sel.value)?.note || 'The fields set by hand';
      };
      SENSOR_PRESETS.then((d) => {
        data = d;
        setOptions(sel, [...entries().map((e) => [e.key, e.label]), ['custom', 'custom']], 'custom');
        refresh();
      });
      bind(refresh);
      return sel;
    };
    g.body.append(props([
      h('div', { class: 'subhead' }, 'Photosite'),
      ['electrons per unit', num('sensor.photosite.electronsPerUnit', { log: true, digits: 1, min: 1e-3, max: 1e7, doc: 'sensor.photosite.electronsPerUnit' })],
      ['full well (e-)', num('sensor.photosite.fullWellElectrons', { log: true, digits: 0, min: 1, max: 1e8, doc: 'sensor.photosite.fullWellElectrons' })],
      h('div', { class: 'subhead' }, 'Low pass filter'),
      ['enabled', docBool('sensor.olpf.enabled', { doc: 'sensor.olpf.enabled' })],
      ['spacing (px)', num('sensor.olpf.spacingPx', { step: 0.01, digits: 2, min: 0, max: RESPONSE_MAX_OLPF_PX, doc: 'sensor.olpf.spacingPx' })],
      h('div', { class: 'subhead' }, 'Mosaic'),
      ['enabled', docBool('sensor.mosaic.enabled', { doc: 'sensor.mosaic.enabled' })],
      ['pattern', docChoice('sensor.mosaic.pattern', options(MOSAIC_PATTERNS), { doc: 'sensor.mosaic.pattern' })],
      ['demosaic', docChoice('sensor.mosaic.demosaic', options(DEMOSAIC_METHODS), { doc: 'sensor.mosaic.demosaic' })],
      h('div', { class: 'subhead' }, 'Noise'),
      ['preset', presetMenu('noise', 'sensor.noise.preset')],
      ['enabled', docBool('sensor.noise.enabled', { doc: 'sensor.noise.enabled' })],
      ['gain', num('sensor.noise.gain', { step: 0.01, digits: 3, min: 0, doc: 'sensor.noise.gain' })],
      ['seed', num('sensor.noise.seed', { integer: true, step: 1, min: 0, max: 4294967295, doc: 'sensor.noise.seed' })],
      ['shot', docBool('sensor.noise.shot', { doc: 'sensor.noise.shot' })],
      ['read (e-)', num('sensor.noise.readElectrons', { step: 0.05, digits: 2, min: 0, doc: 'sensor.noise.readElectrons' })],
      ['row (e-)', num('sensor.noise.rowElectrons', { step: 0.05, digits: 2, min: 0, doc: 'sensor.noise.rowElectrons' })],
      ['column (e-)', num('sensor.noise.columnElectrons', { step: 0.05, digits: 2, min: 0, doc: 'sensor.noise.columnElectrons' })],
      ['prnu', num('sensor.noise.prnu', { step: 0.001, digits: 4, min: 0, max: 0.999, doc: 'sensor.noise.prnu' })],
      h('div', { class: 'subhead' }, 'Grain (film)'),
      ['preset', presetMenu('grain', 'sensor.grain.preset')],
      ['enabled', docBool('sensor.grain.enabled', { doc: 'sensor.grain.enabled' })],
      ['gain', num('sensor.grain.gain', { step: 0.01, digits: 3, min: 0, doc: 'sensor.grain.gain' })],
      ['seed', num('sensor.grain.seed', { integer: true, step: 1, min: 0, max: 4294967295, doc: 'sensor.grain.seed' })],
      ['radius r g b (um)', h('div', { class: 'multi' }, radius(0), radius(1), radius(2))],
      ['gamma', num('sensor.grain.gamma', { step: 0.01, digits: 3, min: 0.01, doc: 'sensor.grain.gamma' })],
      ['fog density', num('sensor.grain.fogDensity', { step: 0.01, digits: 3, min: 0, doc: 'sensor.grain.fogDensity' })],
      ['toe', num('sensor.grain.toe', { log: true, digits: 4, min: 1e-6, max: 10, doc: 'sensor.grain.toe' })],
      h('div', { class: 'subhead' }, 'Highlights'),
      ['enabled', docBool('sensor.highlights.enabled', { doc: 'sensor.highlights.enabled' })],
      ['clip', docBool('sensor.highlights.clip', { doc: 'sensor.highlights.clip' })],
      ['desaturation', num('sensor.highlights.desaturation', { step: 0.01, digits: 3, min: 0, max: 1, doc: 'sensor.highlights.desaturation' })],
      ['desaturation start', num('sensor.highlights.desaturationStart', { step: 0.01, digits: 3, min: 0, max: 0.999, doc: 'sensor.highlights.desaturationStart' })],
      ['shoulder', docBool('sensor.highlights.shoulder', { doc: 'sensor.highlights.shoulder' })],
      ['shoulder start', num('sensor.highlights.shoulderStart', { step: 0.05, digits: 3, min: 0, doc: 'sensor.highlights.shoulderStart' })],
      ['shoulder white', num('sensor.highlights.shoulderWhite', { step: 0.1, digits: 3, min: 0, doc: 'sensor.highlights.shoulderWhite' })],
    ]));
    return g.el;
  }

  function renderGroup() {
    const g = group('render', 'Render', RIG_GROUP);
    const flareTint = (c) => num(`render.flareTint.color.${c}`, { step: 0.005, digits: 3, min: 0, doc: 'render.flareTint.color[]' });
    g.body.append(props([
      [costLabel('wavelengths', 'render.wavelengths'), num('render.wavelengths', { integer: true, step: 0.1, min: 1, max: 64, doc: 'render.wavelengths' })],
      ['exposure (stops)', num('render.exposure', { step: 0.02, digits: 2, doc: 'render.exposure' })],
      ['primary', rowCheck('primary', { doc: 'render.primary' })],
      ['primary source', choice('render.primarySource', [['none', 'none'], ['relensed', 'plate relensed'], ['emitters', 'emitter disks']], { doc: 'render.primarySource' })],
      [costLabel('wave image', 'render.waveImage'), bool('render.waveImage', '', { doc: 'render.waveImage' })],
      ['ghosts', bool('render.ghosts', '', { doc: 'render.ghosts' })],
      [costLabel('ghost scale', 'render.ghostScale'), ghostScaleChoice('render.ghostScale', 'render.ghostScale')],
      ['pattern scale', ghostScaleChoice('render.patternScale', 'render.patternScale')],
      ['flare output', outputScaleChoice('render.flareOutput')],
      ['plate effects output', outputScaleChoice('render.plateEffectsOutput')],
      ['flare tint', bool('render.flareTint.enabled', '', { doc: 'render.flareTint.enabled' })],
      ['tint r g b', h('div', { class: 'multi' }, flareTint(0), flareTint(1), flareTint(2))],
    ]));
    return g.el;
  }

  // An output scale field (render.flareOutput, render.plateEffectsOutput) as a menu of its four values.
  function outputScaleChoice(path) {
    const field = path.split('.')[1];
    const el = h('select', { doc: path, onchange: () => app.edit((d) => { d.render[field] = Number(el.value); }) });
    setOptions(el, OUTPUT_SCALE_CHOICES);
    bind(() => {
      const v = Number(getPath(doc(), path) ?? 1);
      if (document.activeElement !== el) el.value = OUTPUT_SCALE_CHOICES.find(([x]) => Number(x) === v)?.[0] ?? '1';
    });
    return el;
  }

  // A layer scale field (render.ghostScale, render.patternScale) as a menu of power of two fractions, keeping a value written by hand as its own entry.
  // docName names its documentation entry (host/web/docs/index.js).
  function ghostScaleChoice(path, docName) {
    const field = path.split('.')[1];
    const el = h('select', { doc: docName, onchange: () => app.edit((d) => { d.render[field] = Number(el.value); }) });
    const size = h('span', { class: 'readout' });
    let key = '';
    bind(() => {
      const v = Number(getPath(doc(), path));
      const opts = GHOST_SCALES.some(([x]) => Number(x) === v) ? GHOST_SCALES : [...GHOST_SCALES, [String(v), fmt(v, 4)]];
      const k = JSON.stringify(opts);
      if (k !== key) {
        key = k;
        setOptions(el, opts);
      }
      if (document.activeElement !== el) el.value = opts.find(([x]) => Number(x) === v)?.[0] ?? '';
      const { cols, rows } = app.rig.sensor;
      const s = app.rig.render[field];
      size.textContent = `${Math.round(cols * s)} x ${Math.round(rows * s)} px`;
    });
    return h('div', { class: 'inline' }, el, size);
  }

  app.on((kinds) => {
    const sig = structure();
    if (sig !== signature) {
      signature = sig;
      rebuild();
    } else if (kinds.has('rig') || kinds.has('frame') || kinds.has('depth') || kinds.has('depthRead')) {
      refresh();
    } else if (kinds.has('view')) {
      for (const fn of bindings) fn();
      renderDetail();
      paintRows();
    }
  });

  return {};
}
