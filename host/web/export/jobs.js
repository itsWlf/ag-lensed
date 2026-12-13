// Export jobs: STMaps, per ghost layers, the beauty frame, and runRender, written as EXRs through the sidecar.
// Exports run on their own renderer, so the viewport's state is never touched; the device is that of requestRendererDevice (host/web/gpu/renderer.js), which the STMap generator runs on as well.
// Every frame is drawn once by the renderer's renderLayers, which reads back all requested layers in one command buffer.
// Layers travel at their own size (the combined and per ghost layers at render.ghostScale, every other layer at the sensor size) and the sidecar upsamples the smaller ones bilinearly as the composite does.
// The jobs other than runRender take the normalized rig and the rig document from the app and report progress through onProgress(message).
// Inside the desktop shell runRender draws and writes with the shell's native engine instead (host/web/io/native.js renderNative); the viewport keeps the WebGPU engine.

import {
  stmap as cpuStmap, STMAP_LAMBDA_NM, CHROMATIC_LAMBDAS_NM, CHROMATIC_LAYERS, STMAP_EFL_LAMBDA_NM, INVALID_UV, stmapSetup,
} from '../../../core/stmap.js';
import { createStmapGenerator } from '../gpu/stmap.js';
import { createRenderer, requestRendererDevice } from '../gpu/renderer.js';
import { plateImage } from '../gpu/plate.js';
import { postLayers, writeLayers, joinPath, rigMetadata } from './exr.js';
import { exrOrder, dropWhenBlack, exportRequests } from '../gpu/artifacts/registry.js';
import { isNative, renderNative } from '../io/native.js';
import { sidecar } from '../io/sidecar.js';
import { defaultScene } from '../../../core/scene.js';

// Quiet period after the last 'emitters' notification that counts as extraction finished, used when app.setFrame does not return a promise.
const SETTLE_MS = 300;
const FRAME_TIMEOUT_MS = 180000;

let devicePromise = null;
let generator = null;
let renderer = null;
let rendererPlate;

function device() {
  if (!devicePromise) {
    devicePromise = requestRendererDevice().catch((err) => {
      devicePromise = null;
      throw err;
    });
  }
  return devicePromise;
}

async function stmapGenerator() {
  if (!generator) generator = createStmapGenerator(await device());
  return generator;
}

// Returns the export renderer with the app's plate (or none) uploaded; the plate is always its own layer, and is also the primary layer when render.primarySource is relensed.
// The plate is uploaded again only when the app's plate object changes.
async function exportRenderer(plate = null, onProgress = () => {}) {
  if (!renderer) renderer = createRenderer(await device(), null);
  if (plate !== rendererPlate) {
    if (plate && plate.kind === 'exr') onProgress(`Reading ${plate.name} for the primary layer`);
    renderer.setPlate(await plateImage(plate));
    rendererPlate = plate;
  }
  return renderer;
}

// File name stem from the rig name.
export function slug(name) {
  return String(name || 'rig').trim().replace(/[^\w.-]+/g, '_') || 'rig';
}

// Layer name of a ghost: ghost_ plus the ghost id with its hyphen replaced, since Nuke layer names allow only letters, digits, and underscores.
function ghostLayerName(id) {
  return 'ghost_' + String(id).replace(/[^A-Za-z0-9_]/g, '_');
}

// Output file names of each export kind, for the dialog and the jobs.
function exportFiles(kind, name) {
  const s = slug(name);
  if (kind === 'stmap') return [`${s}_stmap_distort.exr`, `${s}_stmap_undistort.exr`];
  if (kind === 'stmapChromatic') return [`${s}_stmap_chromatic_distort.exr`, `${s}_stmap_chromatic_undistort.exr`];
  if (kind === 'ghosts') return [`${s}_ghosts.exr`];
  if (kind === 'beauty') return [`${s}_beauty.exr`];
  throw new Error(`unknown export ${kind}`);
}

// Computes one map on the GPU, or on the CPU when WebGPU is unavailable.
async function computeMap(rig, kind, lambdaNm, onProgress) {
  try {
    const gen = await stmapGenerator();
    return await gen.run(rig, { kind, lambdaNm });
  } catch (err) {
    if (err && err.name !== 'WebGPUUnavailableError') throw err;
    onProgress(`WebGPU unavailable, computing the ${kind} map on the CPU`);
    return cpuStmap(rig, { kind, lambdaNm });
  }
}

