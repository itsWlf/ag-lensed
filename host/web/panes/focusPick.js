// Focus picker: a button beside each focus distance control arms a pick in the viewport, and a click there sets sensor.focusDistanceMm from the depth under it (docs/schema/depthoffield.md, Focus picker).
// The depth comes from the first source the session has: the depth layers (app.depth, a scene's inputs.depth), else a depth channel of the loaded EXR plate, else its position pass with a camera matrix (depthSourceOf).
// The sidecar or the desktop shell reads the depth at full resolution (POST /api/depth/sample); core/focuspick.js maps the frame point to the plate and converts the depth to the focus distance.
// While armed, the viewport (panes/viewport.js) gives its left clicks to the picker in place of the manual source drag, Alt drag and middle drag still pan, and moving the pointer shows the depth under it in the status line.
// A click sets the focus as one undo step and disarms; Shift click keeps the picker armed; Escape or a second click on a button disarms it.
// Without a depth source a click on a button arms nothing and shows what is missing in the status line.

import { iconButton } from '../ui/dom.js';
import { tip } from '../docs/index.js';
import { sidecar } from '../io/sidecar.js';
import { rigAtFrame, setAnimated } from '../../../core/animation.js';
import { frameToPlate, pickedFocus, plateCamera } from '../../../core/focuspick.js';

// The doc key of every pick button.
export const FOCUS_PICK_DOC = 'quick.focusPick';
// The tooltip of a pick button while the session has no depth to read.
export const NO_DEPTH_TIP = 'Needs depth layers, a depth channel in the plate, or a position pass with a camera matrix.';
// The status line after a click on a pick button while the session has no depth to read.
export const NO_DEPTH_STATUS = 'The focus picker needs depth layers, a depth channel in the plate, or a position pass with a camera matrix.';
// The status line while the picker is armed.
export const ARMED_TEXT = 'Click the viewport to set the focus; Shift click keeps picking, Escape cancels.';

// The frame point under a pointer position over the viewport stage, in sensor pixels from the frame's top left, through the stage's pan and zoom (view) and the desqueeze stretch.
export function stageToFrame(clientX, clientY, rect, view, squeeze = 1) {
  return { col: (clientX - rect.left - view.tx) / (view.scale * squeeze), row: (clientY - rect.top - view.ty) / view.scale };
}

// The channel name without its part qualifier (`part/`).
function bare(name) {
  return name.slice(name.lastIndexOf('/') + 1);
}

// The part or layer a color channel list is read from, as the readers name it: the first channel's name without its last component (`beauty.R` gives beauty, `rgba/R` gives rgba), or null for bare channels.
export function colorLayer(color) {
  const first = Array.isArray(color) ? color[0] : null;
  if (typeof first !== 'string') return null;
  const cut = Math.max(first.lastIndexOf('.'), first.lastIndexOf('/'));
  return cut > 0 ? first.slice(0, cut) : null;
}

// The layer the readers take color from when none is named: null when the file has bare R, G, B or Y channels, else the first prefix with R, G, and B (pick_rgb of engine/lensed-pack/src/plate.rs).
export function readerLayer(channels) {
  const names = (channels || []).map(bare);
  const has = new Set(names);
  if ((has.has('R') && has.has('G') && has.has('B')) || has.has('Y')) return null;
  for (const n of names) {
    const cut = n.lastIndexOf('.');
    if (cut <= 0) continue;
    const p = n.slice(0, cut);
    if (has.has(`${p}.R`) && has.has(`${p}.G`) && has.has(`${p}.B`)) return p;
  }
  return null;
}

// The depth channel rule (docs/SCENE.md, Depth channel), DEPTH_CHANNEL_NAMES, DEPTH_LAYER_CHANNELS, and NOT_DEPTH_LAYERS of engine/lensed-pack/src/plate.rs.
export const DEPTH_CHANNEL_NAMES = ['Z', 'depth.Z', 'depth', 'Depth.Z', 'Pz', 'z'];
export const DEPTH_LAYER_CHANNELS = ['z', 'y', 'r'];
export const NOT_DEPTH_LAYERS = ['p', 'n', 'pworld', 'pref', 'wp', 'worldp', 'vector', 'motion', 'velocity', 'mist'];

