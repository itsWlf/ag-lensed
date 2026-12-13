// @ts-check
// Scene documents: a rig plus the session state around it (loaded input, emitters, the current frame, and view only settings), saved and loaded as one file.
// The functions call the Rust core (engine/lensed-core/src/scene.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.
// Reading a rig or plate a scene only points to by path is a host concern.

import { attachLensParts, RIG_VERSION } from './rig.js';
import { wasm } from './wasm.js';

// Schema version, shared with the rig document (core/rig.js RIG_VERSION); a scene and the rig it carries inline always agree, since normalizeScene normalizes the inline rig to the same build.
export const SCENE_VERSION = RIG_VERSION;

// Values of emitters.mode: emitters placed by hand (emitters.manual) or extracted from inputs.
export const EMITTER_MODES = ['manual', 'extracted'];

// Default manual emitter: a diffuse test source, placed a few degrees off axis.
// Fields match the sources pane's test emitter exactly (host/web/panes/sourcesPane.js), so moving it between localStorage and a scene's emitters.manual is a straight copy.
export function defaultManualEmitter() {
  return JSON.parse(wasm().scene_default_manual_emitter());
}

// The default scene as JSON text, read from the module once.
let defaultSceneText = null;

// Returns a complete scene with the default rig inline, no input, one default manual emitter, and view defaults.
// emitters.plate says whether sources extracted from the loaded plate, sequence, or stage are emitted; the manual source is added on top when it is on.
// emitters.enabled false emits no source at all (the Sources switch); the sensor sections still apply to the plate.
export function defaultScene() {
  defaultSceneText ??= wasm().scene_default();
  return JSON.parse(defaultSceneText);
}

function isObject(x) {
  return x !== null && typeof x === 'object' && !Array.isArray(x);
}

// True when a member of `v`, at any depth, holds undefined, which JSON text leaves out.
function hasUndefinedMember(v) {
  if (v === null || typeof v !== 'object') return false;
  return Object.values(v).some((x) => x === undefined || hasUndefinedMember(x));
}

// The result of `check` (a validation of JSON text) for a document whose members may hold undefined.
// A member that holds undefined is reported as an unknown field when it is not a field of the schema, as one with a value would be: the unknown field warnings come from the document with those members written as null.
function validatedWithUndefined(doc, check) {
  const result = JSON.parse(check(JSON.stringify(doc)));
  if (!hasUndefinedMember(doc)) return result;
  const probe = JSON.parse(check(JSON.stringify(doc, (_k, v) => (v === undefined ? null : v))));
  const kept = (w) => result.warnings.includes(w) || w.endsWith(': unknown field') || w.startsWith('meta.writtenBy: ');
  return { ...result, warnings: probe.warnings.filter(kept) };
}

// Returns {ok, errors, warnings} for a scene document; missing sections and fields that have defaults are not errors.
// An inline rig is checked as validateRig of core/rig.js checks it, and its errors and warnings are reported prefixed with "rig.".
// A field this build does not know is a warning, not an error.
export function validateScene(scene) {
  if (!isObject(scene)) return { ok: false, errors: ['scene: must be an object'], warnings: [] };
  return validatedWithUndefined(scene, (text) => wasm().scene_validate(text));
}

// Returns a new scene with defaults filled and an inline rig normalized as normalizeRig of core/rig.js normalizes it, with the same parts attached to its lens.
// A rig given as {path} is left as is; resolving it is a host concern (the file has to be read).
// The document crosses to the module as JSON text, so the result holds what JSON holds.
// Throws on invalid input with a message naming the field, the same convention as normalizeRig.
export function normalizeScene(scene) {
  if (!isObject(scene)) throw new Error('scene: must be an object');
  const r = JSON.parse(wasm().scene_normalize(JSON.stringify(scene)));
  if (r.parts) attachLensParts(r.scene.rig, r.parts);
  return r.scene;
}
