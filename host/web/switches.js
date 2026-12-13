// Section switches of a rig document: the fields that turn an effect section on or off, one stored on or off per effect (core/switches.js), which the rig panel's section headers and the quick panel's Mix rows both show and set.
// The app starts, and New starts, with the default rig and its own switches, the first look's rows switched on over them (startDoc of app.js through firstLook), and the scene schema's sources (core/scene.js defaultScene).
// A lens loaded into the current rig keeps the switches of the rig it replaces (app.js loadLensFromRigText, loadLensPreset, and loadRigText).
// Pure module, no DOM.

import { BARREL_DEFAULTS, HOOD_DEFAULTS } from '../../core/rig.js';
import { CONTAMINATION_PATHS, ROW_SWITCHES, FIRST_LOOK, rowOn, switchRow } from '../../core/switches.js';

// Every section switch, by rig path.
export const SECTION_SWITCHES = [
  'render.primary',
  'render.ghosts',
  'lens.barrel.enabled',
  'lens.hood.enabled',
  'starburst.enabled',
  'glare.enabled',
  'lensBlur.enabled',
  'depthOfField.enabled',
  'edgeScatter.enabled',
  'contamination.enabled',
  ...CONTAMINATION_PATHS,
  'sensor.bloom.enabled',
  'sensor.halation.enabled',
  'sensor.dust.enabled',
  'sensor.olpf.enabled',
  'sensor.mosaic.enabled',
  'sensor.noise.enabled',
  'sensor.grain.enabled',
  'sensor.highlights.enabled',
  'flicker.enabled',
];

// Sections a rig document may leave out, with the fields a section written by a switch starts from.
const SECTION_DEFAULTS = { 'lens.barrel': BARREL_DEFAULTS, 'lens.hood': HOOD_DEFAULTS };

function isObject(x) {
  return x !== null && typeof x === 'object' && !Array.isArray(x);
}

function getPath(obj, path) {
  return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), obj);
}

// Whether a document has a switch on.
// A document without a barrel section draws its own wall list, so its barrel switch is on while that list has walls (docs/schema/walls.md).
export function switchOn(doc, path) {
  if (path === 'lens.barrel.enabled' && !isObject(doc?.lens?.barrel)) return Array.isArray(doc?.lens?.walls) && doc.lens.walls.length > 0;
  return getPath(doc, path) === true;
}

// Sets one switch of a document; a section the document leaves out is written from `from`'s section, or else from its defaults, only when that changes what is drawn.
function setSwitch(doc, path, on, from = null) {
  const at = path.lastIndexOf('.');
  const section = path.slice(0, at);
  const key = path.slice(at + 1);
  let obj = getPath(doc, section);
  if (!isObject(obj)) {
    if (switchOn(doc, path) === on) return;
    const sectionKeys = section.split('.');
    let parent = doc;
    for (const k of sectionKeys.slice(0, -1)) {
      if (!isObject(parent[k])) parent[k] = {};
      parent = parent[k];
    }
    const source = getPath(from, section);
    obj = structuredClone(isObject(source) ? source : SECTION_DEFAULTS[section] || {});
    parent[sectionKeys[sectionKeys.length - 1]] = obj;
  }
  obj[key] = on;
}

// Switches every section of a rig document off, in place, and returns it.
export function switchesOff(doc) {
  for (const path of SECTION_SWITCHES) setSwitch(doc, path, false);
  return doc;
}

// Sets every section switch of a rig document to the value it has in `from`, in place, and returns the document.
export function keepSwitches(doc, from) {
  for (const path of SECTION_SWITCHES) setSwitch(doc, path, switchOn(from, path), from);
  return doc;
}

// The first look of a new scene, in place on a rig document that keeps its own switches: every row of FIRST_LOOK.rowsOn switched on (core/switches.js switchRow); returns the document.
export function firstLook(doc) {
  for (const key of FIRST_LOOK.rowsOn) switchRow(doc, key, true);
  return doc;
}

// The switch of one or more effect rows (core/switches.js ROW_SWITCHES keys), as a rig panel section header and a Mix row show and set it.
// It shows on while any of its rows is on (core/switches.js rowOn of the normalized rig `read()` returns).
// For several rows, off remembers the ones that were on and switches every one off, and on switches those back on, or every one when none was remembered.
// Every set is one document edit through `edit(fn, label)`, which writes what core/switches.js switchRow writes.
export function rowSwitch(keys, { read, edit }) {
  let saved = null;
  return {
    on: () => keys.some((k) => rowOn(read(), k)),
    set(on) {
      const rig = read();
      const was = keys.filter((k) => rowOn(rig, k));
      if (!on && was.length) saved = was;
      const keep = on && saved && saved.length ? new Set(saved) : null;
      const result = edit((d) => {
        for (const k of keys) switchRow(d, k, on && (!keep || keep.has(k)));
      }, ROW_SWITCHES[keys[0]][0]);
      if (on) saved = null;
      return result;
    },
  };
}