// A name component lowercased with `_`, `-`, and spaces removed.
const word = (name) => name.replace(/[_\- ]/g, '').toLowerCase();
// True for z, pz, or a word ending in depth (Depth, zDepth, Z-depth, WorldDepth).
const isDepthWord = (name) => ['z', 'pz'].includes(word(name)) || word(name).endsWith('depth');
// True for a layer name of a position, normal, motion, or mist pass.
const isNotDepthLayer = (name) => NOT_DEPTH_LAYERS.includes(word(name)) || word(name).includes('position') || word(name).includes('normal');

// [rank, parent layer] of a channel the general pattern accepts, else null, as depth_pattern of plate.rs.
function depthPattern(name) {
  const parts = name.split('.');
  if (parts.length === 1) return isDepthWord(name) ? [0, ''] : null;
  const rank = DEPTH_LAYER_CHANNELS.indexOf(parts[parts.length - 1].toLowerCase());
  if (rank < 0 || !isDepthWord(parts[parts.length - 2])) return null;
  return [rank, parts.slice(0, -2).join('.')];
}

// [index into parts, channel name] of the depth channel by the rule of find_depth_channel in engine/lensed-pack/src/plate.rs, or null.
// parts lists the channel names of each part, the part of the RGB first; prefix is the RGB layer's prefix ('' for bare R, G, B); named is the depth channel field.
export function findDepthChannel(parts, prefix, named = null) {
  const exact = (w) => {
    const i = parts.findIndex((names) => names.includes(w));
    return i < 0 ? null : [i, w];
  };
  if (named) return exact(named);
  const own = new Set(prefix ? ['R', 'G', 'B', 'A', 'Y'].map((c) => `${prefix}.${c}`) : []);
  const allowed = (n) => !own.has(n) && !n.split('.').slice(0, -1).some(isNotDepthLayer);
  const wanted = [...(prefix ? [`${prefix}.Z`] : []), ...DEPTH_CHANNEL_NAMES];
  for (const w of wanted) {
    const found = allowed(w) ? exact(w) : null;
    if (found) return found;
  }
  const matches = [];
  parts.forEach((names, i) => {
    for (const n of names) {
      const m = allowed(n) ? depthPattern(n) : null;
      if (m) matches.push([i, m[0], n, m[1]]);
    }
  });
  matches.sort((a, b) => a[0] - b[0] || a[1] - b[1] || (a[2] < b[2] ? -1 : a[2] > b[2] ? 1 : 0));
  const cut = prefix.lastIndexOf('.');
  const parent = cut < 0 ? '' : prefix.slice(0, cut);
  const chosen = (prefix && matches.find((m) => m[3] === parent)) || matches[0];
  return chosen ? [chosen[0], chosen[2]] : null;
}

// The renderer conventions of Depth from (docs/SCENE.md), DEPTH_CONVENTIONS of engine/lensed-pack/src/plate.rs, in the order Auto looks for their stamps and marks.
// software: the start of a software attribute's value, any case; attribute: the start of an attribute name; marks: lowercase text of a channel name; channels: names looked for first when chosen by name; unit: the unit Auto reads in and choosing it sets, null for the depth unit.
export const DEPTH_CONVENTIONS = [
  { id: 'blender', label: 'Blender', software: 'blender', attribute: '', marks: [], channels: [], encoding: 'distance', whiteNear: false, unit: 'm' },
  { id: 'arnold', label: 'Arnold', software: '', attribute: 'arnold/', marks: [], channels: ['Z'], encoding: 'distance', whiteNear: false, unit: null },
  { id: 'karma', label: 'Karma', software: '', attribute: '', marks: [], channels: ['depth'], encoding: 'distance', whiteNear: false, unit: null },
  { id: 'redshift', label: 'Redshift', software: '', attribute: 'rs/', marks: [], channels: [], encoding: 'distance', whiteNear: false, unit: null },
  { id: 'vray', label: 'V-Ray', software: '', attribute: '', marks: ['vrayzdepth'], channels: [], encoding: 'normalized', whiteNear: false, unit: null },
  { id: 'unreal', label: 'Unreal', software: '', attribute: 'unreal/', marks: ['movierenderqueue_worlddepth'], channels: [], encoding: 'distance', whiteNear: false, unit: 'cm' },
  { id: 'nuke', label: 'Nuke', software: '', attribute: '', marks: [], channels: ['depth.Z'], encoding: 'inverse', whiteNear: false, unit: null },
];
// Millimeters per unit of inputs.depth.depthUnit, DEPTH_UNITS of engine/lensed-pack/src/plate.rs.
export const DEPTH_UNIT_MM = { mm: 1, cm: 10, m: 1000, in: 25.4, ft: 304.8 };

