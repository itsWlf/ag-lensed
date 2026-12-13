// Cache keys of the per frame playback cache (docs/RENDERING.md, Sequence playback).
// A cached frame holds five layers, each drawn by one stage of the renderer; each stage's key lists every rig field and every piece of frame data that stage reads.
// A change to the rig or the frame data invalidates exactly the stages whose key changed; everything else is a composite factor and needs no redraw.
// Pure module: no DOM, no GPU.

import { psfAtlasKey } from '../../../core/psf.js';
import { contaminationActive } from '../../../core/contamination.js';
import { drawnPrimaryGain } from '../../../core/energy.js';
import { edgeScatterActive } from '../../../core/edgescatter.js';
import { barrelGain } from '../../../core/rig.js';
import { plateEffectsOn } from '../../../core/resample.js';
import { cachedStages } from '../gpu/artifacts/registry.js';

// The cached layers, by stage name, from the artifact registry (host/web/gpu/artifacts/registry.js cachedStages).
// primary: the primary layer before the sensor stage (bloom and halation).
// ghosts: the ghost layer before the starburst and glare, with the wall paths of the barrel layer.
// plate: the loaded plate stretched over the sensor.
// starburst, glare, contamination, and edgeScatter: their own layers, drawn with the section enabled at gain 1, so their gain and on or off state are composite factors.
export const STAGES = cachedStages();

// The cached stages drawn by the ghost trace, whose fits can be provisional and whose quality rank matters.
const TRACED = new Set(cachedStages('traced'));

// The cached stages drawn at the pattern layer size.
const POST = new Set(cachedStages('post'));

// Quality ranks of a cached trace: a frame drawn at draft quality serves a draft request, a full quality frame serves both.
export const QUALITY_DRAFT = 1;
export const QUALITY_FULL = 2;
// The real quality of host/web/gpu/draft.js (no ghost culled, more wavelengths); a frame drawn at it serves every request.
export const QUALITY_REAL = 3;

// Surfaces without their coatings, the derived vertexZ, and their rim finish (edgeFinish, read only by the edge scatter): what ray geometry depends on.
function surfaceGeometry(rig) {
  return rig.lens.surfaces.map(({ coating, vertexZ, edgeFinish, ...rest }) => rest);
}

