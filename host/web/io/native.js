// @ts-check
// Optional bridge to the Tauri desktop shell (app/).
// isNative() tells the page whether the bridge is present at all, onAction() subscribes to the native menu, onSidecarStatus() to the steps of the shell starting Python, browse() opens a native file dialog instead of an <input type="file">, saveDialog(), openDialog(), writeFile(), setDocumentState(), askUnsaved(), and onCloseRequested() save and open scene files and lens presets (docs/APP.md, Scene files), openDialog('pack') and showPacksFolder() serve the lens packs (docs/PACKS.md), confirmAction() asks before an action that cannot be undone, renderNative() runs the Render dialog on the shell's native engine (docs/APP.md, Native render), and createNativeViewport() draws the viewport's frames with it (docs/APP.md, Native viewport).
// Unmodified in the browser: window.__TAURI__ is only ever defined inside the Tauri webview, so every export here is a no-op (or a rejection) outside it.

function tauri() {
  return (typeof window !== 'undefined' && /** @type {any} */ (window).__TAURI__) || null;
}

// True when running inside the Tauri shell.
export function isNative() {
  return tauri() !== null;
}

// Subscribes fn to the native menu action name (one of new-scene, open, save, save-as, open-lens, save-lens, save-lens-as, install-pack, render, fit, actual-size, native-viewport: see app/src-tauri/src/lib.rs, build_menu).
// Returns an unsubscribe function.
// Outside the shell this subscribes to nothing and the returned function is a no-op.
export function onAction(name, fn) {
  const t = tauri();
  if (!t) return () => {};
  let canceled = false;
  let off = null;
  t.event.listen('native:action', (event) => {
    if (event.payload === name) fn();
  }).then((unlisten) => {
    if (canceled) unlisten();
    else off = unlisten;
  });
  return () => {
    canceled = true;
    if (off) off();
  };
}

// Subscribes fn to the shell's `sidecar:status` event, sent while it starts Python (app/src-tauri/src/python.rs): {state, message}, state one of starting, running, failed.
// Returns an unsubscribe function; outside the shell this subscribes to nothing.
export function onSidecarStatus(fn) {
  const t = tauri();
  if (!t) return () => {};
  let canceled = false;
  let off = null;
  t.event.listen('sidecar:status', (event) => fn(event.payload)).then((unlisten) => {
    if (canceled) unlisten();
    else off = unlisten;
  });
  return () => {
    canceled = true;
    if (off) off();
  };
}

// File dialog filters, matching serve.py's BROWSE_TYPES for /api/browse.
const FILTERS = {
  exr: [{ name: 'OpenEXR', extensions: ['exr'] }],
  usd: [{ name: 'USD stage', extensions: ['usd', 'usda', 'usdc', 'usdz'] }],
  video: [{ name: 'Video', extensions: ['mp4', 'mov', 'mxf', 'mkv', 'webm'] }],
  source: [
    { name: 'Images and video', extensions: ['exr', 'hdr', 'pic', 'png', 'jpg', 'jpeg', 'tif', 'tiff', 'dpx', 'webp', 'bmp', 'tga', 'gif', 'mp4', 'mov', 'mxf', 'mkv', 'webm'] },
    { name: 'Images', extensions: ['exr', 'hdr', 'pic', 'png', 'jpg', 'jpeg', 'tif', 'tiff', 'dpx', 'webp', 'bmp', 'tga', 'gif'] },
    { name: 'Video', extensions: ['mp4', 'mov', 'mxf', 'mkv', 'webm'] },
  ],
};

// Closes the app window without asking about unsaved changes: the desktop app quits (and stops its sidecar); a browser tab closes only when the browser allows a page to close it, and the result says whether it did.
export async function closeWindow() {
  const t = tauri();
  if (t) {
    await invoke(t, 'lensed_close_window');
    return true;
  }
  window.close();
  return window.closed;
}

// Scene files and lens presets (app/src-tauri/src/files.rs, docs/APP.md, Scene files).
// kind is "scene" (scenes, rigs, and prescriptions to open; scenes to save) or "preset" (lens presets, rigs, and prescriptions to open; presets to save).