// The convention of a depthFrom id, null for auto, custom, and an unknown id.
export const depthConvention = (id) => DEPTH_CONVENTIONS.find((c) => c.id === id) || null;

// The depth convention of a scene's inputs.depth, depth_from of engine/lensed-pack/src/document.rs: depthFrom, else custom for any explicit reading of an older scene, else auto.
export function depthFromOf(depth) {
  if (typeof depth?.depthFrom === 'string') return depth.depthFrom;
  const unit = typeof depth?.depthUnit === 'string' && depth.depthUnit !== 'm';
  const switched = depth?.depthInverse === true || depth?.depthNormalized === true;
  const named = Array.isArray(depth?.layers) && depth.layers.some((l) => typeof l?.depthChannel === 'string' && l.depthChannel !== '');
  return unit || switched || named ? 'custom' : 'auto';
}

// The reading options of a scene's inputs.depth, as depth_files of engine/lensed-pack/src/document.rs makes them.
export function depthOptionsOf(depth) {
  const num = (v) => (typeof v === 'number' ? v : null);
  return {
    from: depthFromOf(depth),
    unitMm: DEPTH_UNIT_MM[depth?.depthUnit || 'm'] ?? 1000,
    inverse: depth?.depthInverse === true,
    normalized: depth?.depthNormalized === true,
    near: num(depth?.depthNear),
    far: num(depth?.depthFar),
    whiteNear: depth?.depthWhiteNear === true,
  };
}

// The name of a depth unit by its millimeters, depth_unit_name of engine/lensed-pack/src/plate.rs.
export const depthUnitName = (mm) => Object.keys(DEPTH_UNIT_MM).find((n) => DEPTH_UNIT_MM[n] === mm) ?? `${mm} mm`;

// False for a normalized reading without a near and a far that are finite, not negative, and different, DepthReading::ready of plate.rs.
export function readingReady(r) {
  const ok = (x) => typeof x === 'number' && Number.isFinite(x) && x >= 0;
  return r.encoding !== 'normalized' || (ok(r.near) && ok(r.far) && r.near !== r.far);
}

// True when a channel's statistics agree with an encoding, depth_stats_agree of plate.rs.
function statsAgree(encoding, stats) {
  if (!stats) return true;
  if (encoding === 'distance') return stats.max > 1;
  if (encoding === 'normalized') return stats.min >= 0 && stats.max <= 1;
  return true;
}

