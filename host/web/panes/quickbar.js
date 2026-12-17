// Quick panel: the controls used most while looking at a shot, the Quick tab of the left column's panel (panes/sourcesPane.js), beside the Sources tab.
// app.js mounts it in that tab (quickDock of panes/sourcesPane.js), in the standalone app and in a host window alike; docked, it fills the tab's height and its own header is hidden.
// While the left column is collapsed it floats over the viewport image at bottom center instead.
// Docked, its sections stack in one column (Lens, Condition, Look, Sources, then Mix) and its sliders shrink to the column's width; in a column 560 px wide or more, and while floating, the first four sit beside Mix (styles.css).
// Lens: the rig's lens; its name opens the lens library (panes/library.js, attached by app.js through data-lens-library), and the arrows load the previous and next lens in the library's order.
// Below it, the f-number (iris.fNumber) in third stops, for a lens with lens.zoom the zoom (a slider over lens.zoom.position and a field in mm of focal length), and the focus distance (sensor.focusDistanceMm) in meters.
// The focus row ends in the focus picker's button (panes/focusPick.js, app.focusPicker), which sets the focus distance from the depth under a click in the viewport.
// Condition: the lens's build quality, wear level, and seed, the controls of the rig panel's Condition group (panes/condition.js).
// Look, Sources, and Mix each have a switch in their header: Look off shows the input alone at gain 1, as the shot came in (layers.js inputOnly); Sources off emits no source (scene emitters.enabled); Mix switches every row, the effects' sections among them, and shows on while any row is on.
// Look: the exposure of the simulated light (render.exposure), which leaves the plate as it is, and the flare tint (render.flareTint), as on the plugins' Look section.
// Sources: the extraction threshold, whether the sources of the Sources choice are emitted (the plate's, the USD stage's lights, or both), and the manual source with its brightness.
// Mix: one row per effect, the plate and the primary image among them, with a checkbox, a gain slider, and a gain field; an effect row's checkbox is its rig section switch, the one the rig panel's section header shows (core/switches.js).
// Double clicking a row's name, or Enter on it with keyboard focus, opens its group in the rig panel or the Sources tab (LABEL_TARGETS, or the layer's group, the Input group for the plate) and focuses its control; a collapsed column holding the group expands, and a hidden Sources tab is selected, first (ui/layout.js reveal).
// The Exposure name keeps its double click, which resets the exposure to 0, and the Plate sources and Manual source names toggle their checkboxes.
// Alt click on a layer's checkbox solos it; any number of layers may be soloed at once.
// Exposure, threshold, f-number, zoom, focus distance, and the condition are rig fields (render.exposure, sources.threshold) and are undoable like any rig edit.
// The plate switch and the manual source live in the scene (core/scene.js emitters.plate and emitters.manual), through app.sources (panes/sourcesManual.js).
// An effect row's switch is an undoable rig edit; the plate row's switch, solo, and gains are view state (panes/layers.js), saved per viewer and in scenes.
// Number keys 1 to 9 switch a row while the panel has focus, as they do in the viewport (layerKey of panes/layers.js).

import { h, icon, ICONS, iconButton, prefs } from '../ui/dom.js';
import { scrub, ladderIndex } from '../ui/scrub.js';
import { animationMode, setAnimated, zoomForFocalLength } from '../../../core/animation.js';
import { costTag } from '../ui/costs.js';
import { layerKey } from './layers.js';
import { tip } from '../docs/index.js';
import { conditionControls } from './condition.js';
import { depthMissing, depthNoteTip, NO_DEPTH_NOTE } from './sourcesDepth.js';

const COLLAPSE_KEY = 'quickbar.collapsed';

// Gain slider range per layer, in stops; ghosts need more headroom than the others, since a typical ghost sits about 1/10,000 (13 stops) below its source, and 14 stops lifts it to its source's level.
export const GAIN_STOPS = {
  plate: [-6, 6],
  primary: [-6, 6],
  ghosts: [-4, 14],
  default: [-8, 12],
};

export function gainRange(key) {
  return GAIN_STOPS[key] || GAIN_STOPS.default;
}

// Gain sliders run from 0 to SLIDER_STEPS with a gain of 1 at the middle on every layer: the left half spans the range's negative stops and the right half its positive stops.
export const SLIDER_STEPS = 1000;

