// Previews of library lenses for the library's gallery: each lens renders one source near the top right of the frame, so its ghosts, starburst, and glare show across the frame.
// A preview is the lens of the file (lens, iris, sensor width and z) on the default rig's look, as a library lens loaded into a new rig, drawn by the browser engine on a renderer of its own, so the viewport's state is never touched.
// Previews are stored by the sidecar beside the lenses under the hash of the lens file (GET and POST /api/lenses/thumb), so each one is rendered once per lens file and PREVIEW_VERSION, and an app build carries them.
// The listing says which are stored (GET /api/lenses?thumbs=PREVIEW_VERSION); the gallery renders the others in the background, the cards in view first.

import { createRenderer, requestRendererDevice } from '../gpu/renderer.js';
import { defaultRig, normalizeRig } from '../../../core/rig.js';
import { surfacesFromPbrt } from '../../../core/prescription.js';
import { imageDirection } from '../../../core/starburst.js';
import { sidecar } from '../io/sidecar.js';
import { transport } from '../io/transport.js';

// Changes whenever the settings below change what a preview looks like, so stored previews of the old settings are not shown.
export const PREVIEW_VERSION = 'v3';

// Frame of a preview in pixels, 3 to 2 as the default sensor.
export const PREVIEW_COLS = 384;
export const PREVIEW_ROWS = 256;

// The source: its image on the frame as fractions of the width from the left and of the height from the top, its radiance (linear, gray), and its angular radius in degrees, as the default manual source.
export const SOURCE_AT = [0.8, 0.2];
const SOURCE_RADIANCE = 20000;
const SOURCE_SIZE_DEG = 0.1;

// Stops added to the rig's exposure in a preview, so faint ghosts show at the size of a card; the display's shoulder keeps the source's core from clipping flat.
export const PREVIEW_STOPS = 3;

const DEG = Math.PI / 180;

let devicePromise = null;
let rendererPromise = null;
// Previews already resolved or in flight, by hash: a promise of an image URL.
const urls = new Map();
// Lenses waiting for a render, by key, in the order they render; one renders at a time.
const queue = new Map();
let running = false;

// The WebGPU device the previews and the live view share.
export function previewDevice() {
  if (!devicePromise) {
    devicePromise = requestRendererDevice().catch((err) => {
      devicePromise = null;
      throw err;
    });
  }
  return devicePromise;
}

function renderer() {
  if (!rendererPromise) {
    rendererPromise = previewDevice()
      .then((device) => createRenderer(device, null))
      .catch((err) => {
        rendererPromise = null;
        throw err;
      });
  }
  return rendererPromise;
}

// The rig document a preview renders: the default rig with the lens of a rig file or a pbrt prescription, on a frame of cols by rows square pixels.
export function previewDoc(entry, text, cols = PREVIEW_COLS, rows = PREVIEW_ROWS) {
  const doc = defaultRig();
  if (entry.kind === 'pbrt') {
    doc.lens.surfaces = surfacesFromPbrt(text);
    doc.sensor.z = 'auto';
  } else {
    const json = JSON.parse(text);
    if (!json?.lens) throw new Error('the file holds no lens');
    doc.lens = structuredClone(json.lens);
    if (json.iris) doc.iris = structuredClone(json.iris);
    const sensor = json.sensor || {};
    if (Number.isFinite(sensor.width) && sensor.width > 0) doc.sensor.width = sensor.width;
    doc.sensor.z = sensor.z !== undefined ? sensor.z : 'auto';
  }
  doc.name = entry.title || entry.name;
  doc.sensor.cols = cols;
  doc.sensor.rows = rows;
  doc.sensor.height = (doc.sensor.width * rows) / cols;
  return doc;
}

// The source whose image lands at (u, v) on the frame, fractions of its width from the left and of its height from the top, through the lens (core/starburst.js imageDirection), as the sources pane places the manual source.
export function previewEmitter(rig, [u, v] = SOURCE_AT) {
  const d = imageDirection(rig, (0.5 - u) * rig.sensor.width, (v - 0.5) * rig.sensor.height);
  return {
    dir: d,
    distanceMm: rig.sources.assumedDistanceMm,
    radiance: [SOURCE_RADIANCE, SOURCE_RADIANCE, SOURCE_RADIANCE],
    angularRadius: SOURCE_SIZE_DEG * DEG,
  };
}

