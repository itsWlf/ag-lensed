// Depth layers section of the sources pane: the layered plate of the depth of field stage (docs/schema/depthoffield.md), a scene's inputs.depth (docs/SCENE.md).
// Up to three EXR files, nearest first (FG, MG, BG), each with RGBA and a depth channel or a depth of its own, named by path; a path may hold a frame token (%04d or ####), read at the current frame.
// The shell's native engine reads the files itself (lensed_view_depth for the viewport, the scene's inputs for the Render dialog); the browser engine does not render the stage.
// The layers are kept in app.depth, which app.setDepth sets and the viewport, the Render dialog, and Save Scene read.
// An EXR plate or sequence with a depth channel fills the FG layer when no layer is set (depthAfterPlate), and again when the depth channel field is edited while no layer is set (fillFromPlate); a replaced or closed plate takes that layer with it while the user has not edited the layers since.
// Below the layers the section holds the rig's depthOfField.enabled, depthOfField.plateFocalMm, and sensor.width, the fields the rig panel edits, and offers the plate focal length the loaded EXR's header gives (headerPlateFocal).
// With the first look's fit to plate on (core/switches.js FIRST_LOOK.fitToPlate), a plate opened while plateFocalMm is 0 sets it to that focal length, as the offer's button does; a plate a scene file or link opens does not (app.openingScene).
// Depth from (docs/SCENE.md) sets how the depth channel is read: Auto, a renderer's convention, or Custom, which edits inverse depth, normalized depth, and white near; the readout beside it shows the reading in effect, which Auto resolves from each layer's header, channel, and values (POST /api/depth/reading).
// The section also publishes app.depthSource, the depth the focus picker reads (panes/focusPick.js depthSourceOf): the layers, else the loaded EXR plate's depth channel read with this section's depth unit, inverse depth, and depth channel, else its position pass.

import { h, iconButton, checkbox, button, fmt, setOptions } from '../ui/dom.js';
import { group, props } from '../ui/layout.js';
import { scrub } from '../ui/scrub.js';
import { cleanPath } from '../io/files.js';
import { sidecar } from '../io/sidecar.js';
import { isNative } from '../io/native.js';
import { depthSourceOf, colorLayer, readerLayer, plateDepthChannel, DEPTH_CONVENTIONS, depthConvention, depthFromOf, depthOptionsOf, depthReading } from './focusPick.js';
import { FIRST_LOOK } from '../../../core/switches.js';

// The layer rows, nearest first, as [key, label].
const LAYERS = [['fg', 'FG'], ['mg', 'MG'], ['bg', 'BG']];
// Values of inputs.depth.depthUnit.
const UNITS = ['mm', 'cm', 'm', 'in', 'ft'];
// Values of inputs.depth.depthFrom with their option names.
export const DEPTH_FROM = [['auto', 'Auto'], ...DEPTH_CONVENTIONS.map((c) => [c.id, c.label]), ['custom', 'Custom']];

// The short note the quick panel and the rig panel show while depth of field reads depth and no depth layer is set or read (depthMissing).
export const NO_DEPTH_NOTE = 'no depth';
// The tooltip of that note.
export const NO_DEPTH_NOTE_TIP = "Renders nothing: no depth layer is set. Set one in the Sources tab's Depth layers, or switch off use depth.";
// The start of the message of a depth layers read the native viewport failed, DEPTH_ERROR of app/src-tauri/src/native/viewport.rs.
export const DEPTH_ERROR = 'viewport depth layers: ';

// True while doc's depth of field is on with useDepth and depth, app.depth, holds no layer, or error, app.depthError, says its read failed: the stage then has nothing to image (dof_source in engine/lensed-pack/src/pack.rs).
export function depthMissing(doc, depth, error = null) {
  const dof = doc?.depthOfField;
  return !!dof?.enabled && dof.useDepth !== false && (!depth?.layers?.length || !!error);
}

// The tooltip of the no depth note: NO_DEPTH_NOTE_TIP, or the failed read's error.
export function depthNoteTip(error = null) {
  return error ? `Renders nothing: the depth layers did not read (${error}).` : NO_DEPTH_NOTE_TIP;
}

// The error of a depth layers read in a native viewport failure, without DEPTH_ERROR, or null for another failure.
export function depthReadError(err) {
  const message = String(err?.message ?? err ?? '');
  const at = message.indexOf(DEPTH_ERROR);
  return at < 0 ? null : message.slice(at + DEPTH_ERROR.length);
}

// The depth channel the readers find in an EXR plate under the section's reading, or null.
// plate is {path, info, color}; reading is the section's reading (readingSpec), a depthChannel given being the only channel looked for.
export function plateChannelOf(plate, reading = {}) {
  if (!plate?.path || !plate.info) return null;
  const layer = colorLayer(plate.color) ?? readerLayer(plate.info.channels);
  return plateDepthChannel(plate.info.channels, layer, reading.depthChannel || null, reading.depthFrom || 'auto');
}

