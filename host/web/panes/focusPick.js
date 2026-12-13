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

// The depth channel a plate's readers find among its channels: `named` when given and present, else the first of `<prefix>.Z`, `Z`, `depth.Z`, and `depth`; null when it has none.
export function plateDepthChannel(channels, layer, named) {
  const names = new Set((channels || []).map(bare));
  if (named) return names.has(named) ? named : null;
  const prefix = layer ? bare(layer) : '';
  return [prefix ? `${prefix}.Z` : 'Z', 'Z', 'depth.Z', 'depth'].find((n) => names.has(n)) || null;
}

// The depth source of a session, or null: {kind, body}, where body is the request of POST /api/depth/sample without u, v, and frame.
// depth is app.depth; plate is the loaded EXR's {path, info, color, position} or null; reading is the Depth layers section's {depthUnit, depthInverse, depthChannel}; camera is the position pass's camera to world matrix or null.
export function depthSourceOf({ depth, plate, reading = {}, camera = null, sceneUnitToMm = 10 }) {
  if (depth?.layers?.length) return { kind: 'layers', body: { kind: 'layers', depth } };
  if (!plate?.path || !plate.info) return null;
  const layer = colorLayer(plate.color) ?? readerLayer(plate.info.channels);
  const channel = plateDepthChannel(plate.info.channels, layer, reading.depthChannel || null);
  if (channel) {
    return {
      kind: 'plate',
      body: { kind: 'plate', path: plate.path, layer, depthChannel: reading.depthChannel || null, depthUnit: reading.depthUnit || 'm', depthInverse: !!reading.depthInverse },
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
