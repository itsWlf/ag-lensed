// Sequence export with the browser engine, which the Render dialog runs for a frame range (renderPanel.js).
// For each frame of the current sequence's frame range, it steps app.js to that frame, so the sources pane's own extraction and tracking run with tracker state carried frame to frame (docs/TRACKING.md).
// It then renders the beauty frame and a layered EXR and writes both through the sidecar.
// Progress goes to onProgress; a cancel stops it between frames, and frames already written stay on disk.
// Frames are reached with jobs.js gotoFrame, which awaits app.setFrame when that returns a promise and otherwise waits for the 'emitters' notifications to go quiet for a short settle period.
// The layered EXR holds primary, ghosts (the sum of every enabled ghost), and the enabled artifact layers (starburst, glare, bloom, halation), all drawn in one render (renderer.js renderLayers).
// It does not break ghosts out individually; jobs.js runRender does that for any frame range.
// The beauty frame is the composite of the same render.
// This job's renderer has no plate, so the primary layer holds the emitter disks.

import { createRenderer, requestRendererDevice } from '../gpu/renderer.js';
import { postLayers, joinPath, rigMetadata } from './exr.js';
import { slug, gotoFrame } from './jobs.js';
import { sumLayerNames } from '../gpu/artifacts/registry.js';

let devicePromise = null;
let renderer = null;

function device() {
  if (!devicePromise) {
    devicePromise = requestRendererDevice().catch((err) => {
      devicePromise = null;
      throw err;
    });
  }
  return devicePromise;
}

async function sequenceRenderer() {
  if (!renderer) renderer = createRenderer(await device(), null);
  return renderer;
}

// Parses an output path pattern into {prefix, ext, padding}: prefix keeps its trailing "." or "_" separator.
// Accepts a printf frame token (%04d, %4d, %d) or one or more "#" characters, as host/py/lensed_host/sequence.py does for reading sequences on disk.
const PRINTF = /^(.*[._])%(0?)(\d*)d(\.[^._/\\]+)$/;
const HASH = /^(.*[._])(#+)(\.[^._/\\]+)$/;

export function parsePattern(pattern) {
  const p = String(pattern || '').trim().replace(/\\/g, '/');
  let m = PRINTF.exec(p);
  if (m) return { prefix: m[1], ext: m[4], padding: m[2] && m[3] ? Number(m[3]) : 0 };
  m = HASH.exec(p);
  if (m) return { prefix: m[1], ext: m[3], padding: m[2].length };
  throw new Error(`output pattern needs a frame token before the extension, such as shot.%04d.exr or shot.####.exr (got "${pattern}")`);
}

export function formatFrame(frame, padding) {
  const s = String(Math.trunc(frame));
  return padding ? s.padStart(padding, '0') : s;
}

// The beauty and layered EXR paths of one frame; the layered file gets "_layers" appended to the prefix's stem.
function framePaths(parsed, frame) {
  const digits = formatFrame(frame, parsed.padding);
  const layerPrefix = parsed.prefix.replace(/([._])$/, '_layers$1');
  return { beauty: `${parsed.prefix}${digits}${parsed.ext}`, layers: `${layerPrefix}${digits}${parsed.ext}` };
}

// A copy of rig with the primary image and the ghosts switched on, so the layers sum to the beauty frame.
function layerRig(rig) {
  const v = structuredClone(rig);
  v.render.primary = true;
  v.render.ghosts = true;
  return v;
}

// Layers of the layered EXR: the layers that sum to the beauty frame, in the registry's EXR order.
const LAYERS = sumLayerNames();

// Renders one frame's layers once and returns {width, height, layers: [{name, width, height, data}], beauty}, with float32 data at each layer's own size.
async function renderFrameLayers(r, rig, emitters) {
  r.setRig(layerRig(rig));
  r.setEmitters(emitters);
  const img = await r.renderLayers({ beauty: true, ...Object.fromEntries(LAYERS.map((k) => [k, true])) });
  const byKey = new Map(img.layers.map((l) => [l.key, l]));
  const layers = LAYERS.filter((k) => byKey.has(k)).map((k) => {
    const l = byKey.get(k);
    return { name: k, width: l.width, height: l.height, data: l.data };
  });
  const b = byKey.get('beauty');
  return { width: img.width, height: img.height, layers, beauty: { name: '', width: b.width, height: b.height, data: b.data } };
}

// Exports the beauty EXR and the layered EXR of every frame in [first, last] of app.sequence, through the sidecar.
// `pattern` is an output path pattern with a frame token (parsePattern); `dir` (optional) is joined in front of it.
// `isCancelled()` is polled between frames (and once after each frame's gotoFrame wait); the Render dialog's Cancel and Escape set it.
// Resolves with {written: [{frame, beauty, layers}], cancelled, seconds}.
export async function exportSequence(app, { dir = '', pattern, first, last, onProgress = () => {}, isCancelled = () => false } = {}) {
  if (!app.sequence) throw new Error('no sequence is loaded; open one in the sources pane first');
  if (!app.rig || app.error) throw new Error('export needs a valid rig');
  const parsed = parsePattern(joinPath(dir, pattern));
  const frames = app.sequence.frames.filter((f) => f >= first && f <= last);
  if (!frames.length) throw new Error(`no frames of the sequence fall in [${first}, ${last}]`);
  const r = await sequenceRenderer();
  const t0 = performance.now();
  const written = [];
  let cancelled = false;
  for (let i = 0; i < frames.length; i++) {
    if (isCancelled()) { cancelled = true; break; }
    const f = frames[i];
    onProgress(`frame ${f} (${i + 1} of ${frames.length}): waiting for emitters`);
    await gotoFrame(app, f);
    if (isCancelled()) { cancelled = true; break; }
    const rig = structuredClone(app.rig);
    const emitters = app.emitters.slice();
    const { beauty: beautyPath, layers: layersPath } = framePaths(parsed, f);
    onProgress(`frame ${f} (${i + 1} of ${frames.length}): rendering ${emitters.length} emitters`);
    const tf = performance.now();
    const { width, height, layers, beauty } = await renderFrameLayers(r, rig, emitters);
    const meta = {
      ...rigMetadata(app.doc),
      'lensed:sequenceFrame': f,
      'lensed:sequenceName': app.sequence.name || '',
      'lensed:sequenceEmitters': emitters.length,
      'lensed:colorSpace': 'linear Rec. 709, before exposure',
    };
    onProgress(`frame ${f} (${i + 1} of ${frames.length}): writing ${layersPath}`);
    await postLayers(layersPath, { width, height, half: false, layers, metadata: { ...meta, 'lensed:layers': layers.map((l) => l.name).join(',') } });
    onProgress(`frame ${f} (${i + 1} of ${frames.length}): writing ${beautyPath}`);
    await postLayers(beautyPath, { width, height, half: false, layers: [beauty], metadata: meta });
    const secs = (performance.now() - tf) / 1000;
    written.push({ frame: f, beauty: beautyPath, layers: layersPath, seconds: secs, emitters: emitters.length });
    onProgress(`frame ${f} (${i + 1} of ${frames.length}) done in ${secs.toFixed(1)} s`);
  }
  return { written, cancelled, seconds: (performance.now() - t0) / 1000 };
}