// Opens the shell's Save dialog for a scene or a lens preset, with `suggested` (a file name, or a full path) filled in.
// Resolves with the chosen path, which the shell then lets writeFile write, or null when canceled.
export async function saveDialog(kind, suggested) {
  const t = tauri();
  if (!t) throw new Error('native.saveDialog: not running in the Tauri shell');
  return (await invoke(t, 'lensed_file_save_dialog', { kind, suggested: suggested || '' })) || null;
}

// Opens the shell's Open dialog for a scene, a lens preset, or (kind "pack") a lens pack zip, and reads the chosen file.
// Resolves with {path, name, text} ({path, name, bytes}, an array of byte values, for a .zmx or .zip file), or null when canceled.
export async function openDialog(kind) {
  const t = tauri();
  if (!t) throw new Error('native.openDialog: not running in the Tauri shell');
  return (await invoke(t, 'lensed_file_open_dialog', { kind })) || null;
}

// Writes text to a path the user chose in saveDialog or openDialog this session, through a temporary file beside it and a rename.
// Resolves with {path, bytes}; rejects for a path the user did not choose.
export async function writeFile(path, text) {
  const t = tauri();
  if (!t) throw new Error('native.writeFile: not running in the Tauri shell');
  return invoke(t, 'lensed_file_write', { path, text });
}

// Asks `message` with the buttons `ok` and Cancel and resolves to true when the answer is `ok`: the shell's warning dialog over the window (lensed_confirm), or the browser's confirm dialog.
export async function confirmAction(title, message, ok) {
  const t = tauri();
  if (!t) return window.confirm(message);
  return !!(await invoke(t, 'lensed_confirm', { title, message, ok }));
}

// Opens the packs folder of the user lens folder in the platform's file manager, making it when it is missing; resolves with its path.
export async function showPacksFolder() {
  const t = tauri();
  if (!t) throw new Error('native.showPacksFolder: not running in the Tauri shell');
  return invoke(t, 'lensed_show_packs_folder');
}

// Sets the window title and tells the shell whether there are unsaved changes, which it asks about before the window closes.
export function setDocumentState(title, dirty) {
  const t = tauri();
  if (!t) return;
  invoke(t, 'lensed_document_state', { title, dirty: !!dirty }).catch(() => {});
}

// Asks whether to save the unsaved changes to `name` before they are lost: resolves to "save", "discard", or "cancel".
export async function askUnsaved(name) {
  const t = tauri();
  if (!t) throw new Error('native.askUnsaved: not running in the Tauri shell');
  return invoke(t, 'lensed_ask_unsaved', { name });
}

// Subscribes fn to the shell's request to close the window or quit while there are unsaved changes (`native:close-requested`); fn answers by calling closeWindow() or by doing nothing.
// Returns an unsubscribe function; outside the shell this subscribes to nothing.
export function onCloseRequested(fn) {
  const t = tauri();
  if (!t) return () => {};
  let canceled = false;
  let off = null;
  t.event.listen('native:close-requested', () => fn()).then((unlisten) => {
    if (canceled) unlisten();
    else off = unlisten;
  });
  return () => {
    canceled = true;
    if (off) off();
  };
}

// The folders the last dialogs ended in, for files and for folders.
const lastBrowsed = { file: null, folder: null };

// Opens a native file (or, for kind "folder", directory) picker through Tauri's dialog plugin.
// kind is "exr", "usd", "video", "source" (images and videos), or "folder".
// Resolves with the chosen absolute path, or null when canceled.
// The dialog opens in the folder of the last file chosen, or the last folder chosen for kind "folder".
// Rejects outside the native shell; sidecar.browse() calls it inside the shell and asks serve.py for its dialog elsewhere.
export async function browse(kind) {
  const t = tauri();
  if (!t) throw new Error('native.browse: not running in the Tauri shell');
  const slot = kind === 'folder' ? 'folder' : 'file';
  const options = kind === 'folder' ? { directory: true, multiple: false } : { directory: false, multiple: false, filters: FILTERS[kind] || null };
  if (lastBrowsed[slot]) options.defaultPath = lastBrowsed[slot];
  const result = await t.core.invoke('plugin:dialog|open', { options });
  const path = (Array.isArray(result) ? result[0] : result) || null;
  if (path) lastBrowsed[slot] = kind === 'folder' ? path : String(path).replace(/[\\/][^\\/]*$/, '');
  return path;
}

// Name of the shell's progress event (app/src-tauri/src/native/mod.rs).
const PROGRESS_EVENT = 'render:progress';

