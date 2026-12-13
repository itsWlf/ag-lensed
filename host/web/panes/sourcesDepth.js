// Depth layers section of the sources pane: the layered plate of the depth of field stage (docs/schema/depthoffield.md), a scene's inputs.depth (docs/SCENE.md).
// Up to three EXR files, nearest first (FG, MG, BG), each with RGBA and a depth channel or a depth of its own, named by path; a path may hold a frame token (%04d or ####), read at the current frame.
// The shell's native engine reads the files itself (lensed_view_depth for the viewport, the scene's inputs for the Render dialog); the browser engine does not render the stage.
// The layers are kept in app.depth, which app.setDepth sets and the viewport, the Render dialog, and Save Scene read.
// An EXR plate or sequence with a depth channel fills the FG layer when no layer is set (depthAfterPlate); a replaced or closed plate takes that layer with it while the user has not edited the layers since.
// Below the layers the section holds the rig's depthOfField.enabled, depthOfField.plateFocalMm, and sensor.width, the fields the rig panel edits, and offers the plate focal length the loaded EXR's header gives (headerPlateFocal).
// With the first look's fit to plate on (core/switches.js FIRST_LOOK.fitToPlate), a plate opened while plateFocalMm is 0 sets it to that focal length, as the offer's button does; a plate a scene file or link opens does not (app.openingScene).
// The section also publishes app.depthSource, the depth the focus picker reads (panes/focusPick.js depthSourceOf): the layers, else the loaded EXR plate's depth channel read with this section's depth unit, inverse depth, and depth channel, else its position pass.

import { h, iconButton, checkbox, button, fmt } from '../ui/dom.js';
import { group, props } from '../ui/layout.js';
import { scrub } from '../ui/scrub.js';
import { cleanPath } from '../io/files.js';
import { sidecar } from '../io/sidecar.js';
import { isNative } from '../io/native.js';
import { depthSourceOf, colorLayer, readerLayer, plateDepthChannel } from './focusPick.js';
import { FIRST_LOOK } from '../../../core/switches.js';

// The layer rows, nearest first, as [key, label].
const LAYERS = [['fg', 'FG'], ['mg', 'MG'], ['bg', 'BG']];
// Values of inputs.depth.depthUnit.
const UNITS = ['mm', 'cm', 'm', 'in', 'ft'];

// The short note the quick panel and the rig panel show while depth of field reads depth and no depth layer is set (depthMissing).
export const NO_DEPTH_NOTE = 'no depth';
// The tooltip of that note.
export const NO_DEPTH_NOTE_TIP = "Renders nothing: no depth layer is set. Set one in the Sources tab's Depth layers, or switch off use depth.";

// True while doc's depth of field is on with useDepth and depth, app.depth, holds no layer: the stage then has nothing to image (dof_source in engine/lensed-pack/src/pack.rs).
export function depthMissing(doc, depth) {
  const dof = doc?.depthOfField;
  return !!dof?.enabled && dof.useDepth !== false && !depth?.layers?.length;
}

// The inputs.depth an EXR plate offers, or null: one layer of the plate's file (its frame pattern for a sequence), its color layer, and the depth channel the readers find in it.
// plate is {path, info, color}; reading is the section's {depthUnit, depthInverse}.
export function autoFillSpec(plate, reading = {}) {
  if (!plate?.path || !plate.info) return null;
  const layer = colorLayer(plate.color) ?? readerLayer(plate.info.channels);
  const depthChannel = plateDepthChannel(plate.info.channels, layer, null);
  if (!depthChannel) return null;
  return { layers: [{ path: plate.path, layer, depthChannel }], depthUnit: reading.depthUnit || 'm', depthInverse: !!reading.depthInverse };
}

// The depth layers after the plate changes: {depth, autoFilled, change}.
// depth is app.depth, autoFilled the layers the app filled last (null when none or when the user has set layers), and offer the plate's autoFillSpec or null.
// Layers the user set or edited stay (change 'kept'); an untouched fill is replaced by the new plate's offer ('filled') or removed ('removed'); with no layers the offer fills them.
export function depthAfterPlate({ depth, autoFilled, offer }) {
  const untouched = !!autoFilled && JSON.stringify(depth) === JSON.stringify(autoFilled);
  if (depth && !untouched) return { depth, autoFilled: null, change: 'kept' };
  if (offer) return { depth: offer, autoFilled: offer, change: 'filled' };
  if (untouched) return { depth: null, autoFilled: null, change: 'removed' };
  return { depth, autoFilled: null, change: 'none' };
}

// The plate focal length an EXR header gives for the rig's sensor width, or null: the header's focal length scaled by the sensor width over the header's horizontal aperture, over the plate's whole width with its overscan; the focal length alone without an aperture.
// camera is the camera metadata of /api/exr/info (focalLengthMm, horizontalApertureMm).
export function headerPlateFocal(camera, sensorWidthMm, overscan = 0) {
  const f = camera?.focalLengthMm;
  if (!(f > 0)) return null;
  const aperture = camera.horizontalApertureMm;
  return aperture > 0 ? (f * sensorWidthMm * (1 + 2 * overscan)) / aperture : f;
}

