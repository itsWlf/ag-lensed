// What the sources pane shows and emits in a host window (the app opened with ?link=, docs/SCENE.md Host links).
// The host's node has one Sources choice, link.sources: "plate", "3d", "manual", or "plate3d" (the plate and the 3D scene together); the inputs are whatever is plugged into the node, so the pane offers no file inputs.
// Pure functions, no DOM: tests/hostsources.test.js runs them in Node.

import { platePixelEmitter, fieldPosition, imageScale } from '../../../core/sources.js';
import { normalizeRig } from '../../../core/rig.js';
import { chiefRayImage, imageDirection } from '../../../core/starburst.js';
import { SOURCE_CHOICES, readsPlate, readsScene, modeChoice, choiceSources } from './sourceChoice.js';

const DEG = Math.PI / 180;

export const HOST_SOURCES = SOURCE_CHOICES;

// The manual source of a host's pixel: {xDeg, yDeg, sizeDeg}, the angles and angular radius of the emitter the host's plugin makes of a disk of sizePx pixels around continuous pixel (col, row) of its frame of cols by rows pixels.
// The direction is the one whose direct path image lands on the pixel (imageDirection in core/starburst.js, image_direction in lensed-pack), and the angular radius that of platePixelEmitter in core/sources.js, as lensed-session's add_manual_source makes them.
// A sizePx of 0 or less gives no sizeDeg.
export function hostManualFromPixels(rig, { col, row, cols, rows, sizePx }) {
  const r = normalizeRig(rig);
  const e = platePixelEmitter(r, cols, rows, col, row, sizePx > 0 ? sizePx : 1, [0, 0, 0]);
  const dir = imageDirection(r, (0.5 - col / cols) * r.sensor.width, (row / rows - 0.5) * r.sensor.height);
  const manual = { xDeg: Math.atan2(dir[0], -dir[2]) / DEG, yDeg: Math.atan2(dir[1], -dir[2]) / DEG };
  if (sizePx > 0) manual.sizeDeg = e.angularRadius / DEG;
  return manual;
}

// The host's pixels of a manual source {xDeg, yDeg, sizeDeg}, the inverse of hostManualFromPixels: {col, row, sizePx} on a frame of cols by rows pixels, or null without an image point.
// The pixel is the direct path image of the direction (chiefRayImage in core/starburst.js), else its image at the image scale (fieldPosition and imageScale in core/sources.js).
export function hostManualToPixels(rig, manual, cols, rows) {
  const r = normalizeRig(rig);
  const tx = Math.tan(manual.xDeg * DEG);
  const ty = Math.tan(manual.yDeg * DEG);
  const l = Math.hypot(tx, ty, 1);
  const dir = [tx / l, ty / l, -1 / l];
  let point = null;
  const hit = chiefRayImage(r, { dir, distanceMm: r.sources.assumedDistanceMm });
  if (hit && Number.isFinite(hit.x) && Number.isFinite(hit.y)) point = [hit.x, hit.y];
  else {
    const [across, down] = imageScale(r, r.sources.assumedDistanceMm);
    point = fieldPosition(dir, r, down, across).sensor;
  }
  if (!point || !point.every(Number.isFinite)) return null;
  const col = (0.5 - point[0] / r.sensor.width) * cols;
  const row = (0.5 + point[1] / r.sensor.height) * rows;
  // The angular radius of a disk is its radius in pixels times that of a disk of one pixel there.
  const one = platePixelEmitter(r, cols, rows, col, row, 1, [0, 0, 0]).angularRadius;
  return { col, row, sizePx: (manual.sizeDeg * DEG) / one };
}

// Whether a Sources choice takes sources from the plate, and whether it takes the lights of the 3D scene (sourceChoice.js).
export const hostReadsPlate = readsPlate;
export const hostReadsScene = readsScene;

// The node's Sources choice from a link block, or null outside a host window.
// A link without a sources field (a host written before it existed) is taken as "plate".
export function hostSourceKind(link) {
  if (!link) return null;
  const value = String(link.sources ?? '').toLowerCase();
  return HOST_SOURCES.includes(value) ? value : 'plate';
}

// The rig's sources.mode for a Sources choice, or null when the choice leaves it as it is.
export function hostRigMode(kind) {
  if (kind === 'plate' || kind === 'plate3d') return 'luminance';
  if (kind === '3d') return 'usd';
  return null;
}

// Which parts of the sources pane a Sources choice shows, and whether the plate is extracted.
// kind null is the standalone app: its Input section, Detection, and manual source, with nothing hidden.
export function hostBlock(kind) {
  if (!kind) return { input: true, host: false, detection: true, manual: true, lights: false, extractPlate: true };
  return { input: false, host: true, detection: hostReadsPlate(kind), manual: kind === 'manual' || hostReadsPlate(kind), lights: hostReadsScene(kind), extractPlate: hostReadsPlate(kind) };
}