// An Error from a rejected native command, which rejects with {code, message, copyPath}.
function nativeError(err) {
  if (err instanceof Error) return err;
  const e = new Error(typeof err === 'string' ? err : (err && err.message) || 'native render failed');
  if (err && typeof err === 'object') Object.assign(e, { code: err.code, copyPath: err.copyPath });
  return e;
}

function invoke(t, cmd, args, options) {
  return t.core.invoke(cmd, args, options).catch((err) => { throw nativeError(err); });
}

// Renders the Render dialog's job on the shell's native engine: STMaps once, then one multi layer EXR per frame, written by the shell.
// options holds the dialog's outputDir, pattern, fileType, png, layers, stmaps, and ghostScale, plus what the caller (runRender in host/web/export/jobs.js) prepares:
// frames, the list of frames to render (null for the current state); sequenceName; prepare(frame, index, report), which resolves to {scene, number, pagePlate} for one frame (scene a core/scene.js document with emitters.list, pagePlate null or {key, width, height, data} for a plate only the page holds);
// and linearCopy(path, frame), which has the sidecar write a linear EXR copy of a plate the native reader refuses and resolves to its path.
// onProgress receives the fields runRender reports: {stage, frame, frameCount, layer, layerCount, elapsedMs, etaMs, message}.
// signal (an AbortSignal) cancels the frame in progress and stops the run; the promise then resolves with the files written so far.
// Resolves with {files, frames: [{frame, ms, renderMs, packMs, writeMs, nativeMs, bytes}], bytes, engine}.
/** @param {(progress: object) => void} [onProgress] */
export async function renderNative(options, onProgress = () => {}, signal = null) {
  const t = tauri();
  if (!t) throw new Error('native.renderNative: not running in the Tauri shell');
  const t0 = performance.now();
  const aborted = () => !!(signal && signal.aborted);
  const frames = options.frames || [null];
  const frameCount = frames.length;
  const done = [];
  const files = [];
  let bytes = 0;
  const mean = () => (done.length ? done.reduce((a, d) => a + d.ms, 0) / done.length : null);
  const report = (stage, extra) => {
    const m = mean();
    onProgress({
      stage, frame: null, frameCount, layer: 0, layerCount: 0,
      elapsedMs: performance.now() - t0, etaMs: m === null ? null : m * (frameCount - done.length), message: '', ...extra,
    });
  };
  const unlisten = await t.event.listen(PROGRESS_EVENT, (event) => onProgress(event.payload));
  const cancel = () => { t.core.invoke('lensed_render_cancel').catch(() => {}); };
  if (signal) signal.addEventListener('abort', cancel);
  let engine = '';
  try {
    engine = (await invoke(t, 'lensed_render_begin')).engine || '';
    report('render', { message: engine ? `native: engine ${engine}` : 'native: the engine starts with the first frame' });
    const stmaps = options.stmaps || {};
    if ((stmaps.mono || stmaps.chromatic) && !aborted()) {
      const { scene } = await options.prepare(null, -1, (message) => report('stmap', { message }));
      try {
        const written = await invoke(t, 'lensed_render_stmaps', { scene, options: { outputDir: options.outputDir, mono: !!stmaps.mono, chromatic: !!stmaps.chromatic } });
        files.push(...written.map((w) => w.path));
      } catch (err) {
        if (err.code !== 'canceled') throw err;
      }
    }
    let sentPlate = null;
    for (let i = 0; i < frames.length; i++) {
      if (aborted()) break;
      const tf = performance.now();
      const { scene, number, pagePlate } = await options.prepare(frames[i], i, (message) => report('extract', { frame: frames[i], message }));
      if (aborted()) break;
      if (pagePlate && pagePlate.key !== sentPlate) {
        report('render', { frame: number, message: `native: sending the plate ${pagePlate.key}` });
        const data = pagePlate.data;
        await invoke(t, 'lensed_set_plate', new Uint8Array(data.buffer, data.byteOffset, data.byteLength), {
          headers: { 'lensed-key': encodeURIComponent(pagePlate.key), 'lensed-width': String(pagePlate.width), 'lensed-height': String(pagePlate.height) },
        });
        sentPlate = pagePlate.key;
      }
      const frameOptions = {
        outputDir: options.outputDir, pattern: options.pattern, fileType: options.fileType, png: !!options.png, layers: options.layers || {}, ghostScale: options.ghostScale ?? null,
        frameIndex: i, frameCount, sequenceName: options.sequenceName || '', runElapsedMs: performance.now() - t0, meanFrameMs: mean(),
        pagePlate: pagePlate ? encodeURIComponent(pagePlate.key) : null,
      };
      let res;
      try {
        res = await invoke(t, 'lensed_render_frame', { scene, options: frameOptions });
      } catch (err) {
        if (err.code === 'canceled') break;
        if (err.code !== 'plateRefused' || !options.linearCopy) throw err;
        report('render', { frame: number, message: `native: the native plate reader refused the plate (${err.message}); asking the sidecar for a linear EXR copy at ${err.copyPath}` });
        const copy = await options.linearCopy(err.copyPath, frames[i]);
        try {
          res = await invoke(t, 'lensed_render_frame', { scene, options: { ...frameOptions, platePath: copy } });
        } catch (again) {
          if (again.code === 'canceled') break;
          throw again;
        }
      }
      files.push(res.path);
      if (res.png) files.push(res.png);
      bytes += res.bytes;
      done.push({ frame: res.frame, ms: performance.now() - tf, renderMs: res.renderMs, packMs: res.packMs, writeMs: res.writeMs, nativeMs: res.ms, bytes: res.bytes });
      engine = res.engine || engine;
    }
    const stmapsOnly = frames.length === 0;
    report(stmapsOnly ? 'stmap' : 'done', {
      message: stmapsOnly ? `native: ${files.length} STMap files written` : `native: ${done.length} of ${frameCount} frames written${aborted() ? ', stopped' : ''}`,
    });
    return { files, frames: done, bytes, engine };
  } finally {
    unlisten();
    if (signal) signal.removeEventListener('abort', cancel);
  }
}