// How a layer's depth channel is read, depth_reading of engine/lensed-pack/src/plate.rs: {convention, encoding, whiteNear, unitMm, near, far, confident, readout}.
// options is depthOptionsOf's; attributes the header's [name, text] pairs or a name to text object; channel the depth channel found or null; stats {finite, min, max} or null.
export function depthReading(options, attributes, channel, stats) {
  const pairs = Array.isArray(attributes) ? attributes : Object.entries(attributes || {});
  const named = depthConvention(options.from);
  const auto = !named && options.from !== 'custom';
  let conv = named;
  let confident = true;
  if (auto) {
    const stamped = DEPTH_CONVENTIONS.find((c) => pairs.some(([n, v]) =>
      (c.software && n.toLowerCase() === 'software' && String(v).toLowerCase().startsWith(c.software)) || (c.attribute && n.startsWith(c.attribute)))) || null;
    const lower = (channel || '').toLowerCase();
    const marked = DEPTH_CONVENTIONS.find((c) => c.marks.some((m) => lower.includes(m))) || null;
    const found = stamped && marked && stamped.id !== marked.id ? null : stamped || marked;
    confident = !!found && statsAgree(found.encoding, stats);
    conv = confident ? found : null;
  }
  let encoding = 'distance';
  let whiteNear = false;
  if (conv) [encoding, whiteNear] = [conv.encoding, conv.whiteNear];
  else if (options.from === 'custom' && options.normalized) [encoding, whiteNear] = ['normalized', options.whiteNear];
  else if (options.from === 'custom' && options.inverse) encoding = 'inverse';
  const unitMm = auto && conv?.unit ? DEPTH_UNIT_MM[conv.unit] : options.unitMm;
  const r = { convention: conv ? conv.id : null, encoding, whiteNear, unitMm, near: options.near, far: options.far, confident };
  const unit = depthUnitName(unitMm);
  const body = readingReady(r) ? `${encoding}, ${unit}` : 'normalized: enter near and far';
  const text = conv && encoding === 'distance' ? `${conv.label}, ${unit}` : conv ? `${conv.label}, ${body}` : body;
  r.readout = `${auto ? 'Auto: ' : ''}${text}${confident ? '' : ' (unconfirmed)'}`;
  return r;
}

// The depth in mm of a channel value by a reading, infinity where it is not finite or not positive, DepthReading::depth_mm of plate.rs.
export function readingDepthMm(r, v) {
  let d;
  if (r.encoding === 'inverse') d = r.unitMm / v;
  else if (r.encoding === 'normalized') {
    const t = r.whiteNear ? 1 - v : v;
    d = ((r.near ?? NaN) + t * ((r.far ?? NaN) - (r.near ?? NaN))) * r.unitMm;
  } else d = v * r.unitMm;
  return Number.isFinite(d) && d > 0 ? d : Infinity;
}

// [index into parts, channel name] of a layer's depth channel, find_layer_channel of plate.rs: the named one, else a convention's channels chosen by name, else findDepthChannel.
export function findLayerChannel(parts, prefix, named, from) {
  if (named == null) {
    for (const w of depthConvention(from)?.channels || []) {
      const i = parts.findIndex((names) => names.includes(w));
      if (i >= 0) return [i, w];
    }
  }
  return findDepthChannel(parts, prefix, named);
}

// The statistics of a depth channel's finite values, {finite, min, max}, or null when none is finite, depth_stats of plate.rs.
export function depthStats(values) {
  let [finite, min, max] = [0, Infinity, -Infinity];
  for (const v of values) {
    if (!Number.isFinite(v)) continue;
    finite += 1;
    min = Math.min(min, v);
    max = Math.max(max, v);
  }
  return finite ? { finite, min, max } : null;
}

// The depth channel a plate's readers find among its channels (docs/SCENE.md, Depth channel), without its part qualifier; null when it has none.
// Channels qualified `part/` are grouped by part in list order, the part holding the color layer's R or Y first; a layer that names a part (`rgba` of `rgba/R`) reads the part's bare channels.
export function plateDepthChannel(channels, layer, named, from = 'auto') {
  const groups = new Map();
  for (const c of channels || []) {
    const cut = c.lastIndexOf('/');
    const part = cut < 0 ? '' : c.slice(0, cut);
    if (!groups.has(part)) groups.set(part, []);
    groups.get(part).push(bare(c));
  }
  const holds = (names, p) => names.includes(p ? `${p}.R` : 'R') || names.includes(p ? `${p}.Y` : 'Y');
  let prefix = layer ? bare(layer) : '';
  const parts = [...groups.values()];
  let rgb = parts.findIndex((names) => holds(names, prefix));
  if (rgb < 0 && layer && groups.has(layer)) {
    prefix = '';
    rgb = parts.indexOf(groups.get(layer));
  }
  if (rgb > 0) parts.unshift(...parts.splice(rgb, 1));
  const found = findLayerChannel(parts, prefix, named || null, from);
  return found ? found[1] : null;
}

// The fields of Depth from that reading sets, DEPTH_READING_FIELDS of engine/lensed-session/src/api/depth.rs, without those it leaves out.
export const DEPTH_READING_FIELDS = ['depthFrom', 'depthNormalized', 'depthNear', 'depthFar', 'depthWhiteNear'];
const readingFields = (reading) => Object.fromEntries(DEPTH_READING_FIELDS.filter((k) => reading[k] !== undefined).map((k) => [k, reading[k]]));

