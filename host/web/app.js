// Designer entry point.
// Owns the rig document, the normalized rig derived from it, the emitter list, and view state.
// Panes read from this object and write through edit(), setView(), setEmitters(), and setPlate().

import { defaultRig, normalizeRig, validateRig, withWrittenBy, wallsAreBarrels, AUTO_FOCUS_LAMBDA_NM } from '../../core/rig.js';
import { migrateRig } from '../../core/migrate.js';
import { rigAtFrame, animatedValues, isAnimated } from '../../core/animation.js';
import { defaultScene, normalizeScene, validateScene } from '../../core/scene.js';
import { surfacesFromPbrt, surfacesFromZemaxText, decodeZemaxBytes } from '../../core/prescription.js';
import { enumerateGhosts } from '../../core/ghosts.js';
import { paraxialTrace, plateSensorHeight, frameSensorHeight, rigCameraSensorWidth } from '../../core/sensor.js';
import { wavelengthSamples, conversionMatrix } from '../../core/color.js';

import { createLensView } from './panes/lensView.js';
import { createViewport } from './panes/viewport.js';
import { createRigPanel } from './panes/rigPanel.js';
import { createSourcesPane } from './panes/sourcesPane.js';
import { createQuickbar } from './panes/quickbar.js';
import { createFocusPicker } from './panes/focusPick.js';
import { hostSourceKind, hostRigMode, hostReadsPlate, hostReadsScene } from './panes/hostSources.js';
import { createLibrary, requiredTypes } from './panes/library.js';
import { keepSwitches, firstLook } from './switches.js';
import { FIRST_LOOK } from '../../core/switches.js';
import { splitter, collapsible } from './ui/layout.js';
import { pickFile, downloadText, extension, stem, lensFileAccept } from './io/files.js';
import { onAction, closeWindow, isNative, saveDialog, openDialog, writeFile, setDocumentState, askUnsaved, onCloseRequested } from './io/native.js';
import {
  SCENE_EXTENSION, PRESET_EXTENSION, withFileTable, resolveFiles, splitInputs, mergeHeld, lensPreset, isLensPreset, applyLensPreset, fileStem, baseName,
} from './io/scenefile.js';
import { sidecar } from './io/sidecar.js';
import { transport } from './io/transport.js';
import { h, prefs, icon, ICONS } from './ui/dom.js';
import { createStatus } from './ui/status.js';
import { installExportMenu } from './export/menu.js';
import { installWebNote, webVersionGaps } from './webNote.js';
import { installReport, noteStatus } from './report.js';
import { applyDocs } from './docs/index.js';
import { openDocs, docsOpen } from './docs/view.js';

const UNDO_LIMIT = 200;
const COALESCE_MS = 1000;

const listeners = new Set();
const undoStack = [];
const redoStack = [];
let lastEdit = { key: null, time: 0 };
let notifyQueued = new Set();
let notifyScheduled = false;

// Shows a message in the status bar under the rule of ui/status.js: a message with a step does not replace an error of another step or of a command.
const status = createStatus((message, isError) => {
  const el = document.getElementById('status-msg');
  el.textContent = message;
  el.classList.toggle('error', isError);
  el.title = message;
  noteStatus(message, isError);
});

export const app = {
  // The editable rig document, saved as is.
  doc: null,
  // normalizeRig(doc), the last valid normalization.
  rig: null,
  // enumerateGhosts(rig.lens) with the overrides merged in.
  ghosts: [],
  // paraxialTrace(rig.lens) at the auto focus wavelength, which core/sources.js also uses for its pinhole.
  paraxial: null,
  // Middle spectral sample of render.wavelengths, used by the cross section.
  lambdaNm: 550,
  // Frame data passed to the renderer.
  emitters: [],
  // The loaded plate: {name, kind, width, height, data, display, path}, and for a sequence frame also {frame, sequence}.
  plate: null,
  // The layered plate of the depth of field stage as a scene's inputs.depth (docs/SCENE.md), or null: up to three EXR layers by path, nearest first (panes/sourcesDepth.js).
  depth: null,
  // The error of the native viewport's last depth layers read, or null (setDepthError).
  depthError: null,
  // The loaded frame sequence, or null: {kind: 'browser' or 'exr', name, frames (ascending frame numbers), files (browser: Map frame to File), pattern (exr)}.
  sequence: null,
  // The current frame number of the sequence, one of sequence.frames, or null.
  frame: null,
  // The frame number without a sequence, or null for frame 1 (setFreeFrame).
  freeFrame: null,
  // The sources pane's per frame provider for sequence playback (panes/sourcesSequence.js), and the playback controller the viewport creates (play/controller.js).
  frameProvider: null,
  playback: null,
  // The message from the last failed normalization, or null.
  error: null,
  // Session state that belongs to a scene (core/scene.js) rather than the rig: today, only the manual test emitter list (panes/sourcesManual.js reads and writes emitters.manual[0]).
  // Loading a scene (loadSceneDoc) replaces this; Save Scene writes it out alongside the rig and the current input and frame.
  // Not part of undo, the same as app.view.
  scene: null,
  view: {
    hoverSurface: -1,
    selSurface: -1,
    hoverGhost: null,
    selGhost: null,
    isolate: '',
  },

  on(fn) {
    listeners.add(fn);
    return () => listeners.delete(fn);
  },

  // Applies fn to the document, renormalizes, and notifies panes.
  // Edits sharing a key within COALESCE_MS form one undo step, so a drag is one step.
  // An edit that would take a valid document to one that fails validation (core/rig.js validateRig) is not applied: the document is restored, the status bar names the failing fields, and the result is false, which a control takes as the cue to show the document's value again.
  edit(fn, key = null) {
    const before = JSON.stringify(app.doc);
    const wasValid = schemaErrors(app.doc).length === 0;
    fn(app.doc);
    followPlateWidth(JSON.parse(before), app.doc);
    const errors = wasValid ? schemaErrors(app.doc) : [];
    if (errors.length) {
      app.doc = JSON.parse(before);
      status(`Not applied: ${errors.join('; ')}`, true);
      refusedShown = true;
      notify('rig');
      return false;
    }
    if (refusedShown) {
      refusedShown = false;
      status('');
    }
    const now = performance.now();
    if (key === null || key !== lastEdit.key || now - lastEdit.time > COALESCE_MS) {
      pushUndo(before);
    }
    lastEdit = { key, time: now };
    derive();
    notify('rig');
    return true;
  },

  // Replaces the whole document as one undo step.
  replaceDoc(doc, message) {
    pushUndo();
    lastEdit = { key: null, time: 0 };
    app.doc = doc;
    app.view.selSurface = -1;
    app.view.hoverSurface = -1;
    app.view.selGhost = null;
    app.view.hoverGhost = null;
    app.view.isolate = '';
    derive();
    notify('rig', 'view');
    if (message && !app.error) status(message);
  },

  setView(patch) {
    let changed = false;
    for (const [k, v] of Object.entries(patch)) {
      if (app.view[k] !== v) {
        app.view[k] = v;
        changed = true;
      }
    }
    if (changed) notify('view');
  },

  setEmitters(list) {
    app.emitters = list;
    notify('emitters');
  },

  // Applies fn to app.scene and notifies panes; not an undo step, the same as setView.
  updateScene(fn) {
    fn(app.scene);
    notify('scene');
  },

  // A plate sets the frame: sensor.cols and sensor.rows follow its resolution, and sensor.height follows sensor.width through frameSensorHeight (core/sensor.js).
  // Pixels are square on the sensor for a squeezed plate or no plate, and 1 / squeeze as wide as tall for a desqueezed one (sources.plateSqueeze), so the render lands in the plate's own pixels.
  // Lens loads keep cols and rows (loadLensFromRigText), and a rig opened over a plate takes its cols and rows (keepPlateFrame), so a lens never changes the frame of a loaded plate.
  setPlate(plate) {
    app.plate = plate;
    const w = plate && plate.width;
    const hgt = plate && plate.height;
    const s = app.doc && app.doc.sensor;
    if (Number.isInteger(w) && Number.isInteger(hgt) && w > 0 && hgt > 0 && s) {
      const height = frameHeight(app.doc, w, hgt, true);
      if (s.cols !== w || s.rows !== hgt || Math.abs(s.height - height) > 1e-9 * height) {
        app.edit((d) => {
          d.sensor.cols = w;
          d.sensor.rows = hgt;
          d.sensor.height = height;
        }, 'sensor.cols, sensor.rows (plate)');
      }
    } else if (!plate) {
      syncPlateHeight();
    }
    notify('plate');
  },

  // Sets or clears the depth layers (a scene's inputs.depth); not an undo step.
  setDepth(spec) {
    app.depth = spec || null;
    notify('depth');
  },

  // Sets the error of the native viewport's last depth layers read, null when it read (panes/viewport.js); the depth notes show it.
  setDepthError(message) {
    if ((message || null) === app.depthError) return;
    app.depthError = message || null;
    notify('depthRead');
  },

  // Sets the frame sequence and moves to frame `at`, or to its first frame; null clears it.
  setSequence(sequence, at = null) {
    app.sequence = sequence && sequence.frames.length ? sequence : null;
    app.frame = null;
    if (app.sequence) app.frame = nearestFrame(at ?? app.sequence.frames[0]);
    notify('frame', ...(reanimate() ? ['rig'] : []));
  },

  // Moves to the listed frame nearest to n.
  setFrame(n) {
    if (!app.sequence || typeof n !== 'number' || !Number.isFinite(n)) return;
    const f = nearestFrame(n);
    if (f === app.frame) return;
    app.frame = f;
    notify('frame', ...(reanimate() ? ['rig'] : []));
  },

  // Sets the frame number of a session without a sequence, which the rig's animated values are read at; with a sequence it moves to the listed frame nearest to n.
  setFreeFrame(n) {
    if (typeof n !== 'number' || !Number.isFinite(n)) return;
    if (app.sequence) return app.setFrame(n);
    const f = Math.round(n);
    if (f === app.frameNumber()) return;
    app.freeFrame = f;
    notify('frame', ...(reanimate() ? ['rig'] : []));
  },

  // The number of the current frame: the sequence frame, or 1 without a sequence, as the Render dialog numbers a single frame.
  // The sensor response draws its noise and grain from this number, so the viewport and an export of the same frame match.
  // Without a sequence it is the frame set by setFreeFrame.
  frameNumber() {
    return app.frame ?? app.freeFrame ?? 1;
  },

  // Moves by `delta` listed frames, stopping at the first and last.
  stepFrame(delta) {
    if (!app.sequence) return;
    const frames = app.sequence.frames;
    const i = Math.max(0, Math.min(frames.length - 1, frames.indexOf(app.frame) + delta));
    app.setFrame(frames[i]);
  },

  status,
};

