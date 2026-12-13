// Draft quality for interactive previews: a view setting of the viewport, never part of the rig.
// The renderer applies it with setDraft (host/web/gpu/renderer.js), and the native viewport takes the settings with its scene; both draft the rig with lensed_pack::draft (engine/lensed-pack/src/draft.rs), and exports always render at full quality.
// Pure module.

// Default draft settings.
// quality: "fast" (every frame at the draft settings), "normal" (draft as `mode` says), or "real" (every frame, and every export, with ghosts.minEnergy 0, so no ghost is culled or drawn coarse, render.wavelengths at least realWavelengths, and starburst.fieldDependent on).
// mode: "off" (always full quality), "interactive" (draft while the rig or the emitters keep changing, full quality idleMs after the last change), or "always"; read in the normal quality.
// gridSize: largest ghosts.gridSize in draft.
// culledGridSize: largest ghosts.culledGridSize in draft.
// wavelengths: largest render.wavelengths of the ghost and direct path trace in draft; the starburst texture keeps the rig's own.
// resolution: scale of sensor.cols and sensor.rows in draft, in (0, 1].
// patternScale: largest render.patternScale in draft, the pattern layer's resolution relative to the sensor.
// ghostScale: largest render.ghostScale in draft, the ghost layer's resolution relative to the sensor.
// idleMs: time without a change after which the interactive mode draws full quality.
// realWavelengths: smallest render.wavelengths in the real quality.
export const DRAFT_DEFAULTS = Object.freeze({ quality: 'normal', mode: 'interactive', gridSize: 16, culledGridSize: 4, wavelengths: 3, resolution: 0.5, patternScale: 0.25, ghostScale: 0.125, idleMs: 300, realWavelengths: 13 });

export const DRAFT_MODES = ['off', 'interactive', 'always'];
export const QUALITIES = ['fast', 'normal', 'real'];

// Returns draft settings with every field valid, taking defaults for missing or invalid fields.
export function draftSettings(value) {
  const v = value && typeof value === 'object' ? value : {};
  const d = DRAFT_DEFAULTS;
  const int = (x, lo, fallback) => (Number.isInteger(x) && x >= lo ? x : fallback);
  return {
    quality: QUALITIES.includes(v.quality) ? v.quality : d.quality,
    mode: DRAFT_MODES.includes(v.mode) ? v.mode : d.mode,
    gridSize: int(v.gridSize, 2, d.gridSize),
    culledGridSize: Number.isInteger(v.culledGridSize) && (v.culledGridSize === 0 || v.culledGridSize >= 2) ? v.culledGridSize : d.culledGridSize,
    wavelengths: int(v.wavelengths, 1, d.wavelengths),
    resolution: typeof v.resolution === 'number' && v.resolution > 0 && v.resolution <= 1 ? v.resolution : d.resolution,
    patternScale: typeof v.patternScale === 'number' && v.patternScale >= 1 / 16 && v.patternScale <= 1 ? v.patternScale : d.patternScale,
    ghostScale: typeof v.ghostScale === 'number' && v.ghostScale >= 1 / 16 && v.ghostScale <= 1 ? v.ghostScale : d.ghostScale,
    idleMs: typeof v.idleMs === 'number' && v.idleMs >= 0 ? v.idleMs : d.idleMs,
    realWavelengths: int(v.realWavelengths, 1, d.realWavelengths),
  };
}

// True when settings stand for the real quality, which the engine applies with real_rig rather than draft_rig (engine/lensed-pack/src/draft.rs).
export function isReal(settings) {
  return !!settings && settings.quality === 'real';
}

// The rig without the fields only the finishing stages and the composite read, as a string: the flare tint, the sensor dust and response sections, the bloom and halation sections other than their switches, and render.exposure when `exposure` is false.
// A rig edit that leaves it the same draws the finishing stages alone from the layer cache (docs/RENDERING.md, Stage order and the layer cache), so the viewport starts no draft period for it.
export function upstreamKey(rig, exposure = true) {
  const { flareTint, ...render } = rig.render || {};
  if (!exposure) delete render.exposure;
  const { dust, photosite, olpf, mosaic, noise, grain, highlights, bloom, halation, ...sensor } = rig.sensor || {};
  return JSON.stringify({ ...rig, render, sensor: { ...sensor, bloom: bloom?.enabled, halation: halation?.enabled } });
}