// The emitters a pane emits: in the standalone app, the sources of the rig's Sources choice (sources.mode, modeChoice in sourceChoice.js) when the input's sources are on, and the manual source when it is on.
// In a host window, only the node's Sources choice: the plate's sources, with the sources the node's tracker carries off the plate at the linked frame (link.carried) and the manual source when it is on, the 3D scene's lights, or the manual source.
// Plate + 3D gives the plate's sources and the scene's lights without the plate sources within radiusDeg (sources.track.matchRadiusDeg) beyond a scene light's disk, as the engine does (core/sources.js mergeSceneSources).
// `input` is the plate's sources, `usd` the lights of the host's 3D scene or of the open USD stage, and `mode` the rig's sources.mode, read in the standalone app only.
// `manual` is the manual source's emitter, or a list of the emitters of every manual source that is on; manualOn says whether they are emitted.
export function emittedSources(kind, { input = [], usd = [], manual = null, plateOn = true, manualOn = false, enabled = true, carried = [], radiusDeg = 1, mode = 'luminance' } = {}) {
  const list = [];
  const manuals = !manualOn || !manual ? [] : Array.isArray(manual) ? manual : [manual];
  // The Sources switch (scene emitters.enabled) off emits nothing.
  if (!enabled) return list;
  if (!kind) {
    if (plateOn) list.push(...choiceSources(modeChoice(mode), input, usd, radiusDeg));
    list.push(...manuals);
  } else if (kind === 'manual') {
    list.push(...manuals);
  } else {
    list.push(...choiceSources(kind, readsPlate(kind) ? [...input, ...carried] : input, usd, radiusDeg));
    // A plate node may add its manual source to the plate's sources (the Nuke node's Add manual source).
    if (readsPlate(kind)) list.push(...manuals);
  }
  return list;
}

// The light rows of a host's scene lights (link.sceneLights), each with the rig's choice for it (sources.usd.lights, {lightPath: {enabled, gain}}).
// A light missing from the selection is on at gain 1, as in the sidecar's emitters_from_lights.
// `geometry` marks a mesh light or a mesh or xform source, placed by its shape, subset, and radius, and `subsets` lists a mesh's GeomSubsets.
export function hostLightRows(sceneLights, selection = {}) {
  const lights = Array.isArray(sceneLights?.lights) ? sceneLights.lights : [];
  return lights.map((light) => {
    const choice = selection?.[light.path] || {};
    return {
      path: String(light.path ?? ''),
      type: String(light.type ?? ''),
      enabled: choice.enabled !== false,
      gain: typeof choice.gain === 'number' ? choice.gain : 1,
      geometry: !!light.isGeometryLight || light.type === 'GeometrySource',
      subsets: Array.isArray(light.subsets) ? light.subsets.map(String) : [],
    };
  });
}

// The body of POST /api/usd/emitters for a host's scene lights: the stage is not read.
export function hostUsdBody(sceneLights, rig) {
  const usd = rig?.sources?.usd || {};
  return { scene: sceneLights, rig, lights: usd.lights || {}, includeDome: !!usd.includeDome };
}

// The rig fields the light mapping reads (sidecar sources.emitters_from_lights), and the lens, whose entrance pupil the client moves the emitters to (io/sidecar.js atPupil): a change to any of them asks for the emitters again.
// The lens is part of the key, so a newly loaded lens places the emitters at its own pupil.
export function hostUsdKey(rig) {
  const s = rig?.sources || {};
  const surfaces = (rig?.lens?.surfaces || []).map(({ coating, ...geometry }) => geometry);
  return JSON.stringify([s.usd?.lights || {}, !!s.usd?.includeDome, s.assumedDistanceMm, s.maxEmitters, rig?.camera || null, rig?.render?.colorspace ?? null, surfaces]);
}

// The status line text for a /api/usd/emitters response, the same in the standalone USD flow and a host window.
export function usdSummary(res) {
  const emitters = res?.emitters || [];
  const skipped = res?.skipped || [];
  const parts = [`Extracted ${emitters.length} emitters from ${res?.lights ?? 0} lights`];
  if (skipped.length) parts.push(`${skipped.length} skipped (${[...new Set(skipped.map((s) => s.reason))].join(', ')})`);
  return parts.join(', ');
}

// The reason each skipped light gave no emitter, by light path.
export function skippedReasons(res) {
  const out = {};
  for (const s of res?.skipped || []) out[s.path] = s.reason;
  return out;
}

// The title of the host block: "From Nuke Lensed1".
export function hostTitle(host, node) {
  return ['From', host || 'the host', node].filter(Boolean).join(' ');
}