// The frame of the current sequence nearest to n; ties go to the earlier frame.
function nearestFrame(n) {
  let best = app.sequence.frames[0];
  for (const f of app.sequence.frames) if (Math.abs(f - n) < Math.abs(best - n)) best = f;
  return best;
}

// Whether the status bar shows an edit that was not applied, which the next applied edit clears.
let refusedShown = false;

// Validation errors of a rig document at the current schema version, as core/rig.js validateRig reports them; a document migrateRig cannot read is one error.
function schemaErrors(doc) {
  try {
    return validateRig(migrateRig(doc)).errors;
  } catch (err) {
    return [err.message];
  }
}

// The host name this app records in meta.writtenBy of the rigs and scenes it writes (core/rig.js withWrittenBy).
const WRITER = 'lensed-app';

// The end of a status line that lists the warnings of an opened document (core/rig.js validateRig, core/scene.js validateScene): the fields this build does not know and the document's recorded writer; empty without warnings.
function warningNote(warnings) {
  return warnings.length ? `. Warnings: ${warnings.join('; ')}` : '';
}

function notify(...kinds) {
  for (const k of kinds) notifyQueued.add(k);
  if (notifyScheduled) return;
  notifyScheduled = true;
  queueMicrotask(() => {
    notifyScheduled = false;
    const set = notifyQueued;
    notifyQueued = new Set();
    for (const fn of listeners) {
      try {
        fn(set);
      } catch (err) {
        console.error(err);
        status(err.message, true);
      }
    }
  });
}

// Pushes the document, or `snapshot`, its JSON taken before an edit, onto the undo stack.
function pushUndo(snapshot = null) {
  if (!app.doc) return;
  undoStack.push(snapshot ?? JSON.stringify(app.doc));
  if (undoStack.length > UNDO_LIMIT) undoStack.shift();
  redoStack.length = 0;
}

function undo() {
  if (!undoStack.length) return;
  redoStack.push(JSON.stringify(app.doc));
  app.doc = JSON.parse(undoStack.pop());
  lastEdit = { key: null, time: 0 };
  derive();
  notify('rig');
}

function redo() {
  if (!redoStack.length) return;
  undoStack.push(JSON.stringify(app.doc));
  app.doc = JSON.parse(redoStack.pop());
  lastEdit = { key: null, time: 0 };
  derive();
  notify('rig');
}

// The animated values the rig was last derived with, as JSON text.
let animatedKey = '[]';

// Derives the rig again when the document's animated values at the current frame differ from the ones the rig holds; true when it did.
function reanimate() {
  if (!isAnimated(app.doc)) return false;
  let key;
  try {
    key = JSON.stringify(animatedValues(app.doc, app.frameNumber()));
  } catch {
    return false;
  }
  if (key === animatedKey) return false;
  derive();
  return true;
}

// Recomputes everything derived from the document.
// A document that fails to normalize keeps the previous rig and reports the error.
// The rig is the document at the current frame: the animated values of the frame (core/animation.js) are written into a copy before it is normalized.
function derive() {
  try {
    const frame = app.frameNumber();
    const rig = normalizeRig(rigAtFrame(app.doc, frame));
    animatedKey = JSON.stringify(animatedValues(app.doc, frame));
    app.rig = rig;
    app.error = null;
  } catch (err) {
    app.error = err.message;
    status(err.message, true);
    return;
  }
  const rig = app.rig;
  const lambdas = wavelengthSamples(Math.max(1, rig.render.wavelengths | 0));
  app.lambdaNm = lambdas[Math.floor((lambdas.length - 1) / 2)];
  try {
    app.paraxial = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  } catch (err) {
    app.paraxial = null;
    status('Paraxial trace failed: ' + err.message, true);
  }
  const overrides = rig.ghosts.overrides || {};
  let list = [];
  try {
    list = rig.ghosts.maxReflections >= 2 ? enumerateGhosts(rig.lens, rig.ghosts.maxReflections) : [];
  } catch (err) {
    status('Ghost enumeration failed: ' + err.message, true);
  }
  app.ghosts = list.map((g) => {
    const o = overrides[g.id] || {};
    return {
      ...g,
      enabled: o.enabled !== false,
      gain: typeof o.gain === 'number' ? o.gain : 1,
      tint: Array.isArray(o.tint) ? o.tint : [1, 1, 1],
    };
  });
  if (app.view.selGhost && !app.ghosts.some((g) => g.id === app.view.selGhost)) app.view.selGhost = null;
  if (app.view.isolate && !app.view.isolate.startsWith('__') && !app.ghosts.some((g) => g.id === app.view.isolate)) app.view.isolate = '';
  const n = rig.lens.surfaces.length;
  if (app.view.selSurface >= n) app.view.selSurface = n - 1;
  updateChrome();
}

// Sensor height for a document's frame of cols by rows pixels (frameSensorHeight in core/sensor.js): the lens's nominal squeeze applies when a plate is loaded and sources.plateSqueeze is "desqueezed".
// A document that does not normalize gets square pixels.
function frameHeight(doc, cols, rows, hasPlate) {
  try {
    return frameSensorHeight(normalizeRig(doc), cols, rows, hasPlate);
  } catch {
    return plateSensorHeight(doc.sensor.width, cols, rows, 1, false);
  }
}

// Sets sensor.height from the current frame, plate, lens, and sources.plateSqueeze, as setPlate does; the sources pane calls it as app.syncPlateHeight after a plateSqueeze edit.
function syncPlateHeight() {
  const d = app.doc;
  if (!d) return;
  const height = frameHeight(d, d.sensor.cols, d.sensor.rows, !!app.plate);
  if (Math.abs(d.sensor.height - height) > 1e-9 * height) app.edit((doc) => { doc.sensor.height = height; }, 'sensor.height (plate squeeze)');
}
app.syncPlateHeight = syncPlateHeight;

// Sets sensor.height from the frame when an edit changes sensor.width under a loaded plate and leaves the height as it was.
function followPlateWidth(prev, doc) {
  const a = prev && prev.sensor;
  const b = doc && doc.sensor;
  if (!app.plate || !a || !b || a.width === b.width || a.height !== b.height) return;
  if (!(b.width > 0)) return;
  b.height = frameHeight(doc, b.cols, b.rows, true);
}

// Builds an editable document from any rig input.
// Normalization fills every field, then derived fields are removed so the saved file stays minimal and "auto" stays "auto".
export function docFromRig(input) {
  const rig = normalizeRig(input);
  const doc = JSON.parse(JSON.stringify(rig));
  for (const s of doc.lens.surfaces) delete s.vertexZ;
  // The scale an iris mechanism gives the stop is written by normalization from iris.fNumber (docs/schema/iris.md), so the document leaves it out.
  delete doc.lens.irisScale;
  // Walls the barrel stands for stay the barrel's: a document that kept them as its own list would go on drawing them after the barrel is switched off (core/rig.js normalizeRig).
  if (rig.lens.wallsFromBarrel || input?.lens?.wallsFromBarrel) delete doc.lens.walls;
  // A wall list that is a copy of the barrel's walls, written out by an earlier version, goes back to the barrel too (wallsAreBarrels).
  else if (wallsAreBarrels(doc)) delete doc.lens.walls;
  const z = input?.sensor?.z;
  if (z === undefined || z === 'auto') doc.sensor.z = 'auto';
  return doc;
}