// Bytes of the header of a native viewport frame, FRAME_HEADER_BYTES in app/src-tauri/src/native/viewport.rs.
const FRAME_HEADER_BYTES = 32;

// Reads one frame (ViewFrame::to_bytes in app/src-tauri/src/native/viewport.rs): the header's sizes, flags (packed, draft), and step times, and the RGBA8 pixels as a view on the same buffer.
function decodeFrame(data) {
  const buffer = data instanceof ArrayBuffer ? data : data.buffer;
  const offset = data instanceof ArrayBuffer ? 0 : data.byteOffset;
  const v = new DataView(buffer, offset, data.byteLength);
  if (data.byteLength < FRAME_HEADER_BYTES || v.getUint32(0, true) !== 0x31464756) throw new Error('native viewport: not a frame');
  const width = v.getUint32(4, true);
  const height = v.getUint32(8, true);
  const pixels = new Uint8ClampedArray(buffer, offset + FRAME_HEADER_BYTES, width * height * 4);
  return {
    width, height, pixels,
    packed: (v.getUint32(12, true) & 1) === 1,
    draft: (v.getUint32(12, true) & 2) === 2,
    packMs: v.getFloat32(16, true),
    renderMs: v.getFloat32(20, true),
    uploadMs: v.getFloat32(24, true),
    nativeMs: v.getFloat32(28, true),
  };
}

