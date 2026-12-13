// Measured costs of the settings that slow the render and the viewer down a lot, and the short tag the panels show next to them.
// One table, read by the rig panel, the quick panel's layer rows, the Draft panel, and the sources pane; docs/RENDERING.md (Cost labels) lists the same table.
// Measured on the double Gauss (lenses/dgauss.50mm.json) and a 2x anamorphic 50mm with 378 ghosts, one source at (12, 5) degrees and 512 sources on a spiral, every other section off, browser engine, 1920 by 1280.
// A setting is listed when it multiplies the settled frame by about 2 or more on a reference scene (`frame`, the largest factor and its scene), or when the first frame after turning it on takes more than a second longer than a change that builds nothing (`first`, in seconds, with that change's first frame).
// `when` says which value of the setting the numbers are for, and `also` gives the other scenes, which the tooltip leaves to the docs table.

import { h } from './dom.js';

export const COSTS = {
  'ghosts.minEnergy': { when: 'at 0, no ghost culled', frame: { x: 6.7, scene: 'a 2x anamorphic 50mm, one source' }, also: '3.7x on the double Gauss, one source' },
  'ghosts.gridSize': { when: 'at 256 against the default 128', frame: { x: 5.3, scene: 'a 2x anamorphic 50mm, one source' }, also: '2.5x on the double Gauss, one source' },
  'sensor.cols': { when: 'at twice the default cols and rows, 3840 by 2560', frame: { x: 2.1, scene: 'the double Gauss, 512 sources' }, also: '2.0x on a 2x anamorphic 50mm, one source' },
  'sensor.rows': { when: 'at twice the default cols and rows, 3840 by 2560', frame: { x: 2.1, scene: 'the double Gauss, 512 sources' }, also: '2.0x on a 2x anamorphic 50mm, one source' },
  'render.wavelengths': { when: 'at 17 against the default 9', frame: { x: 1.9, scene: 'the double Gauss, 512 sources' }, also: '1.5x at 13; 1.5x at 17 on the double Gauss and 1.4x on a 2x anamorphic 50mm, one source' },
  'render.ghostScale': { when: 'at 1/2 against the default 1/4', frame: { x: 1.9, scene: 'a 2x anamorphic 50mm, one source' }, also: '1.8x on the double Gauss, 512 sources' },
  'starburst.fieldDependent': { when: 'on', first: { seconds: 1.24, base: 0.15, scene: 'a 2x anamorphic 50mm, one source' }, also: 'the settled frame costs what it did, 1.0x; the field patterns are built after the change' },
  'lensBlur.enabled': { when: 'on, with a plate relensed', first: { seconds: 6.4, base: 0.14, scene: 'a 2x anamorphic 50mm, one source' }, also: 'the settled frame takes 1.1x; the PSF atlas is built after the change' },
  'sources.maxEmitters': { when: 'as more sources are kept', frame: { x: 210, scene: 'the double Gauss, 512 sources against one' }, also: 'the frame grows with the number of sources: 150x on a 2x anamorphic 50mm' },
  'lens.edgeFinish': { when: 'with a finish on the rims or walls', first: { seconds: 30.5, base: 10.4, scene: 'the double Gauss with walls, 512 sources' }, also: 'the settled frame costs what it did, 1.0x; the splats are built on the main thread at 40 to 100 ms per source whenever the rig or the emitters change, so one source takes 0.08 to 1.05 s against 0.03 to 0.73 s on the three reference lenses' },
  // Measured on the Nikon E 135 (lenses/nikon-e-tele-1979.135mm.json) with lens.barrel at 0.25 mm and one source at (12, 5) degrees.
  'lens.barrel.grooveDepthUm': { when: 'above 0, with orders to 6 and a waviness of 0.03 rad', frame: { x: 9.0, scene: 'the Nikon E 135, barrel at 0.3 mm' }, also: '2.2x without waviness: each wall gets 2 grooveOrders + 1 paths, every one at the cost of facet cells with waviness' },
  'draft.quality.real': { when: 'the real quality against normal', frame: { x: 7.5, scene: 'a 2x anamorphic 50mm, one source' }, also: '4.4x on the double Gauss, one source' },
};

// The cost entry of a rig path or a draft setting, or null when the setting is not listed.
function costOf(key) {
  return COSTS[key] || null;
}

// The tooltip text of a cost entry: "About Nx the frame on <scene>" or the first frame's time, with the value it holds for.
function costText(key) {
  const c = costOf(key);
  if (!c) return '';
  const parts = [];
  if (c.frame) parts.push(`About ${c.frame.x}x the frame on ${c.frame.scene}`);
  if (c.first) parts.push(`First frame about ${c.first.seconds} s against ${c.first.base} s on ${c.first.scene}`);
  return `${parts.join('; ')} (${c.when})`;
}

// The short tag shown next to a costly control, "slow", with the measured cost as its tooltip; null when the setting is not listed.
export function costTag(key) {
  const c = costOf(key);
  return c ? h('span', { class: 'cost', title: costText(key) }, 'slow') : null;
}

// A label with the cost tag of `key` in front of `text`, or the text alone when the setting is not listed.
export function costLabel(text, key) {
  const tag = costTag(key);
  return tag ? h('span', { class: 'cost-label', dataset: { text } }, tag, text) : text;
}
