// @ts-check
// Presets of lens.barrel (docs/schema/barrel.md, lens.barrel presets): named sets of the barrel's fields for the rig panel's preset menu.
// Every value is an assumption chosen to look like a kind of barrel, not a measurement of one; the clearance and the surface fields carry the look (core/wallsurface.js), and the reflectance and roughness set the strength.
// No preset sets a diffuse finish (lens.barrel.finish), which turns on the edge scatter and its cost; the finish stays as the rig has it.
// The functions call the Rust core (engine/lensed-core/src/barrels.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.

import { BARREL_DEFAULTS } from './rig.js';
import { wasm } from './wasm.js';

// The fields a preset sets; the seed and the finish are left as the rig has them.
export const BARREL_PRESET_FIELDS = ['enabled', 'clearanceMm', 'reflectance', 'roughnessNm', 'wavinessRad', 'wavinessMm', 'grooveMm', 'grooveDepthUm', 'grooveOrders'];

// name: {label, note, values}.
export const BARREL_PRESETS = {
  off: {
    label: 'off',
    note: 'No barrel: the light past the rims leaves the trace.',
    values: { ...pick(BARREL_DEFAULTS), enabled: false },
  },
  blackened: {
    label: 'blackened modern',
    note: 'A modern cine barrel: flocked or matte black, 1 mm clear of the rims, so its reflections are dim and rarely reach the frame.',
    values: { enabled: true, clearanceMm: 1, reflectance: 0.02, roughnessNm: 80, wavinessRad: 0, wavinessMm: 2, grooveMm: 0.1, grooveDepthUm: 0, grooveOrders: 6 },
  },
  anodized: {
    label: 'machined, anodized',
    note: 'Turned aluminum, black anodized: a faint waviness breaks its rings into strands, and shallow turning marks color them.',
    values: { enabled: true, clearanceMm: 0.5, reflectance: 0.053, roughnessNm: 55, wavinessRad: 0.004, wavinessMm: 2, grooveMm: 0.1, grooveDepthUm: 0.3, grooveOrders: 6 },
  },
  bare: {
    label: 'bare turned bore',
    note: 'Unfinished turned metal close to the rims: bright rings with strong rainbow orders from the turning marks.',
    values: { enabled: true, clearanceMm: 0.3, reflectance: 0.3, roughnessNm: 20, wavinessRad: 0.002, wavinessMm: 3, grooveMm: 0.1, grooveDepthUm: 0.8, grooveOrders: 8 },
  },
  vintage: {
    label: 'vintage, worn',
    note: 'An old barrel with worn black paint: broken, colored arcs and streaks.',
    values: { enabled: true, clearanceMm: 0.3, reflectance: 0.1, roughnessNm: 40, wavinessRad: 0.02, wavinessMm: 1, grooveMm: 0.1, grooveDepthUm: 0.4, grooveOrders: 6 },
  },
  rough: {
    label: 'rough cast',
    note: 'A rough, uneven bore: its reflections spray into a fan of streaks.',
    values: { enabled: true, clearanceMm: 0.3, reflectance: 0.08, roughnessNm: 40, wavinessRad: 0.08, wavinessMm: 0.8, grooveMm: 0.1, grooveDepthUm: 0, grooveOrders: 6 },
  },
  sweetSpot: {
    label: 'sweet spot',
    note: 'Bright metal close to the rims, with fine, faint waviness and coarse turning marks: clean, evenly colored rings.',
    values: { enabled: true, clearanceMm: 0.1, reflectance: 0.3, roughnessNm: 40, wavinessRad: 0.01, wavinessMm: 0.1, grooveMm: 1, grooveDepthUm: 0.6, grooveOrders: 15 },
  },
};

function pick(b) {
  const out = {};
  for (const k of BARREL_PRESET_FIELDS) out[k] = b[k];
  return out;
}

// The name of the preset whose fields a barrel matches, 'custom' when none does, or 'off' for no barrel.
export function barrelPresetOf(barrel) {
  if (!barrel || !barrel.enabled) return 'off';
  return wasm().barrels_preset_of(JSON.stringify(barrel));
}

// The barrel with a preset's fields applied over it; its seed and finish stay.
export function withBarrelPreset(barrel, name) {
  return JSON.parse(wasm().barrels_with_preset(JSON.stringify(barrel || null), String(name)));
}