// The rig part of each stage's key for a normalized rig, as JSON strings.
// Trace geometry: the lens without coatings, its walls (lens.walls, with the walls lens.barrel derives in a normalized rig), the sensor size, resolution, position, and focus, the iris, ghosts.maxReflections and gridSize, render.wavelengths, ghostScale, and sourceSamples.
// Coatings: every surface coating, sensor.reflectance, and sensor.irCut; they change ray throughput, so both traced layers depend on them, while the field probe geometry the renderer keeps per lens state does not.
// The primary layer also depends on whether it is drawn at all (render.primary, or bloom, which reads it) and on render.primarySource.
// The ghost layer also depends on render.ghosts, ghosts.overrides (per ghost enable, gain, and tint), ghosts.minEnergy, and lens.barrel.gain, the gain its wall paths are drawn at (core/rig.js barrelGain); the exposure it was culled at is checked separately (stageValid).
// The starburst depends on the iris, the wavelengths, its falloff, size, and fieldDependent, and the lens and sensor through the focal length and the sensor size and resolution, at which it is drawn; render.ghostScale is not in its key.
// The glare kernel depends on its fraction, exponent, thetaZero, and veil, and on the lens and sensor in the same way.
// The plate layer depends on the sensor size and resolution.
// Lens contamination (rig.contamination) screens the pupil, so it joins the traced layers (the iris mask), the starburst (its texture and the dust diffraction drawn into that layer), and its own contamination layer (the dust halos, scratch streaks, and smudge and haze scatter).
// Source flicker (rig.flicker) scales every emitter's radiance by its gain at the entry's frame, so while it is enabled it joins the key of every stage that reads the emitters (primary, ghosts, starburst, glare, contamination, edgeScatter); the frame itself is the entry's.
// Edge scatter (lens.edgeFinish, core/edgescatter.js) draws into its own edgeScatter layer, so while a rim or wall has a finish its finishes, its settings (rig.edgeScatter but its gain), the iris, the wavelengths, and the coatings join the edgeScatter key.
// Sensor dust (sensor.dust) is a gain map multiplied into the rebuilt layers when a cached frame is composited, so it is in no key.
// Lens blur (rig.lensBlur) blurs the relensed plate in the primary layer in relensed mode and the plate layer otherwise, so its atlas inputs, mix, and edge join the key of that one stage while it is enabled (lensBlurStage).
// render.flareOutput sets the size the ghost and pattern layers are drawn at before they are upsampled, so it joins the ghost key and the keys of the pattern layers; render.plateEffectsOutput sets the size of the plate effects, so it joins the plate key while a plate effect is on; render.outputFilter joins each with them.
// The starburst and glare gains and enabled flags (and the glare fraction and veil) reach the primary layer through drawnPrimaryGain (core/energy.js), the gain of the disks drawn for emitters, so they join its key.
// render.exposure, sensor.bloom, sensor.halation, sensor.dust, the sensor response sections (photosite, olpf, mosaic, noise, grain, highlights), and the view gains are in no key: they are applied when a cached frame is composited, the response with the cached frame's number.
export function rigStageKeys(rig) {
  const s = rig.sensor;
  const r = rig.render;
  const surfaces = surfaceGeometry(rig);
  const sensor = [s.width, s.height, s.cols, s.rows, s.z, s.focusDistanceMm];
  const geometry = [surfaces, rig.lens.walls || null, sensor, rig.iris, rig.ghosts.maxReflections, rig.ghosts.gridSize, r.wavelengths, r.ghostScale, r.sourceSamples];
  const coating = [rig.lens.surfaces.map((x) => x.coating || null), s.reflectance, s.irCut];
  const drawsPrimary = !!r.primary || !!(s.bloom && s.bloom.enabled);
  // The scale the flare layers are drawn at and the filter that upsamples them.
  const flareOutput = [r.flareOutput ?? 1, r.outputFilter ?? 'hermite'];
  const plateOutput = plateEffectsOn(rig) ? [r.plateEffectsOutput ?? 1, r.outputFilter ?? 'hermite'] : null;
  // The pattern layers also depend on their resolution, render.patternScale and render.flareOutput.
  const layerGeometry = [surfaces, sensor, r.patternScale, flareOutput];
  const st = rig.starburst || {};
  const gl = rig.glare || {};
  // Contamination with every component off changes nothing drawn, so it joins the keys only while active.
  const dusty = !!rig.contamination && contaminationActive(rig);
  // Its gain scales the contamination layer when it is composited, so no key holds it.
  const contamination = dusty ? { ...rig.contamination, gain: 1 } : null;
  const blurStage = lensBlurStage(rig);
  const blur = blurStage ? [psfAtlasKey(rig), rig.lensBlur.mix, rig.lensBlur.edge] : null;
  const flicker = rig.flicker && rig.flicker.enabled ? rig.flicker : null;
  // Its gain scales the edgeScatter layer when it is composited, so no key holds it.
  const edge = edgeScatterActive(rig)
    ? [rig.lens.edgeFinish || 'none', rig.lens.surfaces.map((x) => x.edgeFinish || null), rig.lens.walls || null, { ...rig.edgeScatter, gain: 1 }, rig.iris, r.wavelengths, coating]
    : null;
  return {
    // The disks drawn for emitters carry drawnPrimaryGain (core/energy.js), so the starburst and glare gains and enabled flags reach the primary layer through it.
    primary: JSON.stringify(['primary', geometry, coating, contamination, drawsPrimary, r.primarySource, blurStage === 'primary' ? blur : null, flicker, drawnPrimaryGain(rig)]),
    ghosts: JSON.stringify(['ghosts', geometry, coating, contamination, !!r.ghosts, rig.ghosts.overrides || {}, rig.ghosts.minEnergy, rig.ghosts.culledGridSize, rig.ghosts.cullFadeStops, rig.ghosts.cellPixels, rig.ghosts.edgeDiffraction, barrelGain(rig.lens), flicker, flareOutput]),
    // In relensed mode the plate layer holds the plate warped through the lens's distort maps, so it also reads the lens geometry and the sensor.
    plate: JSON.stringify(['plate', s.width, s.height, s.cols, s.rows, blurStage === 'plate' ? blur : null, r.primarySource === 'relensed' ? [surfaces, sensor] : null, plateOutput]),
    starburst: JSON.stringify(['starburst', layerGeometry, rig.iris, r.wavelengths, st.falloff, st.size, !!st.fieldDependent, contamination, flicker]),
    glare: JSON.stringify(['glare', layerGeometry, gl.fraction, gl.exponent, gl.thetaZero, gl.veil, flicker]),
    // The contamination scatter (halos, scratch streaks, smudge and haze) reads the iris and the wavelengths, and the starburst's size and falloff set the window the halos and streaks leave to the starburst texture; its gain is applied when the layer is composited.
    contamination: JSON.stringify(['contamination', dusty ? layerGeometry : null, contamination, dusty ? [rig.iris, r.wavelengths, st.enabled ? [st.size, st.falloff] : null] : null, flicker]),
    edgeScatter: JSON.stringify(['edgeScatter', edge ? layerGeometry : null, edge, edge ? flicker : null]),
  };
}

