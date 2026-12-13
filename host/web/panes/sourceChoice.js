// The Sources choice, where emitters come from: a host node's link.sources (hostSources.js), and the rig's sources.mode in the standalone app.
// Plate takes the plate's sources, 3D the lights of a 3D scene or USD stage, Manual the manual source alone, and Plate + 3D the plate's sources and the scene's lights together.
// Pure functions, no DOM: tests/sourcechoice.test.js and tests/hostsources.test.js run them in Node.

import { mergeSceneSources } from '../../../core/sources.js';

export const SOURCE_CHOICES = ['plate', '3d', 'manual', 'plate3d'];

// The option labels of the choice, the same in the app, the Nuke node, the OpenFX plugin, and the After Effects plugin.
export const SOURCE_CHOICE_LABELS = { plate: 'Plate', '3d': '3D', manual: 'Manual', plate3d: 'Plate + 3D' };

// The labels of the standalone app's Sources choice, by sources.mode; position reads a world position pass, a plate kind with no host counterpart.
export const SOURCE_MODE_LABELS = { luminance: 'Plate', position: 'Position', usd: '3D', 'luminance+usd': 'Plate + 3D' };

// Whether a Sources choice takes sources from the plate, and whether it takes the lights of the 3D scene.
export function readsPlate(kind) {
  return kind === 'plate' || kind === 'plate3d';
}

export function readsScene(kind) {
  return kind === '3d' || kind === 'plate3d';
}

// The Sources choice of a sources.mode: luminance and position are plate, usd is 3d, and luminance+usd is plate3d.
export function modeChoice(mode) {
  if (mode === 'usd') return '3d';
  if (mode === 'luminance+usd') return 'plate3d';
  return 'plate';
}

// The sources.mode a plate's sources are extracted in for a sources.mode: luminance for luminance+usd, null for usd, which reads no plate.
export function plateMode(mode) {
  if (mode === 'usd') return null;
  return mode === 'luminance+usd' ? 'luminance' : mode;
}

// The extracted sources a Sources choice emits: the plate's, the scene's, or for plate3d the scene's and the plate's that lie further than radiusDeg beyond the disk of every scene light (mergeSceneSources in core/sources.js).
export function choiceSources(kind, plate, scene, radiusDeg) {
  if (kind === 'plate') return plate;
  if (kind === '3d') return scene;
  if (kind === 'plate3d') return mergeSceneSources(plate, scene, radiusDeg);
  return [];
}