// The inputs.depth an EXR plate offers, or null: one layer of the plate's file (its frame pattern for a sequence) and its color layer, when the readers find a depth channel in it (plateChannelOf).
// The layer names the channel of the reading; without one it names the channel found under Custom, and none under another choice, so the readers find it.
export function autoFillSpec(plate, reading = {}) {
  const found = plateChannelOf(plate, reading);
  if (!found) return null;
  const layer = colorLayer(plate.color) ?? readerLayer(plate.info.channels);
  const from = reading.depthFrom || 'auto';
  return { layers: [{ path: plate.path, layer, depthChannel: reading.depthChannel || (from === 'custom' ? found : null) }], ...readingSpec({ ...reading, depthFrom: from }) };
}

// The reading fields of inputs.depth from the section's values: depthUnit, depthInverse, and depthFrom always, the normalized fields when they are set.
// The switches of Custom are written false under another choice.
export function readingSpec({ depthUnit = 'm', depthInverse = false, depthFrom = 'auto', depthNormalized = false, depthNear = null, depthFar = null, depthWhiteNear = false } = {}) {
  const custom = depthFrom === 'custom';
  const out = { depthUnit: depthUnit || 'm', depthInverse: custom && !!depthInverse, depthFrom };
  if (custom && depthNormalized) out.depthNormalized = true;
  if (typeof depthNear === 'number') out.depthNear = depthNear;
  if (typeof depthFar === 'number') out.depthFar = depthFar;
  if (custom && depthWhiteNear) out.depthWhiteNear = true;
  return out;
}

// The readings of a depth spec's layers, by depthReading of panes/focusPick.js from the evidence of POST /api/depth/reading; a layer is null while its evidence is missing under Auto or its file did not read.
export function layerReadings(depth, evidence) {
  if (!depth?.layers?.length) return [];
  const options = depthOptionsOf(depth);
  const auto = options.from === 'auto' || (options.from !== 'custom' && !depthConvention(options.from));
  return depth.layers.map((l, k) => {
    const e = evidence?.layers?.[k];
    if (e?.error || (auto && !e)) return null;
    return depthReading(options, e?.attributes || {}, e?.channel ?? null, e?.stats ?? null);
  });
}