function mapRange(maps) {
  let lo = Infinity;
  let hi = -Infinity;
  for (const m of maps) {
    for (let i = 0; i < m.data.length; i += 3) {
      for (let c = 0; c < 2; c++) {
        const v = m.data[i + c];
        if (v === INVALID_UV) continue;
        if (v < lo) lo = v;
        if (v > hi) hi = v;
      }
    }
  }
  return [lo, hi];
}

// Writes the distort and undistort STMaps.
// Mono: bare R, G, B at STMAP_LAMBDA_NM.
// Chromatic: layers red, green, blue at CHROMATIC_LAMBDAS_NM, each with R, G, B.
// Resolves with [{path, file, width, height, invalid, range}], file being the absolute path the sidecar wrote.
export async function exportStmaps(rig, doc, { dir, chromatic = false, onProgress = () => {} }) {
  const setup = stmapSetup(rig);
  const lambdas = chromatic ? CHROMATIC_LAMBDAS_NM : [STMAP_LAMBDA_NM];
  const names = exportFiles(chromatic ? 'stmapChromatic' : 'stmap', doc?.name);
  const results = [];
  const kinds = ['distort', 'undistort'];
  for (let k = 0; k < kinds.length; k++) {
    const kind = kinds[k];
    const maps = [];
    for (const lambdaNm of lambdas) {
      onProgress(`STMap ${kind} at ${lambdaNm} nm (${maps.length + 1 + k * lambdas.length} of ${lambdas.length * 2})`);
      maps.push(await computeMap(rig, kind, lambdaNm, onProgress));
    }
    const { width, height } = maps[0];
    const layers = maps.map((m, i) => ({ name: chromatic ? CHROMATIC_LAYERS[i] : '', data: m.data }));
    const metadata = {
      ...rigMetadata(doc),
      'lensed:stmap': kind,
      'lensed:stmapWavelengths': lambdas.join(','),
      'lensed:stmapEfl': setup.efl,
      'lensed:stmapEflWavelength': STMAP_EFL_LAMBDA_NM,
      'lensed:stmapConvention': `R = u, G = v, B = 0; u = 0 left, 1 right; v = 0 bottom, 1 top (Nuke); invalid pixels hold ${INVALID_UV}`,
    };
    const path = joinPath(dir, names[k]);
    onProgress(`Writing ${path}`);
    const res = await writeLayers(path, width, height, layers, metadata);
    results.push({ path, file: (res && res.path) || path, width, height, invalid: maps.reduce((a, m) => a + m.invalid, 0), range: mapRange(maps) });
  }
  return results;
}

// The rig a render draws: app.rig with the quick panel's Mix gains folded in (panes/layers.js renderRig), without its solo or the plate row.
// The primary row's gain has no rig field and is not carried.
export function mixRig(app) {
  return app.layers?.renderRig ? app.layers.renderRig(app.rig) : app.rig;
}

// The rig document the native render draws: app.doc with the Mix gains folded in (panes/layers.js renderDoc).
export function mixDoc(app) {
  return app.layers?.renderDoc ? app.layers.renderDoc(app.doc) : app.doc;
}

// A copy of rig with the primary image and the ghosts switched on, so the layers sum to the beauty frame, and render.ghostScale set when ghostScale is a number.
function exportRig(rig, ghostScale) {
  const v = structuredClone(rig);
  v.render.primary = true;
  v.render.ghosts = true;
  if (Number.isFinite(ghostScale)) v.render.ghostScale = ghostScale;
  return v;
}

// Draws one frame with the export renderer and reads back the requested layers (renderer.js renderLayers).
// request.frame is the frame number of the sensor response noise and grain.
async function renderFrame(r, rig, emitters, request) {
  r.setRig(rig);
  r.setEmitters(emitters);
  return r.renderLayers(request);
}

// EXR layer name of a renderLayers layer: "" for the beauty frame, ghost_<id> for a ghost, its key otherwise.
function layerName(l) {
  if (l.key === 'beauty') return '';
  return l.key === 'ghost' ? ghostLayerName(l.id) : l.key;
}

// Order of the layers in a layered EXR, from the artifact registry; the ghost_<id> layers keep the rig's ghost order.
const LAYER_ORDER = exrOrder();

function ordered(layers) {
  return layers.slice().sort((a, b) => LAYER_ORDER.indexOf(a.key) - LAYER_ORDER.indexOf(b.key));
}