// The depth source of a session, or null: {kind, body}, where body is the request of POST /api/depth/sample without u, v, and frame.
// depth is app.depth; plate is the loaded EXR's {path, info, color, position} or null; reading is the Depth layers section's {depthUnit, depthInverse, depthChannel} and the fields of DEPTH_READING_FIELDS it sets; camera is the position pass's camera to world matrix or null.
export function depthSourceOf({ depth, plate, reading = {}, camera = null, sceneUnitToMm = 10 }) {
  if (depth?.layers?.length) return { kind: 'layers', body: { kind: 'layers', depth } };
  if (!plate?.path || !plate.info) return null;
  const layer = colorLayer(plate.color) ?? readerLayer(plate.info.channels);
  const channel = plateDepthChannel(plate.info.channels, layer, reading.depthChannel || null);
  if (channel) {
    return {
      kind: 'plate',
      body: { kind: 'plate', path: plate.path, layer, depthChannel: reading.depthChannel || null, depthUnit: reading.depthUnit || 'm', depthInverse: !!reading.depthInverse, ...readingFields(reading) },
    };
  }
  if (Array.isArray(plate.position) && plate.position.length === 3 && Array.isArray(camera) && camera.length === 16) {
    return { kind: 'position', body: { kind: 'position', path: plate.path, channels: plate.position, cameraToWorld: camera, sceneUnitToMm } };
  }
  return null;
}

// A distance in mm as meters to three significant digits, the focus control's unit.
export function meters(mm) {
  return String(Number((mm / 1000).toPrecision(3)));
}

