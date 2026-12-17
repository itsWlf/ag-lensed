// @ts-check
// Client for the API served by serve.py on the same origin, or by the desktop shell.
// Every call rejects with an Error whose message is suitable for the status bar.
// Requests go through io/transport.js: HTTP in a browser, the shell's command or its own server in the desktop app.

import { fromEntrancePupil } from '../../../core/sources.js';
import { transport, PYTHON_HEADER } from './transport.js';

const TIMEOUT_MS = 60000;
// Uploads and the native file dialog wait on large files and on the person choosing.
const LONG_TIMEOUT_MS = 30 * 60000;
// The startup probe asks /api/health every PROBE_RETRY_MS, each try waiting PROBE_TIMEOUT_MS, until serve.py answers or PROBE_WAIT_MS pass.
const PROBE_TIMEOUT_MS = 5000;
const PROBE_RETRY_MS = 1000;
const PROBE_WAIT_MS = 60000;

// A response whose emitters the sidecar measured from a 3D scene's camera, with the camera's center moved to the lens's entrance pupil (core/sources.js fromEntrancePupil).
function atPupil(res, rig) {
  if (!res || !Array.isArray(res.emitters) || !rig) return res;
  return { ...res, emitters: fromEntrancePupil(res.emitters, rig) };
}

// The body of POST /api/usd/emitters for a stage file: the path, rig, and camera prim, the options of usdEmitters, and the rig's sources.usd.occlusion and occlusionIgnore (occlusion on when the rig leaves it out, its default).
export function usdEmittersBody(path, rig, cameraPrim, options = {}) {
  const body = { path, rig, cameraPrim: cameraPrim || null };
  if (options.lights) body.lights = options.lights;
  if (options.includeDome) body.includeDome = true;
  if (typeof options.time === 'number') body.time = options.time;
  const usd = rig?.sources?.usd || {};
  body.occlusion = usd.occlusion !== false;
  body.occlusionIgnore = typeof usd.occlusionIgnore === 'string' ? usd.occlusionIgnore : '';
  return body;
}

async function request(method, url, body,{ timeout = TIMEOUT_MS, as = 'json' } = {}) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeout);
  const route = url.split('?')[0];
  try {
    const init = { method, signal: ctrl.signal, headers: {} };
    if (body !== undefined) {
      init.headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(body);
    }
    const res = await transport.request(url, init);
    await pythonStarted(res);
    if (!res.ok) {
      let detail = '';
      try {
        const text = await res.text();
        try { detail = JSON.parse(text).error || text; } catch { detail = text; }
      } catch { /* no body */ }
      const err = /** @type {Error & { status?: number }} */ (new Error(`${route}: ${detail ? String(detail).slice(0, 240) : 'HTTP ' + res.status}`));
      err.status = res.status;
      throw err;
    }
    if (as === 'blob') return await res.blob();
    if (as === 'text') return await res.text();
    return await res.json();
  } catch (err) {
    if (err.name === 'AbortError') throw new Error(`${route}: timed out`);
    throw err;
  } finally {
    clearTimeout(timer);
  }
}

// The count of Python starts the lists of /api/health were last read at.
let pythonStarts = null;

// Reads the channel presets and color spaces again when an answer says the desktop shell has started Python since they were read: its lists come from OpenColorIO and replace the shell's own.
// An answer of serve.py carries no such header, so in a browser this does nothing.
async function pythonStarted(res) {
  const starts = res.headers?.get?.(PYTHON_HEADER) ?? null;
  if (starts === null || starts === pythonStarts) return;
  pythonStarts = starts;
  try {
    const health = await (await transport.request('/api/health')).json();
    if (Array.isArray(health.channelPresets)) sidecar.channelPresets = health.channelPresets;
    if (Array.isArray(health.colorspaces)) sidecar.colorspaces = health.colorspaces;
    if (Array.isArray(health.colorspaceNotes)) sidecar.colorspaceNotes = health.colorspaceNotes;
  } catch { /* the lists keep their values */ }
}

// Whether a lens path is a pack or user reference (docs/PACKS.md, References).
export function isLensReference(path) {
  return typeof path === 'string' && (path.startsWith('pack:') || path.startsWith('user:'));
}

// Normalizes a /api/lenses response into [{name, path, kind}].
function lensEntries(json) {
  const list = Array.isArray(json) ? json : (json.lenses || []);
  return list.map((item) => {
    if (typeof item === 'string') return { name: item.split(/[\\/]/).pop(), path: item, kind: null };
    return { name: item.name || String(item.path).split(/[\\/]/).pop(), path: item.path, kind: item.kind || null };
  }).filter((e) => e.path);
}