// Writes the beauty frame: the primary image plus every enabled ghost, linear Rec. 709 before exposure, as bare R, G, B.
// The viewport's isolation is a view setting and is not applied.
// `plate` is the app's plate; the beauty frame never includes it, since the plate is always its own layer and never summed into the beauty frame.
// With a sensor response section on, the beauty frame is the response image, which includes the plate; `frame` is the frame number of its noise and grain.
export async function exportBeauty(rig, doc, emitters, { dir, onProgress = () => {}, plate = null, frame = 1 }) {
  const r = await exportRenderer(plate, onProgress);
  onProgress('Rendering the beauty frame');
  const img = await renderFrame(r, structuredClone(rig), emitters, { beauty: true, frame });
  const beauty = img.layers.find((l) => l.key === 'beauty');
  const path = joinPath(dir, exportFiles('beauty', doc?.name)[0]);
  onProgress(`Writing ${path}`);
  await postLayers(path, {
    width: img.width, height: img.height, half: false,
    layers: [{ name: '', width: beauty.width, height: beauty.height, data: beauty.data }],
    metadata: { ...rigMetadata(doc), 'lensed:colorSpace': 'linear Rec. 709, before exposure' },
  });
  return [{ path, width: img.width, height: img.height }];
}

// Writes one multi layer EXR: primary, ghosts (every enabled ghost, sensor reflection ghosts included), starburst, glare, bloom, halation, plate when a plate is loaded, and ghost_<id> for each enabled ghost, each with R, G, B.
// primary is the primary layer of render.primarySource: nothing, the relensed plate, or the emitter disks, plus the disks of emitters without plate pixels.
// plate is the loaded plate scaled to the sensor, unlensed; it is a reference layer and not part of the sum.
// The glare layer holds the halos and the uniform veil.
// The layers then sum to the beauty frame: primary + ghosts + starburst + glare + bloom + halation, times the dust gain map when sensor dust is on, and ghosts is the sum of the ghost_<id> layers.
// dust is the sensor dust gain map (engine/lensed-pack/src/stages/sensor_dust.rs) in all three channels, for applying to the plate or other layers.
// With a sensor response section on, the beauty frame is the response image, and (plate + primary + ghosts + starburst + glare + bloom + halation) times the dust gain map, plus response + noise + grain, sum to it (in relensed mode without the plate); `frame` is the frame number of the noise and grain.
// The frame is drawn once, with render.primary and render.ghosts switched on.
// Optional layers and ghost layers that come out black for the current emitters are left out to keep the file small, and the black ghosts' ids are listed in the metadata.
// Ghosts that draw no mesh for the current emitters (culled by ghosts.minEnergy or off the sensor) are left out and not listed.
// Resolves with [{path, width, height, layers, empty}].
export async function exportGhostLayers(rig, doc, emitters, { dir, onProgress = () => {}, plate = null, frame = 1 }) {
  const r = await exportRenderer(plate, onProgress);
  onProgress('Rendering the layers');
  const img = await renderFrame(r, exportRig(rig), emitters, {
    ...Object.fromEntries(exportRequests().map((r) => [r.key, true])), perGhost: 'all', frame,
  });
  const dropped = dropWhenBlack();
  const kept = img.layers.filter((l) => l.data && !(l.empty && dropped.has(l.key)));
  const empty = img.layers.filter((l) => l.key === 'ghost' && l.data && l.empty).map((l) => l.id);
  const live = kept.filter((l) => l.key === 'ghost').map((l) => l.id);
  const layers = ordered(kept).map((l) => ({ name: layerName(l), width: l.width, height: l.height, data: l.data }));
  const path = joinPath(dir, exportFiles('ghosts', doc?.name)[0]);
  const ghostMap = Object.fromEntries(live.map((id) => [ghostLayerName(id), id]));
  onProgress(`Writing ${path} (${layers.length} layers)`);
  await postLayers(path, {
    width: img.width, height: img.height, half: false, layers,
    metadata: {
      ...rigMetadata(doc),
      'lensed:colorSpace': 'linear Rec. 709, before exposure',
      'lensed:ghostLayers': JSON.stringify(ghostMap),
      'lensed:emptyGhosts': empty.join(',') || 'none',
      'lensed:emitters': emitters.length,
    },
  });
  return [{ path, width: img.width, height: img.height, layers: layers.map((l) => l.name), empty }];
}