export function stopsToSlider(stops, [lo, hi]) {
  const half = SLIDER_STEPS / 2;
  return stops < 0 ? half * (1 - stops / lo) : half * (1 + stops / hi);
}

export function sliderToStops(pos, [lo, hi]) {
  const half = SLIDER_STEPS / 2;
  return pos < half ? lo * (1 - pos / half) : hi * (pos / half - 1);
}

// Display formats of the panel's fields: exposure signed with two decimals, multipliers with fewer decimals as they grow.
function formatStops(v) {
  return `${v >= 0 ? '+' : ''}${v.toFixed(2)}`;
}

// A threshold to four significant digits (0.7053, 12.35, 1235), since small changes in it change which pixels make a source.
export function formatThreshold(v) {
  return v >= 1000 ? String(Math.round(v)) : String(Number(v.toPrecision(4)));
}

function formatAmount(v) {
  if (v >= 1000) return String(Math.round(v));
  if (v >= 100) return v.toFixed(1);
  return v.toFixed(2);
}

// The f-numbers marked at one third stop steps on camera lenses, from f/0.5 to f/64: the rungs the f-number slider and a drag on its field move along.
// Each rung is the nominal marking of 2^(k / 6), k a whole number of third stops from f/1.
export const F_STOPS = [0.5, 0.56, 0.63, 0.7, 0.8, 0.9, 1, 1.1, 1.2, 1.4, 1.6, 1.8, 2, 2.2, 2.5, 2.8, 3.2, 3.5, 4, 4.5, 5, 5.6, 6.3, 7.1, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 25, 29, 32, 36, 40, 45, 51, 57, 64];

// An f-number to two decimals below 10 and one above, without trailing zeros (2.8, 1.41, 11, 12.7).
export function formatFNumber(v) {
  return String(Number(v.toFixed(v < 10 ? 2 : 1)));
}

// A focal length in mm to one decimal, without a trailing zero (80, 135.2).
export function formatFocal(v) {
  return String(Number(v.toFixed(1)));
}

// A focus distance in meters to three significant digits below 100 km, and as a power of ten above (0.45, 2.5, 120, 1e+6).
export function formatMeters(v) {
  return v >= 1e5 ? v.toExponential(0) : String(Number(v.toPrecision(3)));
}

// The focus slider's range as powers of ten of meters: 0.1 m to 1000 km, which holds the rig's default of 1e9 mm; the field takes any distance from 1 mm up, as the rig panel's does.
export const FOCUS_LOG10_M = [-1, 6];

// Slider ranges of the other controls: exposure in stops, threshold and brightness as powers of ten.
export const EXPOSURE_RANGE = [-10, 10];
export const THRESHOLD_LOG10 = [-2, 4];
export const BRIGHTNESS_LOG10 = [0, 7];

// A color of three linear channels as the #rrggbb a color input takes, each channel held to 0 to 1.
export function hexColor(c) {
  return '#' + c.map((v) => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, '0')).join('');
}

// The three channels of a #rrggbb color, each from 0 to 1.
function fromHex(hex) {
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
}

// The flare tint as the quick panel shows it: the swatch is the color divided by its largest channel, and the gain is that largest channel, so swatch times gain is the rig's color.
// A tint of all zeros shows a black swatch and a gain of 0.
export function tintParts(color) {
  const gain = Math.max(0, ...color);
  return { swatch: hexColor(gain > 0 ? color.map((c) => c / gain) : [0, 0, 0]), gain };
}

// The tint after a color is picked: the picked color divided by its largest channel, times the gain the tint had.
// With a gain of 0 a picked color takes a gain of 1, and a picked black gives a tint of all zeros.
export function tintFromPick(hex, color) {
  const picked = fromHex(hex);
  const top = Math.max(...picked);
  if (!(top > 0)) return [0, 0, 0];
  const gain = Math.max(0, ...color);
  return picked.map((c) => (c / top) * (gain > 0 ? gain : 1));
}

// The tint after the gain is set: the tint's own color divided by its largest channel, times the new gain; a tint of all zeros becomes a gray of that gain.
export function tintFromGain(gain, color) {
  const top = Math.max(0, ...color);
  return top > 0 ? color.map((c) => (c / top) * gain) : [gain, gain, gain];
}