// Creates the picker of the app; options.sample(body) answers a depth request (sidecar.depthSample by default), options.keys is the target of the Escape key (document by default).
// Returns {button(), arm(), cancel(), toggle(), refresh(), hover(point), pick(point, keep), source(), armed}.
export function createFocusPicker(app, { sample = (body) => sidecar.depthSample(body), keys = globalThis.document } = {}) {
  const buttons = [];
  // The buttons seen in the page.
  const placed = new WeakSet();
  let armed = false;
  // The hover readout: one request in flight, and the last point that arrived while it was.
  let hovering = false;
  let pendingHover = null;

  const source = () => app.depthSource?.() || null;

  function refresh() {
    // A button that was in the page and left it (the rig panel rebuilds its groups) is forgotten.
    for (let i = buttons.length - 1; i >= 0; i--) {
      const b = buttons[i];
      if (b.isConnected) placed.add(b);
      else if (placed.has(b)) buttons.splice(i, 1);
    }
    const src = source();
    if (!src && armed) cancel();
    // Without a source a button stays clickable and dimmed, and a click says in the status line what is missing.
    for (const b of buttons) {
      b.classList.toggle('no-source', !src);
      b.setAttribute('aria-disabled', src ? 'false' : 'true');
      b.title = src ? tip(FOCUS_PICK_DOC) : NO_DEPTH_TIP;
      b.classList.toggle('on', armed);
      b.setAttribute('aria-pressed', armed ? 'true' : 'false');
    }
    app.onFocusPick?.(armed);
  }

  function arm() {
    if (armed || !source()) return;
    armed = true;
    app.status(ARMED_TEXT, false, 'focus');
    refresh();
  }

  function cancel() {
    if (!armed) return;
    armed = false;
    pendingHover = null;
    app.status('', false, 'focus');
    refresh();
  }

  function toggle() {
    if (armed) cancel();
    else if (!source()) app.status(NO_DEPTH_STATUS, false, 'focus');
    else arm();
  }

  // A pick button: focusable, Enter or a click toggles the picker.
  function button() {
    const b = iconButton('eyedropper', '', () => toggle(), { doc: FOCUS_PICK_DOC, cls: 'focus-pick' });
    buttons.push(b);
    refresh();
    return b;
  }

  // The request and the conversion inputs for a frame point, or a reason it has none.
  function request(point) {
    const src = source();
    if (!src) return { reason: NO_DEPTH_TIP };
    const { cols, rows } = app.rig.sensor;
    if (!(point.col >= 0 && point.row >= 0 && point.col < cols && point.row < rows)) return { reason: 'Outside the frame.' };
    const frame = app.frameNumber();
    const posed = rigAtFrame(app.doc, frame);
    // A focus edit sets sensor.z to "auto" (core/animation.js setAnimated), so the depth converts on the rig with an automatic sensor plane.
    const doc = { ...posed, sensor: { ...posed.sensor, z: 'auto' } };
    const camera = plateCamera(doc);
    // With depthOfField.compensateDistortion the layers hold the frame's geometry, so a frame point maps to the layer point at the same place.
    const geometry = src.kind === 'layers' ? { overscan: doc.depthOfField?.plateOverscan || 0, scale: doc.depthOfField?.compensateDistortion ? 1 : camera.scale } : {};
    const { u, v } = frameToPlate(point.col, point.row, cols, rows, geometry);
    if (!(u >= 0 && u <= 1 && v >= 0 && v <= 1)) return { reason: 'Outside the plate.' };
    const atFrame = src.kind === 'layers' ? frame : app.sequence ? app.frame : null;
    return { src, doc, camera, body: { ...src.body, u, v, frame: atFrame } };
  }

  // The text of a sample: the depth in meters, at infinity, or uncovered.
  function depthText(res) {
    if (!res.covered) return 'no depth layer here';
    return res.depthMm === null ? 'infinity' : `${meters(res.depthMm)} m`;
  }

  // Shows the depth under a frame point in the status line while armed.
  async function hover(point) {
    if (!armed) return;
    if (hovering) {
      pendingHover = point;
      return;
    }
    hovering = true;
    try {
      const r = request(point);
      if (r.reason) app.status(`${ARMED_TEXT} ${r.reason}`, false, 'focus');
      else {
        const res = await sample(r.body);
        if (armed) app.status(`Depth ${depthText(res)}. ${ARMED_TEXT}`, false, 'focus');
      }
    } catch (err) {
      if (armed) app.status(`Depth: ${err.message}`, true, 'focus');
    } finally {
      hovering = false;
    }
    if (pendingHover && armed) {
      const next = pendingHover;
      pendingHover = null;
      await hover(next);
    }
  }

  // Sets the focus from the depth under a frame point: one undo step; the picker disarms unless keep is set.
  // Resolves to the focus distance set in mm, or null when nothing was set.
  async function pick(point, keep = false) {
    if (!armed) return null;
    let r;
    try {
      r = request(point);
    } catch (err) {
      app.status(`Focus not set: ${err.message}`, true, 'focus');
      return null;
    }
    if (r.reason) {
      app.status(r.reason, false, 'focus');
      return null;
    }
    let res;
    let focus;
    try {
      res = await sample(r.body);
      if (!res.covered) {
        app.status('No depth layer covers that point; the focus is unchanged.', false, 'focus');
        return null;
      }
      focus = pickedFocus(r.doc, res.depthMm, r.camera);
    } catch (err) {
      app.status(`Focus not set: ${err.message}`, true, 'focus');
      return null;
    }
    const frame = app.frameNumber();
    const applied = app.edit((d) => setAnimated(d, 'sensor.focusDistanceMm', frame, focus.focusMm), null);
    if (!applied) return null;
    if (!keep) cancel();
    const where = focus.infinity ? 'infinity' : `${meters(focus.focusMm)} m from the first vertex`;
    app.status(`Focus at ${where}, from a depth of ${depthText(res)} (${r.src.kind}).`, false, 'focus');
    return focus.focusMm;
  }

  keys?.addEventListener?.('keydown', (e) => {
    if (armed && e.key === 'Escape') {
      e.preventDefault();
      cancel();
    }
  });
  app.on?.((kinds) => {
    if (kinds.has('rig') || kinds.has('depth') || kinds.has('plate') || kinds.has('scene')) refresh();
  });

  return {
    button,
    arm,
    cancel,
    toggle,
    refresh,
    hover,
    pick,
    source,
    get armed() {
      return armed;
    },
  };
}