export const sidecar = {
  // True when serve.py answers, so lenses/ can be listed.
  server: false,
  // True when /api/health reports that the Python sidecar imported, so EXR and USD routes work.
  available: false,
  // True when the lens listing came from lenses/.thumbs/index.json: a page served without `serve.py`.
  staticLibrary: false,
  // The import error reported by /api/health, if any.
  healthError: null,
  // Engine presets for EXR channel guessing, from /api/health.
  channelPresets: [],
  // Input color spaces for the sources pane selector, from /api/health: [{id, label}], available in the sidecar's loaded OCIO config.
  colorspaces: [],
  // One message per color space /api/health's config left out (missing from the loaded OCIO config).
  colorspaceNotes: [],

  // The lens listing with the gallery preview flags of preview version `thumbs`: from serve.py, else from lenses/.thumbs/index.json.
  async lensListing(thumbs) {
    if (!this.staticLibrary) {
      try {
        return await request('GET', `/api/lenses?thumbs=${encodeURIComponent(thumbs)}`, undefined, { timeout: 10000 });
      } catch (err) {
        if (this.server) throw err;
      }
    }
    const index = await request('GET', '/lenses/.thumbs/index.json', undefined, { timeout: 10000 });
    this.staticLibrary = true;
    // The index flags the previews of one version; for another the gallery renders them in the page.
    const lenses = (index.lenses || []).map((e) => ({ ...e, thumb: index.thumbs === thumbs && !!e.thumb }));
    return { lenses };
  },

  // Asks /api/health until serve.py answers, for at most PROBE_WAIT_MS, and returns the answer or null.
  // An HTTP error answer (a page served without `serve.py`, with no API) ends the wait at once.
  async health() {
    const deadline = Date.now() + PROBE_WAIT_MS;
    for (;;) {
      try {
        return await request('GET', '/api/health', undefined, { timeout: PROBE_TIMEOUT_MS });
      } catch (err) {
        this.healthError = err.message;
        if (err.status || Date.now() + PROBE_RETRY_MS >= deadline) return null;
      }
      await new Promise((r) => setTimeout(r, PROBE_RETRY_MS));
    }
  },

  // Probes the API and returns {lenses, sidecar}, or null when neither serve.py nor a static lens listing answers.
  // Asks /api/health first, then lists the lenses with the default timeout.
  async probe() {
    const health = await this.health();
    if (!health) {
      this.server = false;
      this.available = false;
      try {
        const lenses = lensEntries(await request('GET', '/lenses/.thumbs/index.json', undefined, { timeout: PROBE_TIMEOUT_MS }));
        this.staticLibrary = true;
        return { lenses, sidecar: false };
      } catch {
        return null;
      }
    }
    this.server = true;
    this.available = health.ok !== false;
    this.healthError = health.error || null;
    this.channelPresets = Array.isArray(health.channelPresets) ? health.channelPresets : [];
    this.colorspaces = Array.isArray(health.colorspaces) ? health.colorspaces : [];
    this.colorspaceNotes = Array.isArray(health.colorspaceNotes) ? health.colorspaceNotes : [];
    let lenses = [];
    try {
      lenses = lensEntries(await request('GET', '/api/lenses'));
    } catch (err) {
      this.healthError = err.message;
    }
    return { lenses, sidecar: this.available };
  },

  // Fetches a file listed by /api/lenses as text: a pack or user lens (entry.ref, or a path that is a pack: or user: reference) through GET /api/lenses/file, any other through the static file server.
  lensText(entry) {
    const ref = entry.ref || (isLensReference(entry.path) ? entry.path : null);
    if (ref) return request('GET', '/api/lenses/file?ref=' + encodeURIComponent(ref), undefined, { as: 'text' });
    const path = String(entry.path).replace(/\\/g, '/').replace(/^\/+/, '');
    return request('GET', '/' + path.split('/').map(encodeURIComponent).join('/'), undefined, { as: 'text' });
  },

  // The installed lens packs and the lens folders searched: {packs, roots, user} (docs/PACKS.md).
  packs() {
    return request('GET', '/api/packs', undefined, { timeout: 10000 });
  },

  // The readme of an installed lens pack, {id, name, version, file, text}: of the copy in the folder `root` (a rootPath of packs()), else of the copy in use.
  packReadme(id, root = '') {
    return request('GET', `/api/packs/readme?id=${encodeURIComponent(id)}${root ? `&root=${encodeURIComponent(root)}` : ''}`, undefined, { timeout: 10000 });
  },

  // Installs a lens pack zip (a File) into the user lens folder.
  // Resolves with {ok, id, name, version, lenses, dir, replaced, summary}; rejects with the refusal's message.
  async installPack(file) {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), LONG_TIMEOUT_MS);
    try {
      const res = await transport.request('/api/packs/install', {
        method: 'POST',
        signal: ctrl.signal,
        headers: { 'Content-Type': 'application/zip', 'X-File-Name': encodeURIComponent(file.name) },
        body: await file.arrayBuffer(),
      });
      const json = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(json.error || `${file.name}: HTTP ${res.status}`);
      return json;
    } catch (err) {
      if (err.name === 'AbortError') throw new Error(`${file.name}: the install timed out`);
      throw err;
    } finally {
      clearTimeout(timer);
    }
  },

  // Removes an installed lens pack from the user lens folder; resolves with {ok, id, name, version, summary}.
  removePack(id) {
    return request('POST', '/api/packs/remove', { id });
  },

  // frame, when given, makes path a sequence pattern (%04d, %d, or ####) and reads that frame's file, or reads that frame of a video file.
  // inputSpace names the color space a video is encoded in (an id of sidecar.colorspaces); without it the sidecar reads the file's color tags.
  exrInfo(path, frame = null, inputSpace = null) {
    const f = Number.isInteger(frame) ? '&frame=' + frame : '';
    const s = inputSpace ? '&inputSpace=' + encodeURIComponent(inputSpace) : '';
    return request('GET', '/api/exr/info?path=' + encodeURIComponent(path) + f + s);
  },

  // Resolves with a PNG Blob.
  // colorspace names the primaries the EXR holds (rec709, acescg, aces2065-1) over its header hint, as a host link names them.
  // inputSpace names the color space a video is encoded in, as for exrInfo.
  exrPreview(path, channels, exposure = 0, maxSize = 2048, frame = null, colorspace = null, inputSpace = null) {
    const body = { path, channels: channels || null, exposure, maxSize };
    if (Number.isInteger(frame)) body.frame = frame;
    if (colorspace) body.colorspace = colorspace;
    if (inputSpace) body.inputSpace = inputSpace;
    return request('POST', '/api/exr/preview', body, { as: 'blob' });
  },

  // channels is {color, position}, each three channel names or null to let the sidecar guess.
  // options.frame reads one frame of a sequence pattern, and options.colorspace (rec709, acescg, or aces2065-1) overrides the hint the sidecar reads from the file.
  // options.colorspace names the plate's own primaries (the input space); the sidecar converts it to the rig's working space (rig.render.colorspace, defaulting to rec709), not always to rec709.
  // options.preset names the engine preset for channel guessing (channelPresets), and options.cameraToWorld (16 numbers, row major) replaces the camera read from the EXR header in position mode.
  // options.eflXMm is the x z section focal length of an anamorphic lens; without it the sidecar uses eflMm across too.
  // options.imageScaleMm is the image scale [across, down] in mm (imageScale in core/sources.js) the sidecar maps plate pixels with; without it the sidecar uses [eflXMm, eflMm].
  // options.inputSpace names the color space a video is encoded in, as for exrInfo.
  // Resolves with {path, mode, channels, colorspace, colorspaceHint, workingColorspace, camera, emitters}.
  exrEmitters(path, rig, channels, eflMm, options = {}) {
    const body = { path, rig, channels: channels || {} };
    if (typeof eflMm === 'number') body.eflMm = eflMm;
    if (typeof options.eflXMm === 'number') body.eflXMm = options.eflXMm;
    if (Array.isArray(options.imageScaleMm) && options.imageScaleMm.length === 2) body.imageScaleMm = [...options.imageScaleMm];
    if (Number.isInteger(options.frame)) body.frame = options.frame;
    if (options.colorspace) body.colorspace = options.colorspace;
    if (options.inputSpace) body.inputSpace = options.inputSpace;
    if (options.preset) body.preset = options.preset;
    if (Array.isArray(options.cameraToWorld)) body.cameraToWorld = options.cameraToWorld;
    return request('POST', '/api/exr/emitters', body).then((res) => (res && res.mode === 'position' ? atPupil(res, rig) : res));
  },

  // The depth under a plate point for the focus picker: body is {kind, u, v, frame} with the fields of its kind (panes/focusPick.js depthSourceOf).
  // Resolves with {kind, x, y, width, height, layer, covered, depthMm, samples}, depthMm null at infinity.
  depthSample(body) {
    return request('POST', '/api/depth/sample', body);
  },

  // The evidence of each depth layer's reading for the Depth layers readout: body is {depth, frame}, depth a scene's inputs.depth.
  // Resolves with {layers: [{attributes, channel, stats} or {error}]} (docs/SCENE.md, Depth from).
  depthReading(body) {
    return request('POST', '/api/depth/reading', body);
  },

  // options.lights is {lightPath: {enabled, gain}}, options.includeDome a boolean, options.time a time code for an animated stage.
  // Occlusion follows the rig (usdEmittersBody).
  // Resolves with {camera, lights, emitters, skipped, timeCode}.
  usdEmitters(path, rig, cameraPrim, options = {}) {
    const body = usdEmittersBody(path, rig, cameraPrim, options);
    return request('POST', '/api/usd/emitters', body).then((res) => atPupil(res, rig));
  },

  // The same response as usdEmitters for scene lights a host read itself: body is {scene, rig, lights, includeDome} (panes/hostSources.js hostUsdBody), and no stage is opened.
  usdSceneEmitters(body) {
    return request('POST', '/api/usd/emitters', body).then((res) => atPupil(res, body.rig));
  },

  // Resolves with {camera, metersPerUnit, upAxis}; camera.cameraToWorld is 16 numbers, row major.
  // sceneUnitToMm, millimeters per scene unit, converts the camera's focal length and apertures for a stage that does not author metersPerUnit.
  usdCamera(path, cameraPrim, time, sceneUnitToMm = null) {
    const body = { path, cameraPrim: cameraPrim || null };
    if (typeof time === 'number') body.time = time;
    if (sceneUnitToMm > 0) body.sceneUnitToMm = sceneUnitToMm;
    return request('POST', '/api/usd/camera', body);
  },

  // Every camera and every light of a USD stage, with a value per authored time code.
  // Resolves with {frameRange, metersPerUnit, metersPerUnitAuthored, upAxis, cameras, lights}.
  // sceneUnitToMm as for usdCamera.
  usdInventory(path, sceneUnitToMm = null) {
    return request('POST', '/api/usd/inventory', sceneUnitToMm > 0 ? { path, sceneUnitToMm } : { path });
  },

  // Lists the frame sequence of a frame file or a pattern, or the frames of a video file.
  // Resolves with {pattern, frames, first, last, missing, frame, count, padding}, and for a video file also {video: true, fps, width, height}, with its path as the pattern.
  sequence(path) {
    return request('GET', '/api/sequence?path=' + encodeURIComponent(path));
  },

  // Streams a File to the sidecar, which stores it in the project's plates folder.
  // Resolves with {path, name, bytes}, path being the stored absolute path.
  async upload(file) {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), LONG_TIMEOUT_MS);
    try {
      const res = await transport.request('/api/upload', {
        method: 'POST',
        signal: ctrl.signal,
        headers: { 'Content-Type': 'application/octet-stream', 'X-File-Name': encodeURIComponent(file.name) },
        body: file,
      });
      const json = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(`/api/upload: ${json.error || 'HTTP ' + res.status}`);
      return json;
    } catch (err) {
      if (err.name === 'AbortError') throw new Error('/api/upload: timed out');
      throw err;
    } finally {
      clearTimeout(timer);
    }
  },

  // Opens a native file dialog: the desktop shell's own, or one on the machine running serve.py, which works only when that is the machine running this browser.
  // kind is exr, usd, video, source (images and videos together), or folder (a folder dialog); resolves with the chosen absolute path, or null when the dialog was canceled.
  async browse(kind) {
    if (transport.kind === 'native') return transport.nativeBrowse(kind);
    const res = await request('POST', '/api/browse', { kind }, { timeout: LONG_TIMEOUT_MS });
    return res.path || null;
  },

  // Opens a folder, or the folder of a file, in Explorer on the machine running serve.py (Windows only).
  // Resolves with {ok, path}, the folder opened.
  reveal(path) {
    return request('POST', '/api/reveal', { path });
  },

  // Probes an mp4, mov, mxf, mkv, or webm file.
  // Resolves with {path, width, height, frameCount, fps, durationSec, pixelFormat, bitsPerComponent, colorPrimaries, colorTransfer, colorSpace, colorspaceHint}.
  videoInfo(path) {
    return request('GET', '/api/video/info?path=' + encodeURIComponent(path));
  },

  // One frame of a video file, scene linear Rec. 709, at its own size or box averaged to at most maxSize pixels on the longer side.
  // Resolves with {width, height, data}, data a Float32Array of RGB, pixel interleaved, rows top first.
  async videoFrame(path, frame = 0, inputSpace = null, maxSize = null) {
    const s = (inputSpace ? '&inputSpace=' + encodeURIComponent(inputSpace) : '') + (maxSize ? '&maxSize=' + maxSize : '');
    const blob = await request('GET', '/api/video/frame?path=' + encodeURIComponent(path) + '&frame=' + (Number.isInteger(frame) ? frame : 0) + s, undefined, { as: 'blob', timeout: LONG_TIMEOUT_MS });
    const buffer = await blob.arrayBuffer();
    const [width, height] = new Uint32Array(buffer, 0, 2);
    return { width, height, data: new Float32Array(buffer, 8, width * height * 3) };
  },
};