// The readout beside Depth from: the one reading of every layer, else each layer's after its row label, else "Auto" while Auto waits for its evidence.
export function depthReadout(depth, evidence) {
  const readings = layerReadings(depth, evidence);
  if (!readings.length) return '';
  const texts = readings.map((r) => r?.readout ?? null);
  const known = texts.filter((t) => t !== null);
  if (!known.length) return depthFromOf(depth) === 'custom' ? '' : 'Auto';
  if (new Set(known).size === 1 && known.length === texts.length) return known[0];
  return texts.map((t, k) => (t === null ? null : `${LAYERS[k][1]}: ${t}`)).filter(Boolean).join('; ');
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
// options.evidence(body) answers POST /api/depth/reading (sidecar.depthReading by default), and options.info(path, frame) GET /api/exr/info (sidecar.exrInfo).
export function installDepth(pane, app, { evidence = (body) => sidecar.depthReading(body), info = (path, frame) => sidecar.exrInfo(path, frame) } = {}) {
  const paths = Object.fromEntries(LAYERS.map(([key]) => [key, h('input', { type: 'text', spellcheck: false, placeholder: 'EXR path', doc: `src.depth.${key}` })]));
  // A layer's own depth in the depth unit (inputs.depth.layers[].depth); empty reads the file's depth channel.
  const depths = Object.fromEntries(LAYERS.map(([key]) => [key, h('input', { type: 'text', spellcheck: false, placeholder: 'depth', class: 'num', style: { width: '5em', flex: 'none' }, doc: 'src.depth.depth' })]));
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
  const fromSel = h('select', { doc: 'src.depth.from', 'aria-label': 'depth from' }, ...DEPTH_FROM.map(([id, label]) => h('option', { value: id }, label)));
  fromSel.value = 'auto';
  // Choosing a convention sets the depth unit it names.
  fromSel.addEventListener('change', () => {
    const unit = depthConvention(fromSel.value)?.unit;
    if (unit) unitSel.value = unit;
    apply();
  });
  const readout = h('span', { class: 'dim' });
  const unitSel = h('select', { doc: 'src.depth.unit' }, ...UNITS.map((u) => h('option', { value: u }, u)));
  unitSel.value = 'm';
  unitSel.addEventListener('change', () => apply());
  const inverse = checkbox(false, () => apply(), undefined, { doc: 'src.depth.inverse' });
  const normalized = checkbox(false, () => apply(), undefined, { doc: 'src.depth.normalized' });
  const whiteNear = checkbox(false, () => apply(), undefined, { doc: 'src.depth.whiteNear' });
  // The near and far depths of a normalized channel in the depth unit; empty leaves them unset.
  const near = h('input', { type: 'text', spellcheck: false, class: 'num', placeholder: 'near', doc: 'src.depth.near' });
  const far = h('input', { type: 'text', spellcheck: false, class: 'num', placeholder: 'far', doc: 'src.depth.far' });
  for (const el of [near, far]) {
    el.addEventListener('keydown', (e) => { if (e.key === 'Enter') apply(); });
    el.addEventListener('change', () => apply());
  }
  // The channels of the first layer's file, else of the plate's, after Auto, which has the readers find the channel (showChannels).
  const channel = h('select', { doc: 'src.depth.channel' }, h('option', { value: '' }, 'Auto'));
  // With no layer set, a chosen channel fills the FG layer from the plate again (fillFromPlate).
  channel.addEventListener('change', () => (!app.depth && !spec() ? fillFromPlate() : apply()));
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
  // The rows of Custom, read only under another choice, and the rows of a normalized depth, shown while the reading in effect is normalized.
  const customProps = props([['inverse depth', inverse], ['normalized depth', normalized]]);
  const rangeProps = props([['near', near], ['far', far], ['white near', whiteNear]]);
  depthGroup.body.append(
    h('div', { class: 'sources-rows' }, ...rows),
    props([['depth from', h('span', { class: 'row nowrap' }, fromSel, readout)], ['depth channel', channel], ['depth unit', unitSel]]),
    customProps,
    rangeProps,
    props([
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

  // A number >= 0 a near or far field holds, else null.
  const distance = (el) => {
    const t = el.value.trim();
    const v = Number(t);
    return t && Number.isFinite(v) && v >= 0 ? v : null;
  };

  // The section's reading fields (readingSpec).
  function reading() {
    return readingSpec({
      depthUnit: unitSel.value, depthInverse: inverse.checked, depthFrom: fromSel.value, depthNormalized: normalized.checked,
      depthNear: distance(near), depthFar: distance(far), depthWhiteNear: whiteNear.checked,
    });
  }

  // The inputs.depth the rows name, or null when every path is empty; a row keeps the color layer app.depth gives its path.
  // A channel chosen goes to every layer; while the choice is the one shown for app.depth, each layer keeps its own.
  function spec() {
    const name = channel.value || null;
    const edited = name !== (app.depth?.layers?.[0]?.depthChannel || null);
    const layers = LAYERS.map(([key], k) => [key, k]).filter(([key]) => cleanPath(paths[key].value)).map(([key, k]) => {
      const path = cleanPath(paths[key].value);
      const held = app.depth?.layers?.[k];
      const same = held?.path === path;
      const layer = { path, layer: same ? held.layer ?? null : null, depthChannel: same && !edited ? held.depthChannel ?? null : name };
      const d = Number(depths[key].value.trim());
      if (depths[key].value.trim() && Number.isFinite(d) && d > 0) layer.depth = d;
      return layer;
    });
    if (!layers.length) return null;
    return { layers, ...reading() };
  }

  function apply() {
    app.focusPicker?.refresh();
    const s = spec();
    if (JSON.stringify(s) === JSON.stringify(app.depth)) return showReading();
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
    if (d) {
      fromSel.value = depthFromOf(d);
      unitSel.value = d.depthUnit || 'm';
      if (document.activeElement !== near) near.value = typeof d.depthNear === 'number' ? String(d.depthNear) : '';
      if (document.activeElement !== far) far.value = typeof d.depthFar === 'number' ? String(d.depthFar) : '';
    }
    showReading();
    fetchEvidence();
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
        : app.depthError ? `The depth layers did not read: ${app.depthError}`
        : on ? '' : 'Depth is available: switch on depth of field to render the layers.';
  }

  // The evidence of POST /api/depth/reading for app.depth at the current frame, and the request it answers.
  let evidenceKey = '';
  let evidenceAnswer = null;

  // Asks for the evidence of the layers when they or the frame change; the answer shows in the readout.
  function fetchEvidence() {
    const d = app.depth;
    const framed = !!d?.layers?.some((l) => /%\d*d|#/.test(l.path || ''));
    const body = d?.layers?.length ? { depth: d, frame: framed ? app.frameNumber?.() ?? null : null } : null;
    const key = body ? JSON.stringify(body) : '';
    if (key === evidenceKey) return;
    evidenceKey = key;
    evidenceAnswer = null;
    if (!body) return;
    Promise.resolve()
      .then(() => evidence(body))
      .then((answer) => {
        if (key !== evidenceKey) return;
        evidenceAnswer = answer;
        showReading();
      })
      .catch(() => {});
  }

  // The file whose channels were read last, its channels, and the options shown.
  let channelsPath = null;
  let channels = [];
  let channelsShown = '';

  // Fills the depth channel menu with the channels of the first layer's file, else of the plate, and picks the channel app.depth names, else the one chosen while the file has it.
  // The channels of a file other than the open plate are asked for once.
  function showChannels() {
    const plate = exrPlate();
    const path = app.depth?.layers?.[0]?.path || plate?.path || null;
    if (path !== channelsPath) {
      channelsPath = path;
      channels = [];
      if (path && path === plate?.path) channels = plate.info.channels || [];
      else if (path) {
        const framed = /%\d*d|#/.test(path);
        Promise.resolve()
          .then(() => info(path, framed ? app.frameNumber?.() ?? null : null))
          .then((answer) => {
            if (path !== channelsPath) return;
            channels = answer?.channels || [];
            showChannels();
          })
          .catch(() => {});
      }
    }
    const chosen = app.depth ? app.depth.layers?.[0]?.depthChannel || '' : channel.value;
    const found = app.depth && !chosen ? evidenceAnswer?.layers?.[0]?.channel : null;
    // A channel the scene names stays listed when the file lacks it or is not read yet.
    const names = chosen && app.depth && !channels.includes(chosen) ? [chosen, ...channels] : channels;
    const options = [['', found ? `Auto: ${found}` : 'Auto'], ...names];
    const key = JSON.stringify(options);
    if (key !== channelsShown) {
      channelsShown = key;
      setOptions(channel, options);
    }
    channel.value = names.includes(chosen) ? chosen : '';
  }

  // Shows the reading in effect: the readout, and under a choice other than Custom the inverse, normalized, and white near the first layer reads with, read only.
  function showReading() {
    const d = app.depth;
    const from = d ? depthFromOf(d) : fromSel.value;
    const custom = from === 'custom';
    for (const el of [inverse, normalized, whiteNear]) el.disabled = !custom;
    const first = layerReadings(d, evidenceAnswer)[0] ?? null;
    if (custom) {
      inverse.checked = !!(d ? d.depthInverse : inverse.checked);
      normalized.checked = !!(d ? d.depthNormalized : normalized.checked);
      whiteNear.checked = !!(d ? d.depthWhiteNear : whiteNear.checked);
    } else {
      inverse.checked = first?.encoding === 'inverse';
      normalized.checked = first?.encoding === 'normalized';
      whiteNear.checked = !!first?.whiteNear;
    }
    showChannels();
    const normalizedNow = custom ? normalized.checked : depthConvention(from)?.encoding === 'normalized' || layerReadings(d, evidenceAnswer).some((r) => r?.encoding === 'normalized');
    rangeProps.classList.toggle('hidden', !normalizedNow);
    readout.textContent = d ? depthReadout(d, evidenceAnswer) : '';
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
    const offer = autoFillSpec(plate, reading());
    const next = depthAfterPlate({ depth: app.depth, autoFilled, offer });
    autoFilled = next.autoFilled;
    if (next.change === 'filled') {
      app.setDepth(next.depth);
      app.status(`Depth layer FG set from the plate's ${offer.layers[0].depthChannel ?? plateChannelOf(plate, offer)} channel.`, false, 'depth');
    } else if (next.change === 'removed') {
      app.setDepth(null);
      app.status('Depth layer FG removed with the plate it was set from.', false, 'depth');
    }
  }

  // Fills the FG layer from the loaded EXR plate with the depth channel chosen, or the one the readers find under Auto; with no layer set only.
  function fillFromPlate() {
    const plate = exrPlate();
    if (!plate || app.depth) return;
    const name = channel.value || null;
    const offer = autoFillSpec(plate, { ...reading(), depthChannel: name });
    if (!offer) {
      if (name) app.status(`The plate has no channel ${name}.`, true, 'depth');
      return;
    }
    autoFilled = offer;
    app.setDepth(offer);
    app.status(`Depth layer FG set from the plate's ${offer.layers[0].depthChannel ?? plateChannelOf(plate, offer)} channel.`, false, 'depth');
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
    const plateReading = { ...reading(), depthChannel: channel.value || null };
    return depthSourceOf({ depth: app.depth, plate, reading: plateReading, camera, sceneUnitToMm: app.rig?.camera?.sceneUnitToMm ?? 10 });
  };

  app.on((kinds) => {
    if (kinds.has('plate') || kinds.has('frame')) plateChanged();
    if (kinds.has('depth') || kinds.has('depthRead') || kinds.has('rig') || kinds.has('plate')) sync();
    else if (kinds.has('frame')) fetchEvidence();
  });
  sync();
  Object.assign(pane, { depthGroup, plateChanged, fillFromPlate });
}