function updateChrome() {
  const rig = app.rig;
  const name = app.doc?.name || 'untitled';
  document.getElementById('rig-name').textContent = name;
  refreshDocState();
  const n = rig.lens.surfaces.length;
  const frameText = app.sequence ? `  frame ${app.frame}` : '';
  document.getElementById('status-lens').textContent =
    `${n} surfaces  ${app.ghosts.length} ghosts  ${app.emitters.length} emitters${frameText}`;
  document.getElementById('cmd-undo').disabled = !undoStack.length;
  document.getElementById('cmd-redo').disabled = !redoStack.length;
}

// Loading.

// Opens a rig file over the whole rig, a scene through openSceneFile, or a lens preset through loadLensPreset; `file` names the file in meta.file (a path, or the name when the page has no path).
function loadRigText(name, text, file = null) {
  let json;
  try {
    json = JSON.parse(text);
  } catch (err) {
    status(`${name}: not valid JSON (${err.message})`, true);
    return;
  }
  if (json?.kind === 'scene') {
    openSceneText(name, json);
    return;
  }
  if (isLensPreset(json)) {
    loadLensPreset(name, json, file);
    return;
  }
  // A rig that records its writer (meta.writtenBy) opens as written; any other rig is a lens file and keeps the current section switches.
  const lensFile = !json?.meta?.writtenBy;
  try {
    const doc = docFromRig(json);
    if (!json.name) doc.name = stem(name);
    doc.meta = { ...(doc.meta || {}), file: file || name };
    if (lensFile) keepSwitches(doc, app.doc);
    presetFile = null;
    keepPlateFrame(doc);
    app.replaceDoc(doc, `Opened rig ${name}${warningNote(validateRig(doc).warnings)}`);
  } catch (err) {
    const needs = requiredTypes(json?.meta);
    if (!needs.length || !json?.lens) {
      status(`${name}: ${err.message}`, true);
      return;
    }
    // A rig that needs unsupported surface types opens in the editor as written, and the views keep the last rig that normalized.
    const doc = unrenderedDoc(json, name);
    if (lensFile) keepSwitches(doc, app.doc);
    app.replaceDoc(doc);
    status(`${name} needs ${needs.join(', ')} surfaces, which do not render yet. It is open in the rig panel; the lens view and viewport still show the previous rig. (${err.message})`, true);
  }
}

// A loaded plate sets the frame, so a rig opened over it takes the plate's cols and rows, and the sensor height follows them as in setPlate.
function keepPlateFrame(doc) {
  const w = app.plate?.width;
  const hgt = app.plate?.height;
  if (!Number.isInteger(w) || !Number.isInteger(hgt) || w <= 0 || hgt <= 0) return;
  doc.sensor.cols = w;
  doc.sensor.rows = hgt;
  doc.sensor.height = frameHeight(doc, w, hgt, true);
}

// Loads the lens of a library rig into the current document: name, meta, lens, iris, and the sensor format and focus come from the file.
// Everything else stays as the user set it: exposure, wavelengths, ghost grid and culling, the barrel and the hood, every section switch (switches.js), starburst, glare, bloom, halation, sources, and the displayed cols and rows.
// The sensor width comes from the file and the height follows the current cols and rows, so pixels stay square and the frame keeps its resolution.
// File > Open replaces the whole rig through loadRigText, which keeps the section switches when the file is a lens file.
// `file` names the lens file in meta.file: its path from the repository root for a library lens, or the path or name of an opened file.
function loadLensFromRigText(name, text, file = null) {
  let json;
  try {
    json = JSON.parse(text);
  } catch (err) {
    status(`${name}: not valid JSON (${err.message})`, true);
    return;
  }
  if (!json?.lens) {
    loadRigText(name, text, file);
    return;
  }
  presetFile = null;
  const doc = JSON.parse(JSON.stringify(app.doc));
  doc.name = json.name || stem(name);
  doc.lens = structuredClone(json.lens);
  // The barrel and the hood stay as the user set them, as the starburst does; a document that sets neither takes the file's.
  for (const key of ['barrel', 'hood']) {
    if (app.doc.lens?.[key]) doc.lens[key] = structuredClone(app.doc.lens[key]);
  }
  if (json.iris) doc.iris = structuredClone(json.iris);
  delete doc.meta;
  if (json.meta) doc.meta = structuredClone(json.meta);
  doc.meta = { ...(doc.meta || {}), file: file || name };
  const fileSensor = json.sensor || {};
  if (Number.isFinite(fileSensor.width) && fileSensor.width > 0) {
    doc.sensor.width = fileSensor.width;
    doc.sensor.height = frameHeight(doc, doc.sensor.cols, doc.sensor.rows, !!app.plate);
  }
  doc.sensor.z = fileSensor.z !== undefined ? fileSensor.z : 'auto';
  // A 3D camera in use sizes the sensor for the new lens, as choosing the lens fit does (app.cameraSensor in the sources pane).
  try {
    const sensor = app.cameraSensor?.(normalizeRig(doc));
    if (sensor?.width > 0) {
      doc.sensor.width = sensor.width;
      doc.sensor.height = sensor.height > 0 ? sensor.height : frameHeight(doc, doc.sensor.cols, doc.sensor.rows, !!app.plate);
    }
  } catch {
    // A lens that does not normalize keeps the file's sensor; the error shows below.
  }
  if (doc.ghosts) doc.ghosts.overrides = {};
  keepSwitches(doc, app.doc);
  try {
    const loaded = docFromRig(doc);
    app.replaceDoc(loaded, `Loaded lens ${doc.name}${warningNote(validateRig(loaded).warnings)}`);
  } catch (err) {
    const needs = requiredTypes(json?.meta);
    if (!needs.length) {
      status(`${name}: ${err.message}`, true);
      return;
    }
    app.replaceDoc(unrenderedDoc(doc, name));
    status(`${name} needs ${needs.join(', ')} surfaces, which do not render yet. It is open in the rig panel; the lens view and viewport still show the previous rig. (${err.message})`, true);
  }
}

// Fills the top level groups a rig omits from the defaults, without normalizing its surfaces.
function unrenderedDoc(json, name) {
  const doc = structuredClone(json);
  for (const [key, value] of Object.entries(defaultRig())) {
    if (key === 'lens') continue;
    const isObj = (x) => x && typeof x === 'object' && !Array.isArray(x);
    if (doc[key] === undefined) doc[key] = structuredClone(value);
    else if (isObj(value) && isObj(doc[key])) doc[key] = { ...structuredClone(value), ...doc[key] };
  }
  if (!doc.name) doc.name = stem(name);
  return doc;
}

// meta replaces the previous rig's meta, which describes a different lens.
// parse turns the text into rig surfaces: the pbrt reader, or the Zemax reader for a .zmx file.
// `file` names the prescription file in meta.file, as for loadLensFromRigText.
function loadPrescriptionText(name, text, meta = null, parse = surfacesFromPbrt, file = null) {
  let surfaces;
  try {
    surfaces = parse(text);
  } catch (err) {
    status(`${name}: ${err.message}`, true);
    return;
  }
  presetFile = null;
  const doc = JSON.parse(JSON.stringify(app.doc));
  doc.lens.surfaces = surfaces;
  doc.name = stem(name);
  doc.sensor.z = 'auto';
  doc.ghosts.overrides = {};
  delete doc.meta;
  if (meta) doc.meta = structuredClone(meta);
  doc.meta = { ...(doc.meta || {}), file: file || name };
  try {
    app.replaceDoc(docFromRig(doc), `Loaded prescription ${name}: ${surfaces.length} surfaces`);
  } catch (err) {
    status(`${name}: ${err.message}`, true);
  }
}

// Marks that the one time import below has run.
const TEST_EMITTER_IMPORTED_KEY = 'scene.testEmitterImported';

// Builds the starting scene state (app.scene): core/scene.js defaults, with a localStorage test emitter (host/web/panes/sourcesPane.js, key "sources.test") imported into emitters.manual[0] once.
// After the import the scene keeps whatever the user has saved or changed.
function initScene() {
  const scene = defaultScene();
  if (!prefs.get(TEST_EMITTER_IMPORTED_KEY, false)) {
    const legacy = prefs.get('sources.test', null);
    if (legacy) {
      const base = scene.emitters.manual[0];
      scene.emitters.manual[0] = {
        on: legacy.on !== false,
        xDeg: typeof legacy.xDeg === 'number' ? legacy.xDeg : base.xDeg,
        yDeg: typeof legacy.yDeg === 'number' ? legacy.yDeg : base.yDeg,
        intensity: typeof legacy.intensity === 'number' ? legacy.intensity : base.intensity,
        sizeDeg: typeof legacy.sizeDeg === 'number' ? legacy.sizeDeg : base.sizeDeg,
      };
    }
    prefs.set(TEST_EMITTER_IMPORTED_KEY, true);
  }
  return scene;
}