// Creates the page side of the native viewport, or returns null outside the shell.
// begin() starts the engine and the shell's frame server and resolves to {engine, frameUrl}, or rejects when the engine cannot start; setScene(patch) sends a scene change {rig, emitters, frame, draft} (fields left out keep their value; draft is the Draft panel settings, null for full quality); setPlate(image) sends {width, height, data: Float32Array RGB linear} or null; setDepth(spec) sends a scene's inputs.depth or null.
// frame(view, scene) applies the scene change `scene` (or none when null) and draws one frame with view {exposure, layerGains, isolate, width, height, draft}; it resolves once the shell has drawn it to {drawnMs, arrived}: arrived is a promise of {width, height, pixels, packed, draft, packMs, renderMs, uploadMs, nativeMs, ms} that resolves when the pixels are in, ms the wall time from the call, so the next frame can be drawn while the pixels of this one arrive.
// arrived resolves to null for a frame the shell canceled because a later scene change reached it first (409 Conflict from the frame server, the code "canceled" from lensed_view_frame).
// readback(view, exposure) resolves to {width, height, sum, peak, exposure, ms} of the linear composite.
// progress() resolves to the report of the frame the shell draws now, {frame, seq, phase, stage, step, done, planned, finished} (lensed_core::progress::Report::to_json), or null without the frame server; lastSeq is the frame number of the last frame requested, which a report's seq names.
// Frames are posted to the frame server's loopback URL with their scene change, whose answer starts once the frame is drawn, or drawn through the lensed_view_scene and lensed_view_frame commands when the server did not start.
// Every frame request carries this page's session and a frame number, which the frame server draws the frames in; every scene change carries a version that grows with each change, so the shell keeps the newest value of each part whatever order the commands run in.
// The frame server cancels the frame in flight when a later frame brings a scene change or another view, and does not draw a waiting frame once a later one has arrived (docs/APP.md, Cancel).
// Without the frame server, a frame's scene change is sent at once, which cancels the frame in flight, and frames are drawn one after another, a frame left waiting behind a later one not at all.
export function createNativeViewport() {
  const t = tauri();
  if (!t) return null;
  let frameUrl = null;
  let progressUrl = null;
  const session = `${performance.timeOrigin}-${Math.random()}`;
  let version = 0;
  let seq = 0;
  let queue = Promise.resolve();
  // The frames requested without the frame server.
  let queued = 0;
  const versioned = (patch) => ({ ...patch, version: ++version, session });

  // Resolves once the shell has drawn the frame, to {bytes}, a promise of the frame's bytes, or of null for a frame a later change canceled or a later frame overtook.
  async function fetchFrame(view, scene) {
    if (!frameUrl) {
      const patch = scene && versioned(scene);
      const sent = patch ? invoke(t, 'lensed_view_scene', { patch }) : null;
      // A failed scene change rejects the frame below; this handler only keeps the rejection from being reported before the queue reaches it.
      sent?.catch(() => {});
      const mine = ++queued;
      const run = queue.then(async () => {
        if (sent) await sent;
        if (mine < queued) return null;
        return invoke(t, 'lensed_view_frame', { view });
      });
      queue = run.catch(() => {});
      try {
        return { bytes: Promise.resolve(await run) };
      } catch (err) {
        if (err && err.code === 'canceled') return { bytes: Promise.resolve(null) };
        throw err;
      }
    }
    // A string body is sent as text/plain, which needs no preflight.
    const body = JSON.stringify({ view, scene: scene && versioned(scene), session, seq: ++seq });
    const res = await fetch(frameUrl, { method: 'POST', body, cache: 'no-store' });
    if (res.status === 409) return { bytes: Promise.resolve(null) };
    if (!res.ok) throw new Error(`native viewport: ${await res.text()}`);
    return { bytes: res.arrayBuffer() };
  }

  return {
    async begin() {
      const info = await invoke(t, 'lensed_view_begin');
      frameUrl = info.frameUrl || null;
      progressUrl = info.progressUrl || null;
      return info;
    },
    async progress() {
      if (!progressUrl) return null;
      const res = await fetch(progressUrl, { cache: 'no-store' });
      return res.ok ? res.json() : null;
    },
    get lastSeq() {
      return seq;
    },
    setScene: (patch) => invoke(t, 'lensed_view_scene', { patch: versioned(patch) }),
    setPlate(image) {
      const data = image ? image.data : new Float32Array(0);
      return invoke(t, 'lensed_view_plate', new Uint8Array(data.buffer, data.byteOffset, data.byteLength), {
        headers: { 'lensed-width': String(image ? image.width : 0), 'lensed-height': String(image ? image.height : 0) },
      });
    },
    // Sets the depth layers, a scene's inputs.depth with paths the shell can read, or clears them with null.
    setDepth: (depth) => invoke(t, 'lensed_view_depth', { depth: depth || null }),
    async frame(view, scene = null) {
      const t0 = performance.now();
      const { bytes } = await fetchFrame(view, scene);
      const arrived = bytes.then((data) => {
        if (data === null) return null;
        const frame = decodeFrame(data);
        frame.ms = performance.now() - t0;
        return frame;
      });
      return { drawnMs: performance.now() - t0, arrived };
    },
    readback: (view, exposure = 0) => invoke(t, 'lensed_view_readback', { view, exposure }),
    // Tells the shell whether the viewport draws natively, so the View menu's check mark follows the viewport's own toggle.
    setMode: (native) => invoke(t, 'lensed_view_mode', { native: !!native }).catch(() => {}),
  };
}