// The cached stage the lens blur of a normalized rig changes: "plate", since the cached plate layer holds the plate in every mode (relensed as well), or null when lensBlur is off.
// Emitter disks are traced through the direct path and are never blurred.
export function lensBlurStage(rig) {
  if (!rig.lensBlur || !rig.lensBlur.enabled) return null;
  return 'plate';
}

// The provisional flag a capture result gives one stage record: the traced layers are provisional when a ghost was placed from a probe that had not arrived, and the stage named by result.blurPending when it was drawn before its lens blur atlas arrived.
// The starburst is provisional when it stood in for a field dependent pattern that had not arrived (result.starburstPending).
export function stageProvisional(name, result) {
  if (result.blurPending && result.blurPending === name) return true;
  if (name === 'starburst' && result.starburstPending) return true;
  return TRACED.has(name) && !!result.provisional;
}

// 32 bit FNV-1a hash of a string, as 8 hex digits.
function hashString(text) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, '0');
}

// Key of a frame's emitter list: a hash of every field of every emitter, with the list length.
// Two lists with the same key draw the same frame.
export function emitterKey(emitters) {
  const list = Array.isArray(emitters) ? emitters : [];
  const text = JSON.stringify(list);
  return `${list.length}:${text.length}:${hashString(text)}`;
}

// Full key of each stage for one frame: the rig part plus the frame data the stage reads.
// source is {emitterKey, plateId}: plateId names the frame's plate (null without one).
// The plate layer reads only the plate; the starburst and glare read only the emitters; the traced layers read both, since extended emitters of the plate trace its own pixels and the relensed primary layer warps it.
export function frameStageKeys(rigKeys, source) {
  const em = source.emitterKey;
  const plate = source.plateId === null || source.plateId === undefined ? '-' : String(source.plateId);
  return {
    primary: `${rigKeys.primary}|${em}|${plate}`,
    ghosts: `${rigKeys.ghosts}|${em}|${plate}`,
    plate: `${rigKeys.plate}|${plate}`,
    starburst: `${rigKeys.starburst}|${em}`,
    glare: `${rigKeys.glare}|${em}`,
    contamination: `${rigKeys.contamination}|${em}`,
    edgeScatter: `${rigKeys.edgeScatter}|${em}`,
  };
}

// The size [cols, rows] a cached stage's layer has under layer sizes {layerSize, ghostLayerSize, patternLayerSize} (the renderer's stats or layerSizes).
// The ghost layer has the ghost layer size, the post layers the pattern layer size, and the primary and plate layers the sensor layer size.
export function stageSize(name, sizes) {
  if (name === 'ghosts') return sizes.ghostLayerSize;
  if (POST.has(name)) return sizes.patternLayerSize || sizes.layerSize;
  return sizes.layerSize;
}

// True when a stage record was drawn at the size the stage has under layer sizes `sizes`.
export function sizeMatches(name, record, sizes) {
  const a = record && record.size;
  const b = stageSize(name, sizes);
  return Array.isArray(a) && Array.isArray(b) && a[0] === b[0] && a[1] === b[1];
}

// True when a cached stage record serves a request.
// record is {key, quality, provisional, cullExposure, size} as stored by the cache, or undefined; size is the [cols, rows] its layer was drawn at.
// want is {keys (frameStageKeys), quality (a rank), exposure (render.exposure), minEnergy (ghosts.minEnergy), sizes}, with sizes the layer sizes the request draws at ({layerSize, ghostLayerSize, patternLayerSize}) or null when they are not known.
// A record drawn at another size than the request draws the stage at is missing.
// The traced stages need a quality rank at least the requested one, and no stage may be provisional (stageProvisional).
// The ghost layer culled with ghosts.minEnergy above 0 at exposure E lacks the ghosts that pass at a higher exposure, so it serves exposures up to E only.
export function stageValid(name, record, want) {
  if (!record || record.key !== want.keys[name]) return false;
  if (record.provisional) return false;
  if (want.sizes && !sizeMatches(name, record, want.sizes)) return false;
  if (TRACED.has(name)) {
    if (!(record.quality >= want.quality)) return false;
  }
  if (name === 'ghosts' && want.minEnergy > 0 && want.exposure > record.cullExposure + 1e-9) return false;
  return true;
}

// The stages a cached frame must draw again to serve a request, as a Set; all of STAGES for a frame not in the cache.
// stages is the entry's {name: record} map, or null.
export function missingStages(stages, want) {
  const out = new Set();
  for (const name of STAGES) if (!stageValid(name, stages ? stages[name] : undefined, want)) out.add(name);
  return out;
}

// The quality rank of draft settings (host/web/gpu/draft.js) or null for full quality.
export function qualityRank(draft) {
  if (!draft) return QUALITY_FULL;
  return draft.quality === 'real' ? QUALITY_REAL : QUALITY_DRAFT;
}