// Runs fn, which opens the inputs a scene names, with app.openingScene set, so the plate's first look fit (panes/sourcesDepth.js) leaves the scene's rig as it is.
async function openingScene(fn) {
  app.openingScene = true;
  try {
    return await fn();
  } finally {
    app.openingScene = false;
  }
}

// The status line note for a rig whose lens comes from a lens pack (meta.pack) that is not installed on this machine, or an empty string; the scene still opens from its inline rig.
async function missingPackNote(rig) {
  const pack = rig?.meta?.pack;
  if (!pack || typeof pack.id !== 'string' || !sidecar.server) return '';
  try {
    const { packs } = await sidecar.packs();
    if (packs.some((p) => p.id === pack.id && !p.shadowed && !p.error)) return '';
  } catch {
    return '';
  }
  return `. Lens from ${[pack.name || pack.id, pack.version].filter(Boolean).join(' ')}, which is not installed.`;
}

// Loads a scene document (core/scene.js): the rig, the manual emitter list, the loaded input (when it is a sidecar backed EXR plate or sequence sourcesPane can reopen by path), the USD stage the rig names, the frame, the viewer settings, and the Render dialog's settings.
// view.layers is written to the layers panel's own localStorage key (host/web/panes/layers.js) and taken up at once (app.reloadViewLayers).
// A rig given as {path} is not resolved (core/scene.js never reads files); open that rig file directly instead.
// held is the part of the inputs whose files are missing, kept for the next save, and missing the report of those files (openSceneFile); fileRig makes the document from the rig as the file holds it.
async function loadSceneDoc(name, json, { held = null, missing = [], fileRig = false } = {}) {
  let scene;
  try {
    scene = normalizeScene(json);
  } catch (err) {
    status(`${name}: ${err.message}`, true);
    return false;
  }
  if (scene.rig && typeof scene.rig.path === 'string') {
    status(`${name}: this scene points at the rig ${scene.rig.path}; open that file directly to load it.`, true);
    return false;
  }
  heldInputs = held;
  setMissing(missing);
  presetFile = null;
  // With fileRig the document is made from the rig as a scene file holds it, so its "auto" values (sensor.z) stay "auto".
  // The warnings are those of the normalized scene, so a field an older rig carried and migration removed is not one.
  const rig = fileRig && json.rig && typeof json.rig === 'object' ? json.rig : scene.rig;
  const packNote = await missingPackNote(rig);
  app.replaceDoc(docFromRig(rig), `Opened scene ${name}${warningNote(validateScene(JSON.parse(JSON.stringify(scene))).warnings)}${packNote}`);
  app.updateScene((s) => { s.emitters = structuredClone(scene.emitters); });
  if (scene.view.layers !== null) {
    prefs.set('layers', scene.view.layers);
    app.reloadViewLayers?.();
  }
  if (scene.view.display !== undefined || scene.view.desqueeze !== undefined) app.viewportView?.set(scene.view);
  if (scene.output) app.renderSettings?.set(scene.output);
  const usdMissing = missing.some((m) => m.field === '/rig/sources/usd/path');
  await openingScene(() => sourcesPane?.openSceneInputs(scene.inputs, { usd: !usdMissing }));
  if (scene.frame !== null) app.setFreeFrame(scene.frame);
  return true;
}

// The current rig, manual emitters, loaded input (when sourcesPane can name it by path), frame, and view state as a scene document (core/scene.js).
// With `file` it is the document a scene file holds: the inputs held back from an opened scene whose files are missing, the frame number without a sequence, the viewer's display and desqueeze settings, and the Render dialog's settings (output).
function sceneDocument({ file = false } = {}) {
  const inputs = sourcesPane?.sceneInputs() ?? null;
  const doc = {
    ...defaultScene(),
    name: app.doc.name || '',
    rig: JSON.parse(JSON.stringify(app.doc)),
    inputs: file ? mergeHeld(inputs, heldInputs) : inputs,
    emitters: structuredClone(app.scene.emitters),
    frame: file ? app.frame ?? app.freeFrame : app.frame,
    view: { exposure: app.doc.render.exposure, layers: app.layers?.sceneState() ?? prefs.get('layers', null), ...(file ? app.viewportView?.get() : null) },
  };
  if (file) {
    const output = app.renderSettings?.get();
    if (output) doc.output = output;
  }
  const scene = normalizeScene(doc);
  // A scene file keeps the rig document as the session holds it, so "auto" values (sensor.z) stay "auto" when it opens again; normalizeScene has checked it.
  if (file) scene.rig = JSON.parse(JSON.stringify(app.doc));
  return scene;
}

let sourcesPane = null;

// Scene files and lens presets (docs/SCENE.md, Scene files and Lens presets; docs/APP.md, Scene files).
// The desktop app reads and writes them through the shell's dialogs and commands (io/native.js); a browser opens them with a file input and saves them as downloads.

// The open scene file: its path (null for a scene that is untitled, or that a browser opened without one), its file name, and the state key it was opened or saved at (stateKey), null until the session has started.
const docFile = { path: null, name: null, savedKey: null };
// The lens preset file the lens was opened from or saved to, {path, name}, which Save Lens writes again; loading another lens clears it.
let presetFile = null;
// The inputs of an opened scene whose files are missing ({plate or sequence, depth}, splitInputs), written back by a save until the session has its own.
let heldInputs = null;
// The missing files of the opened scene, [{field, kind, path, relative, name}], listed in the missing files bar until located or dismissed.
let missingFiles = [];
// Whether a file command (Open, Save, a dialog) is running; another command waits for it to end.
let busy = false;
// Set once the user has agreed to close, so the page's unload check stays quiet.
let closing = false;

// The state a scene file saves, as JSON text: the rig, the manual emitters, the inputs, the layer state, and the viewer settings.
// The frame and the Render dialog's settings are saved but are not unsaved changes.
function stateKey() {
  try {
    return JSON.stringify([app.doc, app.scene?.emitters ?? null, mergeHeld(sourcesPane?.sceneInputs() ?? null, heldInputs), prefs.get('layers', null), app.viewportView?.get() ?? null]);
  } catch {
    return null;
  }
}

// True when the session differs from the scene file as it was opened or last saved.
function isDirty() {
  return docFile.savedKey !== null && stateKey() !== docFile.savedKey;
}

// Records the current state as the saved one.
function markSaved() {
  docFile.savedKey = stateKey();
  refreshDocState();
}

// The title, the top bar's file name, and the shell's unsaved changes flag, sent to the shell only when they change.
let shownState = '';
function refreshDocState() {
  const dirty = isDirty();
  const fileLabel = docFile.name || 'untitled';
  const title = `${app.link ? `${app.link.node || 'link'} - ` : ''}${fileLabel}${dirty ? ' *' : ''} - ${app.doc?.name || 'untitled'} - Lensed`;
  document.title = title;
  const el = document.getElementById('doc-name');
  if (el) {
    el.textContent = `${fileLabel}${dirty ? ' *' : ''}`;
    el.title = dirty ? `${docFile.path || fileLabel}, with unsaved changes` : docFile.path || fileLabel;
    el.classList.toggle('dirty', dirty);
  }
  const key = `${title}\n${dirty}`;
  if (key === shownState) return;
  shownState = key;
  // A host link window closes through Accept or Cancel, so the shell does not ask about its changes.
  setDocumentState(title, dirty && !app.link);
}

// Checks for unsaved changes once per task, after a change the notices do not carry (a layer row, a viewer setting).
let docCheckQueued = false;
function documentChanged() {
  if (docCheckQueued) return;
  docCheckQueued = true;
  queueMicrotask(() => {
    docCheckQueued = false;
    refreshDocState();
  });
}
app.documentChanged = documentChanged;

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

// Asks before unsaved changes are lost: true to go on (after a save, or discarding), false to stop.
async function confirmDiscard() {
  if (!isDirty()) return true;
  const name = docFile.name || 'untitled';
  if (isNative()) {
    const answer = await askUnsaved(name);
    if (answer === 'save') return saveSceneFile(false);
    return answer === 'discard';
  }
  return window.confirm(`Discard the unsaved changes to ${name}?`);
}

// Runs a file command once at a time; the same command asked again within REPEAT_MS (a shortcut that the menu and the page both see) runs once.
const REPEAT_MS = 400;
const lastRun = new Map();
function fileCommand(name, fn) {
  return async () => {
    const now = performance.now();
    if (busy || now - (lastRun.get(name) ?? -Infinity) < REPEAT_MS) return;
    lastRun.set(name, now);
    busy = true;
    try {
      await fn();
    } catch (err) {
      status(err.message, true);
    } finally {
      busy = false;
    }
  };
}