// Adds the Depth layers section to pane.
export function installDepth(pane, app) {
  const paths = Object.fromEntries(LAYERS.map(([key]) => [key, h('input', { type: 'text', spellcheck: false, placeholder: 'EXR path', doc: `src.depth.${key}` })]));
  // A layer's own depth in the depth unit (inputs.depth.layers[].depth); empty reads the file's depth channel.
  const depths = Object.fromEntries(LAYERS.map(([key]) => [key, h('input', { type: 'text', spellcheck: false, placeholder: 'Z', class: 'num', style: { width: '5em', flex: 'none' }, doc: 'src.depth.depth' })]));
  const rows = LAYERS.map(([key, label]) => {
    const input = paths[key];
    for (const el of [input, depths[key]]) {
      el.addEventListener('keydown', (e) => { if (e.key === 'Enter') apply(); });
      el.addEventListener('change', () => apply());
    }
    return h('div', { class: 'row nowrap' },
      h('span', { class: 'label' }, label), input, depths[key],
      iconButton('folder', '', () => browse(key), { doc: 'src.depth.browse' }));
  });
  const unitSel = h('select', { doc: 'src.depth.unit' }, ...UNITS.map((u) => h('option', { value: u }, u)));
  unitSel.value = 'm';
  unitSel.addEventListener('change', () => apply());
  const inverse = checkbox(false, () => apply(), undefined, { doc: 'src.depth.inverse' });
  const channel = h('input', { type: 'text', spellcheck: false, placeholder: 'Z', doc: 'src.depth.channel' });
  channel.addEventListener('change', () => apply());
  // The rig fields of the stage, as the rig panel's Depth of field and Sensor groups edit them.
  const dofCheck = checkbox(false, (on) => app.edit((d) => { d.depthOfField = { ...d.depthOfField, enabled: on }; }, 'depthOfField.enabled'), undefined, { doc: 'depthOfField.enabled' });
  const plateFocal = scrub({
    value: app.doc?.depthOfField?.plateFocalMm ?? 0, step: 0.1, digits: 2, min: 0, max: 2000, doc: 'depthOfField.plateFocalMm',
    onChange: (v) => app.edit((d) => { d.depthOfField = { ...d.depthOfField, plateFocalMm: v }; }, 'depthOfField.plateFocalMm'),
  });
  const sensorWidth = scrub({
    value: app.doc?.sensor?.width ?? 36, step: 0.05, digits: 3, min: 0.1, doc: 'sensor.width',
    onChange: (v) => app.edit((d) => { d.sensor.width = v; }, 'sensor.width'),
  });
  // Sets plateFocalMm to the focal length the header offers, rounded as the field shows it; returns whether it did.
  const useHeaderFocal = () => {
    const f = offeredFocal();
    return f !== null && app.edit((d) => { d.depthOfField = { ...d.depthOfField, plateFocalMm: Number(f.toFixed(2)) }; }, 'depthOfField.plateFocalMm');
  };
  const headerFocal = button('', useHeaderFocal, { class: 'btn flat hidden', doc: 'src.depth.headerFocal' });
  const note = h('div', { class: 'dim note' });
  const depthGroup = group('src.depth', 'Depth layers', { open: false });
  depthGroup.body.append(
    h('div', { class: 'sources-rows' }, ...rows),
    props([
      ['depth unit', unitSel], ['inverse depth', inverse], ['depth channel', channel],
      ['depth of field', dofCheck],
      ['plate focal (mm)', h('span', { class: 'row nowrap' }, plateFocal.el, headerFocal)],
      ['sensor width (mm)', sensorWidth.el],
    ]),
    note,
  );

  // The plate focal length the loaded EXR's header offers, or null.
  function offeredFocal() {
    const info = pane.exr?.path ? pane.exr.info : null;
    return headerPlateFocal(info?.camera, app.doc?.sensor?.width ?? 36, app.doc?.depthOfField?.plateOverscan ?? 0);
  }

  // The inputs.depth the rows name, or null when every path is empty; a row keeps the color layer app.depth gives its path.
  function spec() {
    const name = channel.value.trim() || null;
    const layers = LAYERS.map(([key], k) => [key, k]).filter(([key]) => cleanPath(paths[key].value)).map(([key, k]) => {
      const path = cleanPath(paths[key].value);
      const held = app.depth?.layers?.[k];
      const layer = { path, layer: held?.path === path ? held.layer ?? null : null, depthChannel: name };
      const d = Number(depths[key].value.trim());
      if (depths[key].value.trim() && Number.isFinite(d) && d > 0) layer.depth = d;
      return layer;
    });
    if (!layers.length) return null;
    return { layers, depthUnit: unitSel.value, depthInverse: !!inverse.checked };
  }

  function apply() {
    app.focusPicker?.refresh();
    const s = spec();
    if (JSON.stringify(s) === JSON.stringify(app.depth)) return;
    app.setDepth(s);
  }

  async function browse(key) {
    try {
      const path = await sidecar.browse('exr');
      if (!path) return;
      paths[key].value = path;
      apply();
    } catch (err) {
      app.status(err.message, true);
    }
  }

  // Shows app.depth in the rows, and the rig fields.
  function sync() {
    const d = app.depth;
    LAYERS.forEach(([key], k) => {
      const value = d?.layers?.[k]?.path || '';
      if (document.activeElement !== paths[key]) paths[key].value = value;
      const depth = d?.layers?.[k]?.depth;
      if (document.activeElement !== depths[key]) depths[key].value = depth > 0 ? String(depth) : '';
    });
    unitSel.value = d?.depthUnit || 'm';
    inverse.checked = !!d?.depthInverse;
    if (document.activeElement !== channel) channel.value = d?.layers?.[0]?.depthChannel || '';
    const count = d?.layers?.length || 0;
    depthGroup.setCount(count ? String(count) : '');
    const on = !!app.doc?.depthOfField?.enabled;
    dofCheck.checked = on;
    plateFocal.set(app.doc?.depthOfField?.plateFocalMm ?? 0);
    sensorWidth.set(app.doc?.sensor?.width ?? 36);
    const f = offeredFocal();
    const differs = f !== null && Math.abs(f - (app.doc?.depthOfField?.plateFocalMm ?? 0)) > 0.005;
    headerFocal.classList.toggle('hidden', !differs);
    if (differs) headerFocal.textContent = `use ${fmt(f, 2)}`;
    note.textContent = !count ? (depthMissing(app.doc, d) ? 'No depth layer is set: depth of field renders nothing while use depth is on.' : '')
      : !isNative() ? 'The browser engine does not render the depth of field; open the scene in the desktop app.'
        : on ? '' : 'Depth is available: switch on depth of field to render the layers.';
  }

  // The plate the layers were last checked against, and the layers the app filled from it.
  let plateKey = '';
  let autoFilled = null;

  // The loaded EXR plate or sequence: {path, info, color}, path the frame pattern of a sequence; null for another kind of input.
  function exrPlate() {
    const exr = pane.exr;
    if (!exr?.path || !exr.info) return null;
    if (app.sequence?.kind === 'exr') return { path: app.sequence.pattern || exr.path, info: exr.info, color: exr.color || exr.used?.color || null };
    if (app.plate?.kind === 'exr') return { path: exr.path, info: exr.info, color: exr.color || exr.used?.color || null };
    return null;
  }

  // Fills or removes the FG layer when the plate changes (depthAfterPlate), and fits the plate focal length to a plate the user opened (FIRST_LOOK.fitToPlate).
  function plateChanged() {
    const plate = exrPlate();
    const key = plate?.path || '';
    if (key === plateKey) return;
    plateKey = key;
    if (plate && FIRST_LOOK.fitToPlate && !app.openingScene && !(app.doc?.depthOfField?.plateFocalMm > 0) && useHeaderFocal()) {
      app.status(`Plate focal length set to ${fmt(app.doc.depthOfField.plateFocalMm, 2)} mm from the plate's header.`, false, 'depth');
    }
    const offer = autoFillSpec(plate, { depthUnit: unitSel.value, depthInverse: !!inverse.checked });
    const next = depthAfterPlate({ depth: app.depth, autoFilled, offer });
    autoFilled = next.autoFilled;
    if (next.change === 'filled') {
      app.setDepth(next.depth);
      app.status(`Depth layer FG set from the plate's ${offer.layers[0].depthChannel} channel.`, false, 'depth');
    } else if (next.change === 'removed') {
      app.setDepth(null);
      app.status('Depth layer FG removed with the plate it was set from.', false, 'depth');
    }
  }

  // The depth source of the focus picker, read when it is asked for.
  app.depthSource = () => {
    const exr = pane.exr;
    const plate = exr?.path && (app.plate?.kind === 'exr' || app.sequence?.kind === 'exr')
      ? { path: exr.path, info: exr.info, color: exr.color || exr.used?.color || null, position: exr.position || exr.used?.position || null }
      : null;
    let camera = null;
    try {
      camera = pane.cameraMatrix?.() || exr?.info?.camera?.cameraToWorld || null;
    } catch {
      camera = null;
    }
    const reading = { depthUnit: unitSel.value, depthInverse: !!inverse.checked, depthChannel: channel.value.trim() || null };
    return depthSourceOf({ depth: app.depth, plate, reading, camera, sceneUnitToMm: app.rig?.camera?.sceneUnitToMm ?? 10 });
  };

  app.on((kinds) => {
    if (kinds.has('plate') || kinds.has('frame')) plateChanged();
    if (kinds.has('depth') || kinds.has('rig') || kinds.has('plate')) sync();
  });
  sync();
  Object.assign(pane, { depthGroup, plateChanged });
}