// 8 bit sRGB of a linear value after exposure, with a soft shoulder (1 - exp(-x)) so the source's core rolls off instead of clipping flat.
function display(x) {
  const y = 1 - Math.exp(-Math.max(0, x));
  const s = y <= 0.0031308 ? 12.92 * y : 1.055 * y ** (1 / 2.4) - 0.055;
  return Math.round(Math.min(1, s) * 255);
}

// WebP quality of a stored preview: small enough to keep every preview in the repository, about 10 KB each.
const PREVIEW_QUALITY = 0.85;

// Renders the preview of a lens file to a WebP blob.
async function renderPreview(entry) {
  const text = await sidecar.lensText(entry);
  const rig = normalizeRig(previewDoc(entry, text));
  const r = await renderer();
  r.setRig(rig);
  r.setEmitters([previewEmitter(rig)]);
  const img = await r.renderLayers({ beauty: true, frame: 1 });
  const beauty = img.layers.find((l) => l.key === 'beauty');
  if (!beauty?.data) throw new Error('the render returned no beauty frame');
  const { width, height } = beauty;
  const rgb = new Float32Array(beauty.data.slice().buffer, 0, width * height * 3);
  const gain = 2 ** ((rig.render.exposure || 0) + PREVIEW_STOPS);
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  const out = ctx.createImageData(width, height);
  for (let i = 0, j = 0; i < width * height; i++, j += 3) {
    out.data[i * 4] = display(rgb[j] * gain);
    out.data[i * 4 + 1] = display(rgb[j + 1] * gain);
    out.data[i * 4 + 2] = display(rgb[j + 2] * gain);
    out.data[i * 4 + 3] = 255;
  }
  ctx.putImageData(out, 0, 0);
  return new Promise((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('WebP encoding failed'))), 'image/webp', PREVIEW_QUALITY));
}

async function storePreview(hash, blob) {
  // A page with no API has nowhere to store a preview.
  if (sidecar.staticLibrary) return;
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  const res = await transport.request('/api/lenses/thumb', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ hash, v: PREVIEW_VERSION, webp: btoa(binary) }),
  });
  if (!res.ok) throw new Error(`/api/lenses/thumb: HTTP ${res.status}`);
}

function storedUrl(hash) {
  if (sidecar.staticLibrary) return `/lenses/.thumbs/${PREVIEW_VERSION}/${encodeURIComponent(hash)}.webp`;
  return transport.url(`/api/lenses/thumb?hash=${encodeURIComponent(hash)}&v=${PREVIEW_VERSION}`);
}

async function runQueue() {
  if (running) return;
  running = true;
  try {
    while (queue.size) {
      const [key, job] = queue.entries().next().value;
      queue.delete(key);
      try {
        const blob = await renderPreview(job.entry);
        // A preview that cannot be stored still shows for this session.
        if (job.entry.hash) storePreview(job.entry.hash, blob).catch((err) => console.warn(err));
        job.resolve(URL.createObjectURL(blob));
      } catch (err) {
        job.reject(err);
      }
    }
  } finally {
    running = false;
  }
}

// Resolves with the URL of the lens's preview: the stored one (entry.thumb, from the listing), else one rendered now, after the renders ahead of it.
// `soon` puts a render that is waiting ahead of the others, for a card in view.
// Rejects when the lens cannot be rendered; an entry without a hash (an older serve.py) is rendered each session.
export function previewUrl(entry, { soon = false } = {}) {
  const key = entry.hash || entry.path;
  if (entry.thumb && entry.hash) return Promise.resolve(storedUrl(entry.hash));
  const waiting = queue.get(key);
  if (waiting && soon) {
    // Moves the job to the front of the queue.
    const rest = [...queue].filter(([k]) => k !== key);
    queue.clear();
    queue.set(key, waiting);
    for (const [k, j] of rest) queue.set(k, j);
  }
  if (urls.has(key)) return urls.get(key);
  const promise = new Promise((resolve, reject) => {
    const job = { entry, resolve, reject };
    if (soon) {
      const rest = [...queue];
      queue.clear();
      queue.set(key, job);
      for (const [k, j] of rest) queue.set(k, j);
    } else queue.set(key, job);
    runQueue();
  });
  urls.set(key, promise);
  promise.then(() => { entry.thumb = !!entry.hash; }, () => urls.delete(key));
  return promise;
}

// Drops the renders not started yet, such as when the gallery closes; their promises reject, so a later request starts them again.
export function cancelPreviews() {
  const dropped = [...queue.values()];
  queue.clear();
  for (const job of dropped) job.reject(new Error('canceled'));
}