// Which of `paths` exist (POST /api/files/exist); a frame pattern exists when a frame of it does.
// Without an answer every path counts as present, and opening a file reports what is not there.
async function filesExist(paths) {
  const res = await transport.request('/api/files/exist', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ paths }),
  });
  const json = await res.json();
  if (!res.ok || !Array.isArray(json.exists)) throw new Error(json.error || `HTTP ${res.status}`);
  return json.exists;
}

// The file name a new scene file is offered under.
function defaultSceneName() {
  return fileStem(app.doc.name, 'scene') + SCENE_EXTENSION;
}

// The rig a session starts from and New gives: the start lens read by readStartLens, else the default rig, with its own section switches and the first look's rows switched on (switches.js firstLook).
function startDoc(rig = null) {
  if (rig) {
    try {
      return firstLook(docFromRig(rig));
    } catch {
      // A start lens that does not load leaves the default rig.
    }
  }
  return firstLook(docFromRig(defaultRig()));
}

// The library lens of the first look (core/switches.js FIRST_LOOK.lens) as a rig document naming its file in meta.file, or null when it cannot be read.
async function readStartLens() {
  const path = `lenses/${FIRST_LOOK.lens}`;
  try {
    const rig = JSON.parse(await sidecar.lensText({ path }));
    if (!rig?.lens) return null;
    rig.meta = { ...(rig.meta || {}), file: path };
    return rig;
  } catch {
    return null;
  }
}

// Clears the session for a new scene: the start rig (startDoc), the default scene's sources (core/scene.js defaultScene), no input, and no file.
async function newScene() {
  if (!(await confirmDiscard())) return;
  presetFile = null;
  heldInputs = null;
  setMissing([]);
  sourcesPane?.clearInputs();
  app.replaceDoc(startDoc(await readStartLens()), 'New scene');
  app.updateScene((s) => { s.emitters = structuredClone(defaultScene().emitters); });
  app.setFreeFrame(1);
  docFile.path = null;
  docFile.name = null;
  await settle();
  markSaved();
}

// Opens a scene document read from a file: asks about unsaved changes, finds its footage from the file table (the path from the scene file's folder first, then the absolute path), opens what is there, and lists what is not.
// path is the scene file's path, or null when the page has none (a browser's file input); name is its file name.
async function openSceneFile(name, path, json) {
  try {
    normalizeScene(json);
  } catch (err) {
    status(`${name}: ${err.message}`, true);
    return false;
  }
  if (!(await confirmDiscard())) return false;
  let resolved;
  try {
    resolved = await resolveFiles(json, path, filesExist);
  } catch {
    const plain = { ...json };
    delete plain.files;
    resolved = { scene: plain, found: [], missing: [] };
  }
  const { open, held } = splitInputs(resolved.scene.inputs ?? null, resolved.missing);
  // The footage of the session goes; the scene's own opens in its place.
  sourcesPane?.clearInputs();
  if (!(await loadSceneDoc(name, { ...resolved.scene, inputs: open }, { held, missing: resolved.missing, fileRig: true }))) return false;
  docFile.path = path;
  docFile.name = name;
  await settle();
  markSaved();
  const moved = resolved.found.filter((f) => f.from === 'relative').length;
  const parts = [`Opened scene ${name}`];
  if (moved) parts.push(`${moved} file${moved === 1 ? '' : 's'} found beside the scene`);
  if (resolved.missing.length) parts.push(`missing: ${resolved.missing.map((m) => m.name).join(', ')}`);
  status(parts.join('; ') + (await missingPackNote(resolved.scene.rig)), resolved.missing.length > 0);
  return true;
}

// Opens a scene file read in the page once the file command or open before it has ended, as one file command, so an open that ends later does not replace the newer scene's file or footage.
let dropQueue = Promise.resolve();
function openSceneText(name, json) {
  dropQueue = dropQueue.then(async () => {
    while (busy) await new Promise((resolve) => setTimeout(resolve, 20));
    busy = true;
    try {
      await openSceneFile(name, null, json);
    } catch (err) {
      status(err.message, true);
    } finally {
      busy = false;
    }
  });
  return dropQueue;
}

// Saves the scene file: to its own path, or, for an untitled scene or Save As, to a path the user chooses.
// A browser saves it as a download.
// Resolves to true once it is written.
async function saveSceneFile(asNew) {
  let scene;
  try {
    scene = sceneDocument({ file: true });
  } catch (err) {
    status(`Not saved: ${err.message}`, true);
    return false;
  }
  if (!isNative()) {
    const name = docFile.name || defaultSceneName();
    downloadText(name, JSON.stringify(withWrittenBy(withFileTable(scene, null), WRITER), null, 2) + '\n');
    docFile.name = name;
    markSaved();
    status(`Saved ${name} as a download`);
    return true;
  }
  let path = asNew ? null : docFile.path;
  if (!path) {
    path = await saveDialog('scene', docFile.path || defaultSceneName());
    if (!path) {
      status('Not saved');
      return false;
    }
  }
  try {
    await writeFile(path, JSON.stringify(withWrittenBy(withFileTable(scene, path), WRITER), null, 2) + '\n');
  } catch (err) {
    status(`Not saved: ${err.message}`, true);
    return false;
  }
  docFile.path = path;
  docFile.name = baseName(path);
  markSaved();
  status(`Saved ${path}`);
  return true;
}

// Saves the lens as a lens preset (lensPreset): to the preset file it came from, or, for a lens from elsewhere or Save Lens As, to a path the user chooses.
async function saveLensPreset(asNew) {
  const preset = lensPreset(app.doc);
  if (preset.meta) delete preset.meta.file;
  if (preset.meta && !Object.keys(preset.meta).length) delete preset.meta;
  const suggested = fileStem(app.doc.name, 'lens') + PRESET_EXTENSION;
  if (!isNative()) {
    const name = presetFile?.name || suggested;
    downloadText(name, JSON.stringify(withWrittenBy(preset, WRITER), null, 2) + '\n');
    presetFile = { path: null, name };
    status(`Saved lens preset ${name} as a download`);
    return true;
  }
  let path = asNew ? null : presetFile?.path;
  if (!path) {
    path = await saveDialog('preset', presetFile?.path || suggested);
    if (!path) {
      status('Not saved');
      return false;
    }
  }
  try {
    await writeFile(path, JSON.stringify(withWrittenBy(preset, WRITER), null, 2) + '\n');
  } catch (err) {
    status(`Not saved: ${err.message}`, true);
    return false;
  }
  presetFile = { path, name: baseName(path) };
  status(`Saved lens preset ${path}`);
  return true;
}

// Puts the lens of a preset file into the scene (applyLensPreset); the sources, footage, sensor, every other section, and every section switch (switches.js) stay.
function loadLensPreset(name, json, path) {
  let migrated;
  try {
    migrated = migrateRig(json);
  } catch (err) {
    status(`${name}: ${err.message}`, true);
    return;
  }
  let doc;
  try {
    doc = docFromRig(keepSwitches(applyLensPreset(app.doc, migrated, path || name), app.doc));
  } catch (err) {
    status(`${name}: ${err.message}`, true);
    return;
  }
  app.replaceDoc(doc, `Loaded lens preset ${name}${warningNote(validateRig(doc).warnings)}`);
  presetFile = { path, name };
}

// A file the user chose to open, read: {name, path, text, bytes}; path is null and bytes is set in a browser.
async function chooseFile(kind) {
  if (isNative()) {
    const chosen = await openDialog(kind);
    if (!chosen) return null;
    return { name: chosen.name || baseName(chosen.path), path: chosen.path, text: chosen.text ?? null, bytes: Array.isArray(chosen.bytes) ? new Uint8Array(chosen.bytes).buffer : null };
  }
  const file = await pickFile(lensFileAccept());
  if (!file) return null;
  return { name: file.name, path: null, text: extension(file.name) === 'zmx' ? null : await file.text(), bytes: extension(file.name) === 'zmx' ? await file.arrayBuffer() : null };
}

// Open: a scene opens as the session (openSceneFile); a rig replaces the rig, and a prescription the lens, in the open scene.
async function openCommand() {
  const f = await chooseFile('scene');
  if (!f) return;
  const ext = extension(f.name);
  const file = f.path || f.name;
  if (ext === 'json') {
    let json;
    try {
      json = JSON.parse(f.text);
    } catch (err) {
      status(`${f.name}: not valid JSON (${err.message})`, true);
      return;
    }
    if (json?.kind === 'scene') await openSceneFile(f.name, f.path, json);
    else if (isLensPreset(json)) loadLensPreset(f.name, json, f.path);
    else loadRigText(f.name, f.text, file);
  } else if (ext === 'zmx') loadPrescriptionText(f.name, decodeZemaxBytes(f.bytes), null, surfacesFromZemaxText, file);
  else loadPrescriptionText(f.name, f.text, null, surfacesFromPbrt, file);
}