const TITLE_CASE = (s) => s.charAt(0).toUpperCase() + s.slice(1);

// The group each row's name opens on a double click, with the control it focuses (ui/layout.js openGroup through app.focusRigGroup).
// The rig panel's groups and the sources pane's (src.*) share one key space, so one call reaches either; the layer rows take theirs from the artifact registry (def.panel).
export const LABEL_TARGETS = {
  fNumber: ['iris', { focus: '[data-doc="iris.fNumber"]' }],
  zoom: ['lens', { focus: '[data-doc="lens.zoom.position"]' }],
  focus: ['depthOfField', { focus: '[data-doc="sensor.focusDistanceMm"]' }],
  flareTint: ['render', { focus: '[data-doc="render.flareTint.enabled"]' }],
  build: ['imperfections', { focus: '[data-doc="rig.condition.build"]' }],
  wear: ['imperfections', { focus: '[data-doc="rig.condition.wear"]' }],
  seed: ['imperfections', { focus: '[data-doc="rig.condition.seed"]' }],
  threshold: ['src.detect', { focus: '[data-doc="sources.threshold"]' }],
  brightness: ['src.test', { focus: '[data-doc="src.test.brightness"]' }],
};

// Creates the quick panel in dock, its place in the left column; overlay is where it floats while that column is collapsed (the viewport stage).
// layers is the layer state (panes/layers.js).
// Returns {el, refresh(), setFloating(on)}.
export function createQuickbar(dock, overlay, app, layers) {
  const collapseBtn = h('button', { class: 'btn icon flat qp-collapse', type: 'button', doc: 'quick.collapse' }, icon(ICONS.chevron, 'chev'));
  const summary = h('span', { class: 'qp-summary num' });
  const head = h('div', { class: 'qp-head' }, h('span', { class: 'qp-title' }, 'Quick'), summary, h('span', { class: 'grow' }), collapseBtn);
  const left = h('div', { class: 'qp-col' });
  const right = h('div', { class: 'qp-col' });
  const body = h('div', { class: 'qp-body' }, left, right);
  const el = h('div', { class: 'quickpanel' + (prefs.get(COLLAPSE_KEY, false) ? ' collapsed' : ''), tabIndex: -1 }, head, body);
  dock.append(el);

  // Floating, the panel sits inside the stage, whose pointer and wheel handlers pan and zoom; events that start on the panel stay on it.
  for (const type of ['pointerdown', 'wheel', 'dblclick']) {
    el.addEventListener(type, (e) => {
      if (el.classList.contains('floating')) e.stopPropagation();
    });
  }
  // A click outside the panel's controls focuses the panel, so the number keys reach its layer rows.
  el.addEventListener('pointerdown', (e) => {
    if (!(e.target instanceof Element) || e.target.closest('input, select, textarea, button')) return;
    el.focus({ preventScroll: true });
  });
  el.addEventListener('keydown', (e) => layerKey(e, layers));
  head.addEventListener('click', (e) => {
    if (e.target.closest('input')) return;
    const next = !el.classList.contains('collapsed');
    el.classList.toggle('collapsed', next);
    prefs.set(COLLAPSE_KEY, next);
  });

  // Moves the panel over the viewport (on) or back to its dock (off).
  function setFloating(on) {
    const floating = !!on && !!overlay;
    el.classList.toggle('floating', floating);
    const parent = floating ? overlay : dock;
    if (el.parentNode !== parent) parent.append(el);
  }

  // Makes a row's name open its detail: on a double click, and on Enter while the name has keyboard focus.
  // The name is a link in the tab order, just before its control, named for screen readers by the group it opens ("Open Iris in the rig panel").
  // groupKey is the key of the group it opens, or a function returning it.
  function jumpable(name, open, groupKey) {
    name.classList.add('qp-jump');
    name.tabIndex = 0;
    name.setAttribute('role', 'link');
    const keyOf = typeof groupKey === 'function' ? groupKey : () => groupKey;
    const label = () => {
      const key = keyOf();
      const title = document.querySelector(`.group[data-group-key="${key}"] > .ghead > span`)?.textContent || key;
      return `Open ${title} in ${key.startsWith('src.') || key === 'flicker' ? 'the Sources tab' : 'the rig panel'}`;
    };
    name.setAttribute('aria-label', label());
    name.addEventListener('focus', () => name.setAttribute('aria-label', label()));
    name.addEventListener('dblclick', open);
    name.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' || e.altKey || e.ctrlKey || e.metaKey) return;
      e.preventDefault();
      open();
    });
    return name;
  }

  // Opens the group a row's name leads to (LABEL_TARGETS) on a double click or Enter.
  function opensOnDblclick(name, target) {
    return jumpable(name, () => app.focusRigGroup?.(...LABEL_TARGETS[target]), LABEL_TARGETS[target][0]);
  }

  // A labeled slider with a numeric field; toValue and toSlider map between the slider's position and the value; target names the row's entry of LABEL_TARGETS.
  function sliderRow(label, { range, step, toValue, toSlider, field, onInput, doc, target }) {
    const input = h('input', { type: 'range', class: 'qp-range', min: range[0], max: range[1], step, doc });
    input.addEventListener('input', () => onInput(toValue(Number(input.value)), false));
    input.addEventListener('change', () => onInput(toValue(Number(input.value)), true));
    const name = h('span', { class: 'qp-label', doc }, label);
    if (target) opensOnDblclick(name, target);
    const row = h('div', { class: 'qp-row' }, name, input, field.el);
    return {
      row,
      set(v) {
        if (document.activeElement !== input) input.value = String(toSlider(v));
        field.set(v);
      },
    };
  }

  // A section; with `onSwitch`, its header holds a checkbox, the section's switch, which calls onSwitch(checked); switchDoc is the switch's doc key.
  function section(title, extra, onSwitch, switchDoc) {
    const count = h('span', { class: 'qp-count num' });
    const check = onSwitch ? h('input', { type: 'checkbox', class: 'qp-section-check', doc: switchDoc }) : null;
    if (check) check.addEventListener('change', () => onSwitch(check.checked));
    const name = check ? h('label', { class: 'qp-section-name' }, check, title) : title;
    const node = h('div', { class: 'qp-section' }, h('div', { class: 'qp-section-title' }, name, count, extra || null));
    return { node, count, check };
  }

  // Lens.
  const lensSec = section('Lens');
  const lensName = h('span', { class: 'qp-lens-name' });
  const lensFacts = h('span', { class: 'qp-lens-facts num' });
  const lensBtn = h('button', { class: 'btn qp-lens', type: 'button', doc: 'quick.lens', 'data-lens-library': '' }, lensName, lensFacts);
  const prevLens = iconButton('chevLeft', '', () => app.lensLibrary?.step(-1), { doc: 'quick.lensPrev' });
  const nextLens = iconButton('chevRight', '', () => app.lensLibrary?.step(1), { doc: 'quick.lensNext' });
  lensSec.node.append(h('div', { class: 'qp-row qp-lens-row' }, prevLens, lensBtn, nextLens));

  // The f-number and the zoom edit iris.fNumber and lens.zoom.position as the rig panel's fields do: the key at the current frame while the field reads keys (core/animation.js setAnimated).
  const editAnimated = (path, v) => app.edit((d) => setAnimated(d, path, app.frameNumber(), v), path);
  // The value a field shows: the document's own, or the rig's at the current frame while the field is animated.
  const animatedValue = (path) => (animationMode(app.doc, path) === 'fixed' ? app.doc : app.rig)?.[path.split('.')[0]]?.[path.split('.')[1]];
  const fNumberField = scrub({
    value: app.rig.iris.fNumber, ladder: F_STOPS, format: formatFNumber, min: 0.5, max: 64,
    doc: 'quick.fNumber',
    onChange: (v) => editAnimated('iris.fNumber', v),
  });
  const fNumber = sliderRow('f-number', {
    range: [0, F_STOPS.length - 1], step: 1, toValue: (x) => F_STOPS[x], toSlider: (v) => ladderIndex(F_STOPS, v), field: fNumberField,
    doc: 'quick.fNumber.slider', target: 'fNumber',
    onInput: (v) => {
      fNumberField.set(v);
      editAnimated('iris.fNumber', v);
    },
  });
  // The zoom: the slider moves the zoom position, and the field shows the focal length there and takes a focal length in mm, which the engine solves to a position (core/animation.js zoomForFocalLength).
  // A drag on the field shows the focal length it reaches and solves once, at its end.
  const zoomField = scrub({
    value: 0, log: true, format: formatFocal, min: 1,
    doc: 'quick.zoom',
    onChange: (v, final) => {
      if (!final) return true;
      const p = zoomForFocalLength(app.doc, app.frameNumber(), v);
      if (p === null) return false;
      const applied = editAnimated('lens.zoom.position', p);
      refresh();
      return applied;
    },
  });
  const zoom = sliderRow('Zoom (mm)', {
    range: [0, 1], step: 0.001, toValue: (x) => x, toSlider: (p) => p, field: zoomField,
    doc: 'quick.zoom.slider', target: 'zoom',
    onInput: (p) => editAnimated('lens.zoom.position', p),
  });
  // The slider shows the position and the field the focal length, so the row's set is split.
  zoom.set = (p, focal) => {
    const input = zoom.row.querySelector('input[type="range"]');
    if (document.activeElement !== input) input.value = String(p);
    zoomField.set(focal);
  };
  // The focus distance edits sensor.focusDistanceMm as the rig panel's field does; the field and slider show it in meters.
  const focusField = scrub({
    value: (app.rig.sensor.focusDistanceMm ?? 1e9) / 1000, log: true, format: formatMeters, min: 0.001,
    doc: 'quick.focus',
    onChange: (m) => editAnimated('sensor.focusDistanceMm', m * 1000),
  });
  const focus = sliderRow('Focus (m)', {
    range: FOCUS_LOG10_M, step: 0.001, toValue: (x) => 10 ** x, toSlider: (m) => Math.log10(Math.max(m, 1e-6)), field: focusField,
    doc: 'quick.focus.slider', target: 'focus',
    onInput: (m) => {
      focusField.set(m);
      editAnimated('sensor.focusDistanceMm', m * 1000);
    },
  });
  if (app.focusPicker) focus.row.append(app.focusPicker.button());
  lensSec.node.append(fNumber.row, zoom.row, focus.row);
  // Condition: the same controls as the rig panel's Condition group (panes/condition.js).
  const conditionSec = section('Condition');
  const condition = conditionControls(app, { build: 'quick.build', wear: 'quick.wear', seed: 'quick.seed' });
  const conditionRow = (label, control, doc, target) => h('div', { class: 'qp-row qp-condition' }, opensOnDblclick(h('span', { class: 'qp-label', doc }, label), target), control);
  conditionSec.node.append(
    conditionRow('Build', condition.build, 'quick.build', 'build'),
    conditionRow('Wear', condition.wear, 'quick.wear', 'wear'),
    conditionRow('Seed', condition.seed, 'quick.seed', 'seed'),
  );

  // Look.
  const look = section('Look', null, (on) => layers.setInputOnly(!on), 'quick.look.switch');
  const exposureField = scrub({
    value: app.rig.render.exposure, step: 0.02, format: formatStops, min: EXPOSURE_RANGE[0], max: EXPOSURE_RANGE[1],
    doc: 'quick.exposure',
    onChange: (v) => app.edit((d) => { d.render.exposure = v; }, 'render.exposure'),
  });
  const exposure = sliderRow('Exposure', {
    range: EXPOSURE_RANGE, step: 0.01, toValue: (x) => x, toSlider: (v) => v, field: exposureField,
    doc: 'quick.exposure.slider',
    onInput: (v) => {
      exposureField.set(v);
      app.edit((d) => { d.render.exposure = v; }, 'render.exposure');
    },
  });
  exposure.row.querySelector('.qp-label').addEventListener('dblclick', () => {
    app.edit((d) => { d.render.exposure = 0; }, 'render.exposure');
  });
  // The flare tint: its switch, a swatch of its color divided by its largest channel, and a gain that holds that channel (tintParts), so a channel above 1 shows and keeps its value.
  // The swatch and the gain write the color only when the user changes them; any other edit leaves it as it is.
  const tintOf = () => app.doc.render.flareTint?.color || [1, 1, 1];
  const setTint = (color) => app.edit((d) => { d.render.flareTint = { ...d.render.flareTint, color }; }, 'render.flareTint.color');
  const tintCheck = h('input', { type: 'checkbox', doc: 'quick.flareTint' });
  tintCheck.addEventListener('change', () => app.edit((d) => { d.render.flareTint = { ...d.render.flareTint, enabled: tintCheck.checked }; }, 'render.flareTint.enabled'));
  const tintColor = h('input', { type: 'color', class: 'qp-color', doc: 'quick.flareTint.color' });
  tintColor.addEventListener('input', () => setTint(tintFromPick(tintColor.value, tintOf())));
  const tintGain = scrub({
    value: tintParts(tintOf()).gain, log: true, digits: 3, min: 0,
    doc: 'quick.flareTint.gain',
    onChange: (g) => setTint(tintFromGain(g, tintOf())),
  });
  const tintRow = h('div', { class: 'qp-row' }, opensOnDblclick(h('span', { class: 'qp-label', doc: 'quick.flareTint' }, 'Flare tint'), 'flareTint'), tintCheck, tintColor, h('span', { style: { flex: '1' } }), tintGain.el);
  look.node.append(exposure.row, tintRow);

  // Sources.
  const sources = section('Sources', null, (on) => app.sources?.setSourcesOn(on), 'quick.sources.switch');
  const thresholdField = scrub({
    value: app.rig.sources.threshold, log: true, format: formatThreshold, min: 1e-3, max: 1e6,
    doc: 'sources.threshold',
    onChange: (v) => app.edit((d) => { d.sources.threshold = v; }, 'sources.threshold'),
  });
  const threshold = sliderRow('Threshold', {
    range: THRESHOLD_LOG10, step: 0.001, toValue: (x) => 10 ** x, toSlider: (v) => Math.log10(Math.max(v, 1e-6)), field: thresholdField,
    doc: 'quick.threshold.slider', target: 'threshold',
    onInput: (v) => {
      thresholdField.set(v);
      app.edit((d) => { d.sources.threshold = v; }, 'sources.threshold');
    },
  });
  const plateCheck = h('input', { type: 'checkbox', doc: 'quick.plate' });
  plateCheck.addEventListener('change', () => app.sources?.setPlateOn(plateCheck.checked));
  const plateRow = h('label', { class: 'qp-check' }, plateCheck, h('span', null, 'Plate sources'));
  const manualCheck = h('input', { type: 'checkbox', doc: 'quick.manual' });
  manualCheck.addEventListener('change', () => app.sources?.setManual({ on: manualCheck.checked }));
  const manualRow = h('label', { class: 'qp-check', doc: 'quick.manual' }, manualCheck, h('span', null, 'Manual source'));
  const brightnessField = scrub({
    value: app.sources?.manual.intensity ?? 100, log: true, format: formatAmount, min: 1e-3, max: 1e9,
    doc: 'quick.brightness',
    onChange: (v) => app.sources?.setManual({ intensity: v }),
  });
  const brightness = sliderRow('Brightness', {
    range: BRIGHTNESS_LOG10, step: 0.01, toValue: (x) => 10 ** x, toSlider: (v) => Math.log10(Math.max(v, 1e-6)), field: brightnessField,
    doc: 'quick.brightness.slider', target: 'brightness',
    onInput: (v) => {
      brightnessField.set(v);
      app.sources?.setManual({ intensity: v });
    },
  });
  sources.node.append(threshold.row, plateRow, manualRow, brightness.row);
  left.append(lensSec.node, conditionSec.node, look.node, sources.node);

  // Mix.
  // The Mix switch, a master over the rows' sections and the plate row: off remembers the rows that were on and switches every row off in one rig edit; on switches those rows on again, or every row when none was remembered.
  let savedRows = null;
  // True while the switch sets the rows, so the refreshes those sets raise keep savedRows.
  let switchingRows = false;
  const layerSec = section('Mix', null, (on) => {
    const shown = layers.rows.filter((def) => layers.on(def.key)).map((def) => def.key);
    if (!on && shown.length) savedRows = shown;
    const keep = on && savedRows && savedRows.length ? new Set(savedRows) : null;
    switchingRows = true;
    try {
      layers.setRows(Object.fromEntries(layers.rows.map((def) => [def.key, on && (!keep || keep.has(def.key))])));
    } finally {
      switchingRows = false;
    }
    if (on) savedRows = null;
  }, 'quick.layers.switch');
  const rows = new Map();
  for (const def of layers.rows) {
    const row = layerRow(def);
    rows.set(def.key, row);
    layerSec.node.append(row.row);
  }
  right.append(layerSec.node);

  function layerRow(def) {
    const range = gainRange(def.key);
    // Each row's checkbox and name take the doc key quick.layer.<row key>; every row key of the registry has an entry.
    const check = h('input', { type: 'checkbox', doc: `quick.layer.${def.key}` });
    check.addEventListener('click', (e) => {
      if (e.altKey) {
        e.preventDefault();
        layers.setSolo(def.key, !layers.get(def.key).solo);
        return;
      }
      layers.setOn(def.key, check.checked);
    });
    const name = h('span', { class: 'qp-label qp-layer-name', doc: `quick.layer.${def.key}` }, TITLE_CASE(def.label));
    const count = h('span', { class: 'qp-layer-count num' });
    // The cost tag of the first of the row's rig switches whose cost is listed (host/web/ui/costs.js).
    const tag = def.switches.map(costTag).find(Boolean) || null;
    jumpable(name, () => openDetail(def), () => detailKey(def));
    // A switch row (lens blur, depth of field, sensor response) switches its section and has no gain.
    if (def.kind === 'switch') {
      const note = h('span', { class: 'qp-nogain dim' }, 'on or off');
      const row = h('div', { class: 'qp-row qp-layer' }, check, h('span', { class: 'qp-layer-label' }, tag, name, count), note);
      return { row, check, name, count, note, input: null, field: null };
    }
    const field = scrub({
      value: 1, log: true, format: formatAmount, min: 2 ** range[0], max: 2 ** range[1],
      doc: 'quick.layer.gain', title: `Multiplies the ${def.label} layer in the composite.`,
      onChange: (v, final) => layers.setGain(def.key, Math.log2(v), final),
    });
    const input = h('input', { type: 'range', class: 'qp-range', min: 0, max: SLIDER_STEPS, step: 1, doc: 'quick.layer.gainSlider' });
    const stopsAt = () => Math.round(sliderToStops(Number(input.value), range) * 100) / 100;
    input.addEventListener('input', () => {
      field.set(2 ** stopsAt());
      layers.setGain(def.key, stopsAt(), false);
    });
    input.addEventListener('change', () => layers.setGain(def.key, stopsAt(), true));
    input.addEventListener('dblclick', () => layers.setGain(def.key, 0, true));
    const row = h('div', { class: 'qp-row qp-layer' }, check, h('span', { class: 'qp-layer-label' }, tag, name, count), input, field.el);
    return { row, check, name, count, input, field };
  }

  // The group a layer row's name opens: its rig panel group, or for the plate the Sources tab's Input group, or From the host in a host window, where Input is hidden.
  function detailKey(def) {
    if (def.panel !== 'sources') return def.panel;
    const host = document.querySelector('.group[data-group-key="src.host"]');
    return host && !host.classList.contains('hidden') ? 'src.host' : 'src.input';
  }

  function openDetail(def) {
    app.focusRigGroup?.(detailKey(def));
  }

  function refresh() {
    const rig = app.rig;
    if (!rig) return;
    const name = app.doc?.name || 'untitled';
    lensName.textContent = name;
    const efl = app.paraxial ? Math.abs(app.paraxial.efl) : NaN;
    // The f-number and a zoom's focal length have their own rows, so the lens button shows the focal length of a lens without zoom only.
    const zoomed = !!app.doc?.lens?.zoom;
    lensFacts.textContent = !zoomed && Number.isFinite(efl) ? `${Math.round(efl)} mm` : '';
    lensBtn.title = `${name}. ${tip('quick.lens')}`;
    fNumber.set(animatedValue('iris.fNumber'));
    // The wide open f-number the iris opening is measured against (core/starburst.js irisScaleOf): the lens's own for one that focuses by its groups, else |efl| over the entrance pupil diameter.
    const held = rig.lens.focus?.openFNumber;
    const openF = held > 0 ? held : app.paraxial ? Math.abs(app.paraxial.efl) / (2 * app.paraxial.entrancePupilRadius) : NaN;
    const fTitle = Number.isFinite(openF) ? `Wide open at f/${formatFNumber(openF)}. ${tip('quick.fNumber')}` : tip('quick.fNumber');
    fNumberField.el.title = fTitle;
    fNumber.row.querySelector('.qp-label').title = Number.isFinite(openF) ? `Wide open at f/${formatFNumber(openF)}. ${tip('quick.fNumber.slider')}` : tip('quick.fNumber.slider');
    zoom.row.classList.toggle('hidden', !zoomed);
    condition.refresh();
    if (zoomed) zoom.set(animatedValue('lens.zoom.position') ?? 0, efl);
    focus.set((animatedValue('sensor.focusDistanceMm') ?? 1e9) / 1000);
    const input = layers.inputOnly();
    look.check.checked = !input;
    body.classList.toggle('input-only', input);
    layerSec.check.checked = layers.rows.some((def) => layers.on(def.key));
    // A row switched on by hand starts a new choice of rows.
    if (layerSec.check.checked && !switchingRows) savedRows = null;
    exposure.set(rig.render.exposure);
    const tint = rig.render.flareTint;
    tintCheck.checked = !!tint?.enabled;
    const parts = tintParts(app.doc.render.flareTint?.color || tint?.color || [1, 1, 1]);
    if (document.activeElement !== tintColor) tintColor.value = parts.swatch;
    tintGain.set(parts.gain);
    tintRow.classList.toggle('dim', !tint?.enabled);
    threshold.set(rig.sources.threshold);
    const src = app.sources;
    if (src) {
      // In a host window the node's Sources choice decides what is emitted: the plate switch is hidden, the threshold shows for a plate, the manual rows for the manual source.
      const hosted = src.hostSources;
      threshold.row.classList.toggle('hidden', !!hosted && hosted !== 'plate');
      plateRow.classList.toggle('hidden', !!hosted);
      manualRow.classList.toggle('hidden', !!hosted && hosted !== 'manual');
      brightness.row.classList.toggle('hidden', !!hosted && hosted !== 'manual');
      const m = src.manual;
      manualCheck.checked = !!m.on;
      brightness.set(m.intensity);
      plateCheck.checked = src.plateOn;
      plateCheck.disabled = !src.hasInput;
      plateRow.classList.toggle('dim', !src.hasInput);
      plateRow.title = src.hasInput ? tip('quick.plate') : src.missingInput;
      plateCheck.title = plateRow.title;
      brightness.row.classList.toggle('dim', !m.on);
      sources.check.checked = src.sourcesOn;
      sources.node.classList.toggle('switched-off', !src.sourcesOn);
    }
    const n = app.emitters?.length ?? 0;
    sources.count.textContent = `${n} source${n === 1 ? '' : 's'}`;
    for (const def of layers.rows) {
      const r = rows.get(def.key);
      const state = layers.get(def.key);
      const dimmed = layers.dimmed(def.key);
      r.row.classList.toggle('dim', dimmed);
      r.row.classList.toggle('solo', !!state.solo);
      r.check.checked = !!state.visible;
      r.name.title = (def.key === 'plate' && dimmed ? 'No plate is loaded. ' : '') + tip(`quick.layer.${def.key}`);
      r.check.title = r.name.title;
      if (r.input) {
        if (document.activeElement !== r.input) r.input.value = String(stopsToSlider(state.gain, gainRange(def.key)));
        r.field.set(2 ** state.gain);
      }
      // The depth of field row says so while the stage reads depth and no depth layer is set or read (panes/sourcesDepth.js depthMissing).
      if (def.key === 'depthOfField' && r.note) {
        const missing = depthMissing(app.doc, app.depth, app.depthError);
        r.note.textContent = missing ? NO_DEPTH_NOTE : 'on or off';
        r.note.classList.toggle('warn', missing);
        r.note.title = missing ? depthNoteTip(app.depthError) : '';
      }
      if (def.kind === 'group') {
        const on = app.ghosts.filter((g) => g.enabled).length;
        r.count.textContent = `${on}/${app.ghosts.length}`;
      }
    }
    const e = rig.render.exposure;
    summary.textContent = `${name}   ${input ? 'input   ' : ''}${formatStops(e)} st   ${n} source${n === 1 ? '' : 's'}`;
  }

  app.on((kinds) => {
    if (kinds.has('rig') || kinds.has('scene') || kinds.has('emitters') || kinds.has('plate') || kinds.has('depth') || kinds.has('depthRead')) refresh();
  });
  refresh();
  return { el, refresh, setFloating };
}