// Steps app to `frame` and resolves when its emitters are extracted.
// When app.setFrame returns a promise, that promise is awaited.
// Otherwise this waits for the 'emitters' notifications after the frame change to go quiet for SETTLE_MS.
// The sources pane updates app.emitters once extraction (and, with sources.track.enabled, tracking) for that frame has produced a result and discards stale results of its own accord, so the last update before the quiet period is the one for the requested frame.
export function gotoFrame(app, frame) {
  return new Promise((resolve, reject) => {
    let idle = null;
    let settled = false;
    const end = (err) => {
      if (settled) return;
      settled = true;
      clearTimeout(hard);
      clearTimeout(idle);
      off();
      if (err) reject(err);
      else resolve();
    };
    const hard = setTimeout(() => end(new Error(`timed out waiting for frame ${frame} to extract`)), FRAME_TIMEOUT_MS);
    const off = app.on((kinds) => {
      if (app.frame !== frame || (!kinds.has('emitters') && !kinds.has('frame'))) return;
      clearTimeout(idle);
      idle = setTimeout(() => end(), SETTLE_MS);
    });
    const already = app.frame === frame;
    const ret = app.setFrame(frame);
    if (ret && typeof ret.then === 'function') {
      off();
      clearTimeout(idle);
      ret.then(() => end(), (err) => end(err || new Error(`frame ${frame} failed to extract`)));
    } else if (already) {
      idle = setTimeout(() => end(), SETTLE_MS);
    }
  });
}