// Open Lens: a lens preset, a rig file (its lens, as the library loads one), or a prescription replaces the lens of the open scene.
async function openLensCommand() {
  const f = await chooseFile('preset');
  if (!f) return;
  const ext = extension(f.name);
  const file = f.path || f.name;
  if (ext === 'json') {
    let json;
    try {
      json = JSON.parse(f.text);
    } catch (err) {
      status(`${f.name}: not valid JSON (${err.message})`, true);
      return;
    }
    if (json?.kind === 'scene') status(`${f.name} is a scene; Open opens it`, true);
    else if (isLensPreset(json)) loadLensPreset(f.name, json, f.path);
    else loadLensFromRigText(f.name, f.text, file);
  } else if (ext === 'zmx') loadPrescriptionText(f.name, decodeZemaxBytes(f.bytes), null, surfacesFromZemaxText, file);
  else loadPrescriptionText(f.name, f.text, null, surfacesFromPbrt, file);
}

// The missing files bar: one row per missing file of the opened scene, with Locate, and a button that hides the bar.
function setMissing(list) {
  missingFiles = list.slice();
  const bar = document.getElementById('missing-files');
  if (!bar) return;
  bar.replaceChildren();
  bar.classList.toggle('hidden', !missingFiles.length);
  if (!missingFiles.length) return;
  bar.append(h('span', { class: 'missing-head' }, 'Missing files'));
  for (const m of missingFiles) {
    const locate = h('button', { class: 'btn flat', type: 'button', doc: 'top.locate' }, 'Locate');
    locate.addEventListener('click', fileCommand(`locate ${m.field}`, () => locateMissing(m)));
    bar.append(h('span', { class: 'missing-file', title: m.relative ? `${m.path} (beside the scene: ${m.relative})` : m.path }, `${m.kind} ${m.name}`), locate);
  }
  const dismiss = h('button', { class: 'btn flat', type: 'button', doc: 'top.missingDismiss' }, 'Dismiss');
  dismiss.addEventListener('click', () => setMissing([]));
  bar.append(h('span', { class: 'grow' }), dismiss);
}

// Asks for the moved file of a missing entry and opens it in its place: the plate or sequence, a depth layer (the layers open once none is missing), or the USD stage.
async function locateMissing(m) {
  const kind = m.kind === 'USD stage' ? 'usd' : m.kind === 'depth layer' ? 'exr' : 'source';
  const path = await sidecar.browse(kind);
  if (!path) {
    status('No file chosen');
    return;
  }
  const rest = missingFiles.filter((x) => x !== m);
  if (m.kind === 'plate' || m.kind === 'sequence') {
    const part = heldInputs?.plate || heldInputs?.sequence || {};
    const { pattern: _pattern, first: _first, last: _last, ...reading } = part;
    if (heldInputs) {
      delete heldInputs.plate;
      delete heldInputs.sequence;
    }
    setMissing(rest);
    await openingScene(() => sourcesPane?.openSceneInputs({ plate: { ...reading, path } }, { depth: false, usd: false }));
  } else if (m.kind === 'depth layer' && heldInputs?.depth) {
    const index = Number(m.field.split('/').pop());
    heldInputs.depth.layers[index] = { ...heldInputs.depth.layers[index], path };
    setMissing(rest);
    if (!rest.some((x) => x.kind === 'depth layer')) {
      app.setDepth(heldInputs.depth);
      delete heldInputs.depth;
    }
  } else if (m.kind === 'USD stage') {
    app.edit((d) => { d.sources.usd.path = path; }, 'sources.usd.path');
    setMissing(rest);
    await sourcesPane?.openUsdPath(path);
  }
  if (heldInputs && !heldInputs.plate && !heldInputs.sequence && !heldInputs.depth) heldInputs = null;
  documentChanged();
}

// Rigs and prescriptions load one by one; plates and stages go to the sources pane together, so numbered frames form a sequence.
async function openFiles(files) {
  const plates = [];
  for (const file of files) {
    const ext = extension(file.name);
    if (ext === 'json') loadRigText(file.name, await file.text());
    else if (ext === 'txt' || ext === 'dat' || ext === 'lens') loadPrescriptionText(file.name, await file.text());
    else if (ext === 'zmx') loadPrescriptionText(file.name, decodeZemaxBytes(await file.arrayBuffer()), null, surfacesFromZemaxText);
    else if (ext === 'zip' && library) await library.installPack(file);
    else if (sourcesPane?.accepts(ext)) plates.push(file);
    else status(`${file.name}: unsupported file type`, true);
  }
  if (plates.length) await sourcesPane.openFiles(plates);
}

let library = null;

// Loads a library entry through the same paths as an opened file; meta.file names a pack or user lens by its reference (docs/PACKS.md).
async function openLibraryEntry(entry) {
  try {
    const text = await sidecar.lensText(entry);
    if (entry.kind === 'rig' || extension(entry.name) === 'json') loadLensFromRigText(entry.name, text, entry.ref || entry.path);
    else loadPrescriptionText(entry.name, text, entry.meta, surfacesFromPbrt, entry.path);
  } catch (err) {
    status(err.message, true);
  }
}

async function initLensLibrary() {
  const ind = document.getElementById('ind-sidecar');
  const probe = await sidecar.probe();
  const on = !!probe?.sidecar;
  ind.classList.toggle('on', on);
  ind.classList.toggle('off', !on);
  ind.title = on ? (transport.kind === 'native' ? 'The app answers its API. Python starts with the first USD stage, video file, or OpenColorIO color space.' : 'Sidecar API is running') : sidecar.staticLibrary
    ? 'This copy of the app runs without serve.py. EXR and USD are unavailable.'
    : probe
    ? `serve.py is running but the sidecar did not import: ${sidecar.healthError || 'unknown error'}. EXR and USD are unavailable.`
    : 'serve.py API is not reachable. EXR and USD are unavailable, and lenses/ cannot be listed.';
  sourcesPane?.setSidecar(on);
  installWebNote(document.getElementById('web-note'), webVersionGaps({ native: transport.kind === 'native', server: sidecar.server, sidecar: on }));
  if (!probe) {
    library?.setOffline('serve.py is not reachable, so lenses/ cannot be listed.');
    return;
  }
  await library?.load();
}

