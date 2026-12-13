// @ts-check
// Presets of rig.contamination (docs/schema/contamination.md, contamination presets): named sets of the front and rear element contamination fields for the preset menus of the rig panel and the Nuke node.
// Every value is an assumption chosen to look like a kind of dirty lens, not a measurement of one.
// A preset sets the fields of CONTAMINATION_PRESET_FIELDS on both elements; the seeds, textures, and indices stay as the rig has them.

// The functions call the Rust core (engine/lensed-core/src/contamination_presets.rs) through the WebAssembly module of core/wasm.js.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// The values of a preset come from the Rust core the first time they are read.

import { wasm } from './wasm.js';

// The fields a preset sets, per component of an element.
export const CONTAMINATION_PRESET_FIELDS = {
  dust: ['enabled', 'level', 'minSizeUm'],
  scratches: ['enabled', 'count', 'lengthMm', 'widthUm', 'angle', 'angleSpread', 'arcRadiusMm', 'strength'],
  smudge: ['enabled', 'radiusMm', 'thicknessNm', 'rmsNm', 'wipeAngle', 'ridgeCount'],
  haze: ['enabled', 'rmsNm', 'correlationUm'],
  drops: ['enabled', 'coverage', 'radiusMinMm', 'radiusMaxMm', 'contactAngle'],
};

// Adds to each preset its `values`, {front, rear}, read from the Rust core on first use and kept: the element defaults with the preset's components switched on and changed, limited to CONTAMINATION_PRESET_FIELDS.
function withValues(presets) {
  let all = null;
  for (const [name, preset] of Object.entries(presets)) {
    Object.defineProperty(preset, 'values', {
      enumerable: true,
      configurable: true,
      get() {
        all ??= JSON.parse(wasm().contaminationpresets_constants()).CONTAMINATION_PRESETS;
        return all[name].values;
      },
    });
  }
  return presets;
}

// name: {label, note, values: {front, rear}}.
export const CONTAMINATION_PRESETS = withValues({
  clean: {
    label: 'clean',
    note: 'No dust, scratches, smudge, or haze on either element.',
  },
  lightDust: {
    label: 'light dust',
    note: 'A few particles on the front element: faint halos in defocused highlights.',
  },
  dusty: {
    label: 'dusty',
    note: 'Dust on both elements: many halos and a dust shadow in the starburst.',
  },
  fingerprint: {
    label: 'fingerprint smudge',
    note: 'An oil smear on the front element: streaks of light across the wipe and a soft glow.',
  },
  scratched: {
    label: 'scratched',
    note: 'Cleaning marks on the front element: each diffracts a streak across itself.',
  },
  hazy: {
    label: 'hazy',
    note: 'A fine film over both elements: a wide, low contrast glow around bright sources.',
  },
  dirty: {
    label: 'dirty',
    note: 'A neglected lens: dust, scratches, a smudge, and haze on the front element, and dust on the rear.',
  },
  wet: {
    label: 'wet',
    note: 'Water drops on the front element: soft disks of light around bright sources.',
  },
});

// The name of the preset whose fields a contamination section matches, 'clean' when every component is off, or 'custom' when none matches.
// A component the preset leaves off matches any values while off.
export function contaminationPresetOf(contamination) {
  return wasm().contaminationpresets_preset_of(JSON.stringify(contamination || null));
}

// A contamination section with a preset's fields set on both elements and the section switched on; the other fields are kept.
export function withContaminationPreset(contamination, name) {
  return JSON.parse(wasm().contaminationpresets_with_preset(JSON.stringify(contamination || null), String(name)));
}
