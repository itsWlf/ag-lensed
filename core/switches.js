// @ts-check
// Effect switches of a rig document: one stored on or off per effect, the rig section switch, which every host's layer row and section header show and set.
// The tables here are the only place the switches, what switching one on writes, and the first look of a new node or scene are written; tools/nuke_panel_data.mjs copies them into the Nuke panel data and the OpenFX and After Effects tables.
// Pure module, no DOM.

import { BARREL_DEFAULTS, HOOD_DEFAULTS, DEPTH_OF_FIELD_DEFAULT_QUALITY } from './rig.js';
import { applyWear, conditionSeed } from './conditionpresets.js';
import { contaminationActive } from './contamination.js';
import { edgeScatterActive } from './edgescatter.js';

// Every enabled flag of the lens contamination, front and rear element, the pane, and the inner surface, in rig paths.
export const CONTAMINATION_PATHS = ['front', 'rear'].flatMap((el) => ['dust', 'scratches', 'smudge', 'haze', 'drops'].map((c) => `contamination.${el}.${c}.enabled`)).concat(['contamination.pane.dust.enabled', 'contamination.pane.drops.enabled', 'contamination.inner.dust.enabled']);

// The effect switches by row key: the rig switches the row sets together; a row shows on while any of them is on (rowOn).
// The contamination row switches contamination.enabled, the master over its components.
export const ROW_SWITCHES = {
  lensBlur: ['lensBlur.enabled'],
  primary: ['render.primary'],
  ghosts: ['render.ghosts'],
  barrel: ['lens.barrel.enabled'],
  starburst: ['starburst.enabled'],
  glare: ['glare.enabled'],
  contamination: ['contamination.enabled'],
  edgeScatter: ['edgeScatter.enabled'],
  bloom: ['sensor.bloom.enabled'],
  halation: ['sensor.halation.enabled'],
  dust: ['sensor.dust.enabled'],
  noise: ['sensor.noise.enabled'],
  grain: ['sensor.grain.enabled'],
  sensorResponse: ['sensor.olpf.enabled', 'sensor.mosaic.enabled', 'sensor.highlights.enabled'],
  depthOfField: ['depthOfField.enabled'],
  hood: ['lens.hood.enabled'],
};

// Rig fields a row writes when it is switched on, beyond its switches.
// edgeFinish is written only while no rim or wall of the lens has a finish, and wear only while no contamination component is on, since neither section draws anything otherwise.
export const ROW_ON = {
  depthOfField: { 'depthOfField.fill': true, 'depthOfField.compensateVignetting': true },
};
export const EDGE_SCATTER_FINISH = 'inked';
export const CONTAMINATION_WEAR = 'used';

// The first look of a new Nuke node, a new app scene, and a new OpenFX or After Effects instance.
// rowsFromLens: every row starts as the lens file has its section; rowsOn: rows switched on over that; sources: the Sources switch on, the plate sources off, and the manual source on.
// fitToPlate: Fit to plate on, which acts only while the plate carries camera metadata.
// manualFrame: the plugins' manual source position as a fraction of the frame from its bottom left; manualSizePx: its radius in pixels; its brightness is the scene schema's manual intensity.
// lens: the library lens a new scene, node, or instance opens, by its path under lenses/; without that file a host starts from its default rig.
export const FIRST_LOOK = {
  lens: 'patents/photo/US004364644_Example01P.json',
  rowsFromLens: true,
  rowsOn: ['sensorResponse'],
  sources: { enabled: true, plate: false, manual: true },
  fitToPlate: true,
  manualFrame: [0.68, 0.62],
  manualSizePx: 3,
};

function isObject(x) {
  return x !== null && typeof x === 'object' && !Array.isArray(x);
}

function getPath(obj, path) {
  return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), obj);
}

function setPath(obj, path, value) {
  const keys = path.split('.');
  let o = obj;
  for (let i = 0; i < keys.length - 1; i++) {
    if (!isObject(o[keys[i]])) o[keys[i]] = {};
    o = o[keys[i]];
  }
  o[keys[keys.length - 1]] = value;
}

// Sections a document may leave out, with the fields a section written by a switch starts from.
// A depth of field section written by its switch names the default quality, so its fields are that rung's.
const SECTION_DEFAULTS = { 'lens.barrel': BARREL_DEFAULTS, 'lens.hood': HOOD_DEFAULTS, depthOfField: { quality: DEPTH_OF_FIELD_DEFAULT_QUALITY } };

// Whether a normalized rig has a row's effect on: the barrel while the rig draws walls, edge scatter while a rim or wall scatters, contamination while a component is on under the master, and any switch of the row otherwise.
export function rowOn(rig, key) {
  if (!rig) return false;
  if (key === 'barrel') return !!rig.lens && Array.isArray(rig.lens.walls) && rig.lens.walls.length > 0;
  if (key === 'edgeScatter') return !!rig.lens && edgeScatterActive(rig);
  if (key === 'contamination') return !!rig.contamination && contaminationActive(rig);
  return (ROW_SWITCHES[key] || []).some((p) => getPath(rig, p) === true);
}

// Whether any rim, surface, or wall of a document's lens has an edge finish.
function hasFinish(doc) {
  const lens = doc.lens || {};
  const finishes = [lens.edgeFinish, lens.barrel && lens.barrel.finish, ...(lens.surfaces || []).map((s) => s && s.edgeFinish), ...(lens.walls || []).map((w) => w && w.finish)];
  return finishes.some((f) => typeof f === 'string' && f !== 'none');
}

// Whether a document has a contamination component on, the master aside.
function hasComponent(doc) {
  return CONTAMINATION_PATHS.some((p) => getPath(doc, p) === true);
}

// Whether a document draws a wall list of its own (lens.walls), which a barrel section switched off switches off (docs/schema/walls.md).
function hasOwnWalls(doc) {
  return Array.isArray(doc.lens?.walls) && doc.lens.walls.length > 0;
}

// Switches a row's effect of a rig document on or off, in place, and returns the document.
// On writes the row's switches, its ROW_ON fields, a section the document leaves out from its defaults, the edge finish, or the wear level, as the tables above say.
// Off writes only the switches, and makes no section the document leaves out, except a barrel section from its defaults over a wall list of the document's own.
export function switchRow(doc, key, on) {
  const paths = ROW_SWITCHES[key];
  if (!paths) throw new Error(`switches: no row ${key}`);
  for (const p of paths) {
    const section = p.slice(0, p.lastIndexOf('.'));
    if (!isObject(getPath(doc, section))) {
      if (!on && !(section === 'lens.barrel' && hasOwnWalls(doc))) continue;
      setPath(doc, section, structuredClone(SECTION_DEFAULTS[section] || {}));
    }
    setPath(doc, p, on);
  }
  if (!on) return doc;
  for (const [p, v] of Object.entries(ROW_ON[key] || {})) setPath(doc, p, v);
  if (key === 'edgeScatter' && !hasFinish(doc)) setPath(doc, 'lens.edgeFinish', EDGE_SCATTER_FINISH);
  if (key === 'contamination' && !hasComponent(doc)) applyWear(doc, CONTAMINATION_WEAR, conditionSeed(doc) ?? 0);
  return doc;
}