function boot() {
  app.doc = startDoc();
  app.scene = initScene();
  derive();
  // The focus picker, whose buttons the quick panel and the rig panel place beside their focus distance controls and whose clicks the viewport delivers.
  app.focusPicker = createFocusPicker(app);

  const createPane = (id, factory) => {
    try {
      return factory(document.getElementById(id), app);
    } catch (err) {
      console.error(err);
      document.getElementById(id).textContent = `Pane failed to start: ${err.message}`;
      return null;
    }
  };
  const lensView = createPane('pane-lens', createLensView);
  const viewport = createPane('pane-viewport', createViewport);
  createPane('pane-rig', createRigPanel);
  sourcesPane = createPane('pane-sources', (root, a) => createSourcesPane(root, a, document.getElementById('pane-map')));
  // The quick panel docks in the left column under the sources pane's sections, and floats over the viewport while that column is collapsed.
  if (sourcesPane && app.layers) {
    try {
      app.quickbar = createQuickbar(sourcesPane.quickDock, viewport?.stage, app, app.layers);
    } catch (err) {
      console.error(err);
    }
  }
  library = createLibrary(document.getElementById('lens-library'), app, { open: openLibraryEntry, status });
  app.lensLibrary = library;
  for (const b of document.querySelectorAll('[data-lens-library]')) library.attach(b);
  // ?library=<text> opens the lens library with the text in its filter box, and &view=gallery or &view=list picks how it shows the lenses.
  const urlParams = new URLSearchParams(location.search);
  if (urlParams.has('library')) library.openFiltered(urlParams.get('library') || '', urlParams.get('view'));

  const layout = document.getElementById('layout');
  const leftcol = document.getElementById('leftcol');
  const resized = () => {
    lensView?.resize();
    viewport?.resize();
    sourcesPane?.resize();
  };
  splitter(document.getElementById('split-left'), { container: layout, prop: '--left-w', axis: 'x', min: 220, key: 'left', onResize: resized });
  splitter(document.getElementById('split-rig'), { container: layout, prop: '--rig-w', axis: 'x', invert: true, min: 300, key: 'rig', onResize: resized });
  splitter(document.getElementById('split-lens'), { container: leftcol, prop: '--lens-h', axis: 'y', min: 120, key: 'lensHeight', onResize: resized });
  splitter(document.getElementById('split-map'), { container: document.getElementById('lefttop'), prop: '--lens-w', axis: 'x', min: 120, key: 'lensWidth', onResize: resized });
  const leftChanged = () => {
    app.quickbar?.setFloating(layout.classList.contains('left-collapsed'));
    resized();
  };
  collapsible(layout, 'left', leftcol, document.querySelector('#pane-lens > header'), 'Lens and sources', leftChanged);
  app.quickbar?.setFloating(layout.classList.contains('left-collapsed'));
  collapsible(layout, 'rig', document.getElementById('pane-rig'), document.querySelector('#pane-rig > header'), 'Rig', resized);

  // Buttons written in index.html with a data-icon attribute get that icon (ui/dom.js ICONS).
  for (const b of document.querySelectorAll('button[data-icon]')) b.append(icon(ICONS[b.dataset.icon]));
  // The file commands (docs/APP.md, Scene files): the top bar buttons, the shell's File menu, and the shortcuts run the same functions.
  const commands = {
    'new-scene': fileCommand('new-scene', newScene),
    open: fileCommand('open', openCommand),
    save: fileCommand('save', () => saveSceneFile(false)),
    'save-as': fileCommand('save-as', () => saveSceneFile(true)),
    'open-lens': fileCommand('open-lens', openLensCommand),
    'save-lens': fileCommand('save-lens', () => saveLensPreset(false)),
    'save-lens-as': fileCommand('save-lens-as', () => saveLensPreset(true)),
    // File > Install Lens Pack runs the library's pack chooser and install, as its Install button does.
    'install-pack': fileCommand('install-pack', () => library.choosePack()),
  };
  const buttons = { 'new-scene': 'cmd-new', open: 'cmd-open', save: 'cmd-save', 'save-as': 'cmd-save-as', 'open-lens': 'cmd-open-lens', 'save-lens': 'cmd-save-lens', 'save-lens-as': 'cmd-save-lens-as' };
  for (const [name, id] of Object.entries(buttons)) document.getElementById(id)?.addEventListener('click', () => commands[name]());
  app.commands = commands;
  // Whether a file command or the open of a scene file read in the page is running, for automated checks.
  app.fileBusy = () => busy;
  installExportMenu(document.getElementById('cmd-render'), app);
  document.getElementById('cmd-undo').addEventListener('click', undo);
  document.getElementById('cmd-redo').addEventListener('click', redo);
  document.getElementById('cmd-docs').addEventListener('click', () => openDocs());
  applyDocs(document);
  // F1 opens the documentation at the control under the pointer, or at the search when the pointer is over no documented control.
  let pointed = null;
  window.addEventListener('pointermove', (e) => { pointed = e.target; }, { passive: true });
  window.addEventListener('keydown', (e) => {
    if (e.key !== 'F1' || docsOpen()) return;
    e.preventDefault();
    const el = pointed instanceof Element ? pointed.closest('[data-doc]') || pointed.closest('.props > label')?.nextElementSibling?.closest('[data-doc]') : null;
    openDocs(el?.dataset.doc);
  });
  // The shell's File menu (app/src-tauri/src/lib.rs build_menu) drives the same commands as the top bar buttons.
  for (const name of Object.keys(commands)) onAction(name, () => commands[name]());
  onAction('render', () => document.getElementById('cmd-render').click());
  // The Help menu's Report a problem and Copy diagnostics, and the notice after a run that ended unexpectedly (docs/APP.md, Problem reports).
  installReport(app, status);
  // The shell asks before the window closes or the app quits with unsaved changes (app/src-tauri/src/files.rs); the page answers by closing it or not.
  onCloseRequested(async () => {
    if (closing) return;
    if (busy) {
      // A file dialog is open: the state is sent again, which tells the shell the page is answering, and the window stays open.
      shownState = '';
      refreshDocState();
      return;
    }
    busy = true;
    try {
      if (await confirmDiscard()) {
        closing = true;
        await closeWindow();
      }
    } catch (err) {
      status(err.message, true);
    } finally {
      busy = false;
    }
  });
  // A browser asks with its own dialog before a page with unsaved changes is left or reloaded.
  window.addEventListener('beforeunload', (e) => {
    if (closing || !isDirty()) return;
    e.preventDefault();
    e.returnValue = '';
  });

  window.addEventListener('keydown', (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const k = e.key.toLowerCase();
    // Ctrl+S, Ctrl+Shift+S, and Ctrl+O run wherever the focus is, also in a text field.
    if (k === 's') {
      e.preventDefault();
      (e.shiftKey ? commands['save-as'] : commands.save)();
      return;
    }
    if (k === 'o' && !e.shiftKey) {
      e.preventDefault();
      commands.open();
      return;
    }
    const t = e.target;
    const typing = t instanceof HTMLInputElement && !t.readOnly && t.type !== 'checkbox' && t.type !== 'range';
    if (typing) return;
    if (k === 'z' && !e.shiftKey) { e.preventDefault(); undo(); }
    else if ((k === 'z' && e.shiftKey) || k === 'y') { e.preventDefault(); redo(); }
  });

  // Frame stepping: left and right arrows when the viewport or the sources pane has focus, Shift for 10 frames; space, Home, and End are handled by the transport bar (panes/transport.js).
  // Both panes take focus when clicked, also where a pane's own pointer handling prevents the default focus change.
  for (const id of ['pane-viewport', 'pane-sources', 'pane-map']) {
    const pane = document.getElementById(id);
    pane.tabIndex = 0;
    pane.addEventListener('pointerdown', (e) => {
      if (!(e.target instanceof Element) || e.target.closest('input, select, textarea, button')) return;
      pane.focus({ preventScroll: true });
    }, true);
  }
  window.addEventListener('keydown', (e) => {
    if (!app.sequence || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    const t = e.target;
    if (t instanceof HTMLInputElement || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement) return;
    if (!(t instanceof Element) || !t.closest('#pane-viewport, #pane-sources, #pane-map')) return;
    // The keys of a focused tab (ui/tabs.js) move between the tabs.
    if (t.closest('[role="tab"]')) return;
    e.preventDefault();
    const delta = (e.key === 'ArrowRight' ? 1 : -1) * (e.shiftKey ? 10 : 1);
    // Stepping pauses playback (host/web/play/controller.js) when the viewport created it.
    if (app.playback) app.playback.step(delta);
    else app.stepFrame(delta);
  });

  app.on((kinds) => {
    if (kinds.has('rig') || kinds.has('emitters') || kinds.has('frame')) updateChrome();
    if (kinds.has('scene') || kinds.has('plate') || kinds.has('depth') || kinds.has('frame')) documentChanged();
  });

  notify('rig', 'view', 'emitters', 'plate', 'frame', 'scene');
  // The desktop shell starts Python with the first request that needs it and reports each step, which the status line shows.
  transport.onStatus((step) => status(step.message, step.state === 'failed'));
  // The link opens once the sidecar probe has answered, since its plate is read through the sidecar; without a link the project's startup scene opens.
  // The state once the link or the startup scene has opened is the saved state of the untitled scene.
  initLensLibrary().finally(() => openLink().then(openStartupScene).finally(() => settle().then(markSaved)));
  // Opens File objects for automated checks (tools/uicheck.mjs), as the app opens a chosen file.
  app.openFiles = openFiles;
  // The app object on the page, for automation and debugging: the host link tests (plugins/nuke/tests) read and change the app through it.
  window.lensed = app;
  status('Ready');
}

// Startup scene: a session that opens without a host link loads `<project>/startup.lensedscene.json` (GET /api/startup) over the defaults, when the file exists.
// A missing file or an unreachable server opens the start lens (openStartLens); a file that does not load leaves its error in the status line.
// A page served without `serve.py` opens `host/web/web.lensedscene.json` in its place.
// A startup scene whose rig is `{"path": ...}` opens the rig file at that path from the repository root, as `lensed render` reads it.
// The undo history starts empty after the startup scene.
async function openStartupScene() {
  if (app.link || new URLSearchParams(location.search).get('link')) return;
  let json = await readStartupScene(() => transport.request('/api/startup', { cache: 'no-store' }));
  if (json === null && sidecar.staticLibrary && !sidecar.server) json = await readStartupScene(() => fetch(new URL('./web.lensedscene.json', import.meta.url), { cache: 'no-store' }));
  if (!json || typeof json !== 'object' || json.kind !== 'scene') {
    await openStartLens();
    return;
  }
  const rigPath = typeof json.rig?.path === 'string' ? json.rig.path : null;
  if (rigPath !== null) {
    try {
      const rig = JSON.parse(await sidecar.lensText({ path: rigPath }));
      rig.meta = { ...(rig.meta || {}), file: rigPath };
      json = { ...json, rig };
    } catch (err) {
      status(`startup scene: the rig ${rigPath} was not read (${err.message})`, true);
      return;
    }
  }
  if (!(await loadSceneDoc('startup scene', json, { fileRig: rigPath !== null }))) return;
  undoStack.length = 0;
  redoStack.length = 0;
  notify('rig');
}

// Opens the start lens (readStartLens) in place of the default rig of a session that opens without a link or a startup scene; the undo history starts empty.
async function openStartLens() {
  const rig = await readStartLens();
  if (!rig) return;
  const doc = startDoc(rig);
  // A plate opened before the start lens was read keeps its frame.
  keepPlateFrame(doc);
  app.replaceDoc(doc);
  undoStack.length = 0;
  redoStack.length = 0;
  notify('rig');
}

// The scene document `request` answers with, or null when it answers with an error or not at all.
async function readStartupScene(request) {
  try {
    const res = await request();
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

// Reads the host's viewer transform that a link names as a LUT the sidecar builds from the host's OCIO config (GET /api/link/view) and hands it to the viewport: the LUT takes linear values in view.space through its log2 shaper, so the composite, in the rig's working space, is converted to that space first.
async function loadHostView(path, view, host) {
  try {
    const res = await transport.request(`/api/link/view?path=${encodeURIComponent(path)}`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = new Float32Array(await res.arrayBuffer());
    const size = Number(view.size);
    if (!(size > 1) || data.length !== 3 * size ** 3) throw new Error(`the LUT holds ${data.length} values, not ${size}^3 colors`);
    const working = app.rig?.render?.colorspace || 'rec709';
    const space = view.space || working;
    const toLut = space === working ? [[1, 0, 0], [0, 1, 0], [0, 0, 1]] : conversionMatrix(working, space);
    app.setHostView?.({ size, data, toLut, shaperMinStops: Number(view.shaperMinStops), shaperRangeStops: Number(view.shaperRangeStops), name: view.name || '', host });
  } catch (err) {
    app.status(`The viewer transform of ${host} was not loaded: ${err.message}`, true);
  }
}

// Host link: a host such as the Nuke node (plugins/nuke/lensed_link.py) opens the app with ?link=<path of a .lensedlink.json>.
// The link file is a scene document with a link block naming the host and its node; the app opens the scene.
// Accept writes the edited scene to the return file beside it and closes the window; Cancel writes a cancel and closes it; the host watches the return file.
async function openLink() {
  const path = new URLSearchParams(location.search).get('link');
  if (!path) return;
  const acceptBtn = document.getElementById('cmd-link-accept');
  const cancelBtn = document.getElementById('cmd-link-cancel');
  const label = document.getElementById('link-label');
  try {
    const res = await transport.request(`/api/link/read?path=${encodeURIComponent(path)}`);
    const json = await res.json();
    if (!res.ok) throw new Error(json.error || `HTTP ${res.status}`);
    const link = json.link || {};
    delete json.link;
    const host = link.host === 'nuke' ? 'Nuke' : link.host || 'the host';
    // The node's Sources choice (link.sources): the sources pane shows it read only in place of its Input section.
    // The rig's sources.mode follows it before the scene loads, so the change is part of the rig the host sent and does not count as a lens edit.
    const kind = hostSourceKind(link);
    const mode = hostRigMode(kind);
    if (mode && json.rig && typeof json.rig === 'object' && typeof json.rig.path !== 'string') json.rig.sources = { ...json.rig.sources, mode };
    // A 3D scene's camera sets the sensor width as the plugin does (lensed_scene_camera_sensor_width): its aperture over the lens's squeeze, or mapped to the camera's field by its focal length unless the rig's camera.fit is physical.
    const aperture = hostReadsScene(kind) ? link.sceneLights?.camera?.horizontalApertureMm : null;
    if (aperture > 0 && json.rig && typeof json.rig === 'object' && typeof json.rig.path !== 'string') {
      const normalized = normalizeRig(json.rig);
      json.rig.sensor = { ...json.rig.sensor, width: rigCameraSensorWidth(normalized, aperture, link.sceneLights?.camera?.focalLengthMm || 0) };
    }
    app.link = { path, host, node: link.node || '', sources: kind };
    // A tracked plate node sends the sources its tracker carries off the plate at the linked frame (link.carried), which the plate alone cannot show.
    const carried = hostReadsPlate(kind) && Array.isArray(link.carried) ? link.carried.filter((e) => e && Array.isArray(e.dir) && Array.isArray(e.radiance)) : [];
    app.sources?.setHost({ kind, host, node: link.node || '', sceneLights: hostReadsScene(kind) ? link.sceneLights || null : null, carried });
    // A scene that does not load leaves its error in the status line, and the link is not offered, so Accept cannot send back a scene the host never gave.
    if (!(await loadSceneDoc(link.node || 'link', json))) {
      app.link = null;
      app.sources?.setHost(null);
      return;
    }
    // The host's manual source in its plate's pixels (link.manualPx: x from the left, y from the bottom, as Nuke counts them).
    const mp = link.manualPx;
    if (mp && mp.width > 0 && mp.height > 0) {
      app.sources?.placeManualPixels({ on: mp.on, col: mp.x, row: mp.height - mp.y, cols: mp.width, rows: mp.height, sizePx: mp.sizePx, intensity: mp.brightness });
    }
    app.link.manualPx = mp || null;
    // The node's Look switch (link.lookOn): off shows the input alone.
    if (link.lookOn === false) app.layers?.setInputOnly(true);
    // The host's viewer transform (link.view: its OCIO config, display, and view), which the sidecar builds as a LUT and the viewport shows the frame through.
    if (link.view && link.view.config) loadHostView(path, link.view, host);
    app.link.base = { lens: lensKey(app.doc), ghostScale: app.doc.render.ghostScale };
    const node = link.node || 'the node';
    label.replaceChildren('Editing ', h('b', null, node), ` in ${host}`);
    acceptBtn.title = `Applies the lens and look to ${node} in ${host} and closes: the rig, exposure, threshold, ghost resolution, layer switches, and layer gains`;
    cancelBtn.title = `Closes without changing ${node}`;
    for (const el of [label, acceptBtn, cancelBtn]) el.classList.remove('hidden');
    acceptBtn.addEventListener('click', () => answerLink('accept'));
    cancelBtn.addEventListener('click', () => answerLink('cancel'));
    updateChrome();
    status(`Linked to ${link.node || 'a node'} in ${host}${warningNote(validateRig(app.doc).warnings)}`);
  } catch (err) {
    status(`Link ${path}: ${err.message}`, true);
  }
}

// The rig without the fields a host drives with its own controls (exposure, threshold, ghost resolution), so a host can tell whether the lens itself was edited.
function lensKey(doc) {
  const rig = JSON.parse(JSON.stringify(doc));
  delete rig.render.exposure;
  delete rig.render.ghostScale;
  delete rig.sources.threshold;
  if (rig.sources.track) delete rig.sources.track.enabled;
  return JSON.stringify(rig);
}

// Answers the host and closes the window: action "accept" writes the current scene to the link's return file, "cancel" writes only the cancel.
// The scene's link block says what was edited since the link opened: lensEdited (the rig apart from the host's own controls) and ghostScaleEdited.
// When the window cannot be closed (a browser tab the page did not open), the page says the host has the answer and the tab can be closed.
async function answerLink(action) {
  if (!app.link) return;
  const buttons = [document.getElementById('cmd-link-accept'), document.getElementById('cmd-link-cancel')];
  buttons.forEach((b) => { b.disabled = true; });
  try {
    // The rig goes back as the session holds it, as a scene file keeps it, so "auto" values (sensor.z) stay "auto" on the host.
    const answer = () => ({ ...sceneDocument(), rig: JSON.parse(JSON.stringify(app.doc)) });
    const scene = action === 'accept' ? withWrittenBy(answer(), WRITER) : { kind: 'scene' };
    scene.link = {
      host: app.link.host,
      node: app.link.node,
      action,
      lensEdited: action === 'accept' && lensKey(app.doc) !== app.link.base?.lens,
      ghostScaleEdited: action === 'accept' && app.doc.render.ghostScale !== app.link.base?.ghostScale,
      lookOn: !(app.layers?.inputOnly() ?? false),
    };
    // The manual source back in the host's pixels, on the plate the host sent.
    const mp = app.link.manualPx;
    const back = action === 'accept' && mp && mp.width > 0 ? app.sources?.manualPixels(mp.width, mp.height) : null;
    if (back) {
      scene.link.manualPx = { on: back.on, x: back.col, y: mp.height - back.row, sizePx: back.sizePx, brightness: back.intensity, width: mp.width, height: mp.height };
    }
    const res = await transport.request('/api/link/write', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ path: app.link.path, scene }),
    });
    const json = await res.json();
    if (!res.ok) throw new Error(json.error || `HTTP ${res.status}`);
  } catch (err) {
    buttons.forEach((b) => { b.disabled = false; });
    status(`${action === 'accept' ? 'Accept' : 'Cancel'}: ${err.message}`, true);
    return;
  }
  closing = true;
  if (!(await closeWindow())) {
    const node = app.link.node || 'the node';
    document.body.append(h('div', { class: 'link-done' }, action === 'accept' ? `Applied to ${node}. This tab can be closed.` : `${node} was left unchanged. This tab can be closed.`));
  }
}

boot();