// The path of one frame from an output pattern: {rig} becomes the rig name and %04d (or %d, or a run of #) the frame number.
function renderPath(outputDir, pattern, rigName, frame) {
  const n = String(Math.trunc(frame));
  const path = String(pattern || '')
    .replace(/\{rig\}/g, slug(rigName))
    .replace(/%(0?)(\d*)d/, (m, zero, width) => n.padStart(zero && width ? Number(width) : 0, '0'))
    .replace(/#+/, (m) => n.padStart(m.length, '0'));
  return joinPath(outputDir, path);
}

function hasFrameToken(pattern) {
  return /%0?\d*d|#/.test(String(pattern || ''));
}

// Renders frames to one multi layer EXR each, and STMaps once per run, through the sidecar.
// options: {outputDir, pattern, frames: null | {first, last}, fileType: 'exr-half' | 'exr-float', png, layers: {plate, primary, ghosts, perGhost: 'all' | ids, starburst, glare, bloom, halation, dust, response}, stmaps: {mono, chromatic}, ghostScale, signal}.
// Each frame's EXR holds the beauty frame as bare R, G, B and the requested layers primary, ghosts, starburst, glare, bloom, halation, dust, plate, response, noise, grain, and ghost_<id>, all at the sensor size.
// With a sensor response section on, the beauty frame is the response image, and layers.response adds its response, noise, and grain difference layers, drawn with the frame's number.
// starburst, glare, bloom, halation, and dust are written when requested and their section is enabled, plate when requested and a plate is loaded.
// ghost_<id> is written for every requested ghost the rig enables, black when it draws nothing, so every frame has the same channels; the black ones are listed in lensed:emptyGhosts.
// The frame is drawn with render.primary and render.ghosts switched on, so the layers other than plate sum to the beauty frame.
// frames null renders the current state once, numbered app.frame (or 1 with no sequence); a range steps app through the loaded sequence's frames in it.
// With png the sidecar also writes an sRGB preview of the beauty frame at render.exposure beside each EXR.
// When no layer is requested (every flag false, perGhost empty) and STMaps are, only the STMaps are written, with stage stmap and no frames; otherwise the beauty frame is always written.
// signal (an AbortSignal) stops the run after the current frame, and the promise then resolves with the files written so far.
// onProgress receives {stage, frame, frameCount, layer, layerCount, elapsedMs, etaMs, message}; stage is stmap, extract, render, write, frame, or done.
// etaMs is the mean time of the finished frames times the frames left, null before the first frame finishes.
// Resolves with {files}, the absolute paths the sidecar wrote, plus {frames: [{frame, ms, renderMs, bytes}], bytes} with the request body sizes.
// Inside the desktop shell (isNative()) the run goes to the shell's native engine through runNative below, which writes the same files; options.engine ("native" or "browser") picks the engine explicitly.
export async function runRender(app, options = {}, onProgress = () => {}) {
  const t0 = performance.now();
  const signal = options.signal || null;
  const aborted = () => !!(signal && signal.aborted);
  if (!app.rig || app.error) throw new Error('render needs a valid rig');
  const L = options.layers || {};
  const perGhost = L.perGhost === 'all' ? 'all' : (Array.isArray(L.perGhost) && L.perGhost.length ? L.perGhost : null);
  const stmaps = options.stmaps || {};
  const anyLayer = !!perGhost || exportRequests().some((r) => L[r.key]);
  const stmapsOnly = !anyLayer && !!(stmaps.mono || stmaps.chromatic);
  const pattern = String(options.pattern || '').trim();
  if (!stmapsOnly && !/\.exr$/i.test(pattern)) throw new Error(`output pattern must end in .exr (got "${pattern}")`);
  let frames = stmapsOnly ? [] : [null];
  if (options.frames && !stmapsOnly) {
    if (!app.sequence) throw new Error('a frame range needs a loaded sequence; open one in the sources pane first');
    const { first, last } = options.frames;
    frames = app.sequence.frames.filter((f) => f >= first && f <= last);
    if (!frames.length) throw new Error(`no frames of the sequence fall in [${first}, ${last}]`);
    if (frames.length > 1 && !hasFrameToken(pattern)) throw new Error(`output pattern needs a frame token such as %04d for a frame range (got "${pattern}")`);
  }
  const native = options.engine ? options.engine === 'native' : isNative();
  if (native) return runNative(app, { ...options, pattern, frames, perGhost }, onProgress, signal);
  const half = options.fileType !== 'exr-float';
  const request = { beauty: true, perGhost, half };
  for (const r of exportRequests()) request[r.key] = !!L[r.key];
  const files = [];
  const done = [];
  let bytes = 0;
  const frameCount = frames.length;
  const report = (stage, extra) => {
    const mean = done.length ? done.reduce((a, d) => a + d.ms, 0) / done.length : null;
    onProgress({
      stage, frame: null, frameCount, layer: 0, layerCount: 0,
      elapsedMs: performance.now() - t0, etaMs: mean === null ? null : mean * (frameCount - done.length), message: '', ...extra,
    });
  };

  for (const chromatic of [false, true]) {
    if (!(chromatic ? stmaps.chromatic : stmaps.mono) || aborted()) continue;
    const written = await exportStmaps(app.rig, app.doc, {
      dir: options.outputDir, chromatic, onProgress: (message) => report('stmap', { message }),
    });
    files.push(...written.map((w) => w.file));
  }

  for (let i = 0; i < frames.length; i++) {
    if (aborted()) break;
    const f = frames[i];
    const number = f ?? app.frameNumber();
    const label = `frame ${number} (${i + 1} of ${frameCount})`;
    const tf = performance.now();
    if (f !== null) {
      report('extract', { frame: number, message: `${label}: waiting for emitters` });
      await gotoFrame(app, f);
    }
    const rig = exportRig(mixRig(app), options.ghostScale);
    const emitters = app.emitters.slice();
    const r = await exportRenderer(app.plate || null, (message) => report('render', { frame: number, message }));
    report('render', { frame: number, message: `${label}: rendering ${emitters.length} emitters` });
    const img = await renderFrame(r, rig, emitters, { ...request, frame: number });
    const layers = ordered(img.layers).map((l) => ({ name: layerName(l), width: l.width, height: l.height, data: l.empty ? null : l.data, key: l.key, id: l.id }));
    const ghostIds = layers.filter((l) => l.key === 'ghost').map((l) => l.id);
    const emptyGhosts = layers.filter((l) => l.key === 'ghost' && !l.data).map((l) => l.id);
    const path = renderPath(options.outputDir, pattern, app.doc?.name, number);
    report('write', { frame: number, layer: 0, layerCount: layers.length, message: `${label}: writing ${path} (${layers.length} layers)` });
    const res = await postLayers(path, {
      width: img.width, height: img.height, half, layers,
      metadata: {
        ...rigMetadata(app.doc),
        'lensed:colorSpace': 'linear Rec. 709, before exposure',
        'lensed:frame': number,
        'lensed:sequenceName': app.sequence?.name || '',
        'lensed:emitters': emitters.length,
        'lensed:layers': layers.map((l) => l.name || 'rgb').join(','),
        'lensed:ghostLayers': JSON.stringify(Object.fromEntries(ghostIds.map((id) => [ghostLayerName(id), id]))),
        'lensed:emptyGhosts': emptyGhosts.join(',') || 'none',
        'lensed:ghostScale': rig.render.ghostScale,
      },
      png: options.png ? { path: path.replace(/\.exr$/i, '.png'), exposure: rig.render.exposure } : null,
    });
    files.push(res.path);
    if (res.png) files.push(res.png);
    bytes += res.bytes;
    done.push({ frame: number, ms: performance.now() - tf, renderMs: img.ms.encode + img.ms.gpu, bytes: res.bytes });
    report('frame', { frame: number, layer: layers.length, layerCount: layers.length, message: `${label} done in ${((performance.now() - tf) / 1000).toFixed(2)} s` });
  }
  report(stmapsOnly ? 'stmap' : 'done', { message: stmapsOnly ? `${files.length} STMap files written` : `${done.length} of ${frameCount} frames written${aborted() ? ', stopped' : ''}` });
  return { files, frames: done, bytes };
}

// Keys of the plates only the page holds (decoded in the browser), one per plate object, for the shell's plate cache.
const pagePlateKeys = new WeakMap();
let pagePlateCount = 0;

// The scene document of the app's current frame for the native engine (core/scene.js), with the frame's emitters in emitters.list.
// An image plate or sequence the sidecar reads goes by path and is read by the shell; a plate the page decoded itself goes as pagePlate, and so does a video frame, read from the sidecar at its own size.
async function nativeScene(app, number) {
  const plate = app.plate || null;
  let inputs = null;
  let pagePlate = null;
  if (plate && plate.kind === 'exr' && plate.path && !plate.video) {
    const seq = app.sequence;
    inputs = seq && seq.kind === 'exr' && plate.sequence
      ? { sequence: { pattern: seq.pattern, first: seq.frames[0], last: seq.frames.at(-1) } }
      : { plate: { path: plate.path } };
  } else if (plate) {
    const img = plate.video ? await sidecar.videoFrame(plate.path, Number.isInteger(plate.frame) ? plate.frame : 0, plate.inputSpace || null) : await plateImage(plate);
    if (img) {
      if (!pagePlateKeys.has(plate)) pagePlateKeys.set(plate, `${plate.name || 'plate'} ${++pagePlateCount}`);
      pagePlate = { key: pagePlateKeys.get(plate), width: img.width, height: img.height, data: img.data };
    }
  }
  // The depth layers go by path, read by the shell at the frame's number.
  if (app.depth) inputs = { ...(inputs || {}), depth: structuredClone(app.depth) };
  const emitters = structuredClone(app.scene?.emitters || { mode: 'manual', manual: [], track: null });
  emitters.list = app.emitters.slice();
  const scene = {
    ...defaultScene(),
    name: app.doc?.name || '',
    rig: mixDoc(app),
    inputs,
    emitters,
    frame: number,
    view: { exposure: app.doc?.render?.exposure ?? 0, layers: null },
  };
  return { scene, number, pagePlate };
}

// Has the sidecar write a linear Rec. 709 EXR copy of the app's current plate (rebuilt from its previews by plateImage), for a plate the shell's reader refuses; resolves to the path.
async function linearCopy(app, path) {
  const img = await plateImage(app.plate);
  if (!img) throw new Error('the sidecar returned no image for the plate');
  const data = new Uint8Array(img.data.buffer, img.data.byteOffset, img.data.byteLength);
  const res = await postLayers(path, {
    width: img.width, height: img.height, half: false,
    layers: [{ name: '', width: img.width, height: img.height, data }],
    metadata: { 'lensed:colorSpace': 'linear Rec. 709', 'lensed:source': String(app.plate?.path || app.plate?.name || '') },
  });
  return res.path || path;
}

// runRender on the shell's native engine: the page steps the app through the frames and sends each frame's scene, and the shell draws and writes it (host/web/io/native.js renderNative).
// frames and pattern are those runRender checked; the result has runRender's shape.
function runNative(app, options, onProgress, signal) {
  return renderNative({
    outputDir: options.outputDir,
    pattern: options.pattern,
    fileType: options.fileType,
    png: !!options.png,
    layers: { ...(options.layers || {}), perGhost: options.perGhost ?? null },
    stmaps: options.stmaps || {},
    ghostScale: Number.isFinite(options.ghostScale) ? options.ghostScale : null,
    frames: options.frames,
    sequenceName: app.sequence?.name || '',
    prepare: async (f, i, report) => {
      if (f !== null) {
        report(`native: frame ${f} (${i + 1} of ${options.frames.length}): waiting for emitters`);
        await gotoFrame(app, f);
      }
      return nativeScene(app, f ?? app.frameNumber());
    },
    linearCopy: (path) => linearCopy(app, path),
  }, onProgress, signal);
}
