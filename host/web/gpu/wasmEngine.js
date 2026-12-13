// The engine API of docs/ENGINE.md over the Rust engine compiled to WebAssembly (engine/lensed-gpu-web, built into host/web/engine/ by tools/wasm.mjs).
// createEngine returns the engine of docs/ENGINE.md with its browser host extensions, which host/web/gpu/renderer.js wraps.
// The module makes its own GPUDevice, one for every engine of the page with the same layer format, and a scene is packed in a Worker (wasmPackWorker.js) that holds the same module.
// The Worker traces the field probes of the ghost paths in a pool of Workers: a scene whose probes have not all arrived is drawn from provisional placements, and the Worker sends the scene again as they land (stats.provisional, settled, onChange).

import { RIM_LOSS_EMITTERS } from './constants.js';

// The files of the module, named at run time.
const MODULE_NAME = 'lensed_gpu_web';
const moduleUrl = (file) => new URL(`../engine/${file}`, import.meta.url).href;

let loading = null;

async function compile(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: ${response.status}`);
  try {
    return await WebAssembly.compileStreaming(response.clone());
  } catch {
    return WebAssembly.compile(await response.arrayBuffer());
  }
}

// The functions onDeviceError registered.
const deviceErrorListeners = new Set();

// Calls `listener` with the Error of each device error: a GPU error on the engines' device that no engine call caught, which came from other GPU work on the device (the page's own, such as the playback cache textures) and fails no engine call.
// Returns a function that removes the listener.
export function onDeviceError(listener) {
  deviceErrorListeners.add(listener);
  return () => deviceErrorListeners.delete(listener);
}

function deviceError(error) {
  engineCounts.deviceErrors += 1;
  console.error(`Lensed engine device: ${error.message}`);
  for (const listener of deviceErrorListeners) listener(error);
}

// Fetches, compiles, and instantiates the module once; resolves to {glue, compiled}, the module's exports and the compiled WebAssembly.Module a Worker instantiates again.
function loadEngineModule() {
  loading ??= (async () => {
    const [glue, compiled] = await Promise.all([import(moduleUrl(`${MODULE_NAME}.js`)), compile(moduleUrl(`${MODULE_NAME}_bg.wasm`))]);
    await glue.default({ module_or_path: compiled });
    glue.setDeviceErrorHandler((float16, error) => deviceError(error));
    return { glue, compiled };
  })();
  return loading;
}

// The devices engineDevice resolved to, each with whether it was asked for without float32 blending, and the request of each kind that is running or has resolved.
const moduleDevices = new WeakMap();
const deviceRequests = new Map();

// Resolves to the GPUDevice the engines of the module draw with, made when the module holds none: the page's other GPU work runs on it beside an engine.
// float16 asks for the device without float32 blending, which an engine created with it draws its rgba16float layers on.
// A device that was lost is replaced by a new one at the next call.
export function engineDevice({ float16 = false } = {}) {
  const key = !!float16;
  if (!deviceRequests.has(key)) {
    const request = (async () => {
      const { glue } = await loadEngineModule();
      const device = await glue.sharedDevice(key);
      if (!device) throw new Error('the engine module returned no GPUDevice');
      moduleDevices.set(device, key);
      device.lost.then(() => {
        if (deviceRequests.get(key) === request) deviceRequests.delete(key);
      });
      return device;
    })();
    request.catch(() => {
      if (deviceRequests.get(key) === request) deviceRequests.delete(key);
    });
    deviceRequests.set(key, request);
  }
  return deviceRequests.get(key);
}

// Calls that await the GPU run one after another over every engine of the module, so the error scopes of two calls never interleave.
let chain = Promise.resolve();
function queued(task) {
  const run = chain.then(task);
  chain = run.then(() => {}, () => {});
  return run;
}

// The devices whose pipelines were compiled ahead of an engine, each with the promise of that compile.
const warmed = new WeakMap();

// Compiles the pipelines of the kernels on the module's device ahead of the first engine on it; resolves when the device holds them, and never rejects.
// An engine without a canvas is built once and released, with the device's createRenderPipeline and createComputePipeline replaced during the build: each descriptor the engine hands over goes to the asynchronous call of the same name, and the engine, which is never drawn, is given an empty object.
// The browser compiles asynchronous pipelines several at a time, off the thread that serves the page's GPU calls and its display, and keeps each for the equal descriptor of an engine made afterwards.
// When it fails, the first engine compiles its own pipelines.
function warmPipelines(glue, device, float16) {
  if (!warmed.has(device)) {
    const compiled = [];
    const begin = () => {
      device.createRenderPipeline = (descriptor) => {
        compiled.push(device.createRenderPipelineAsync(descriptor));
        return {};
      };
      device.createComputePipeline = (descriptor) => {
        compiled.push(device.createComputePipelineAsync(descriptor));
        return {};
      };
    };
    // The methods of the prototype serve again.
    const end = () => {
      delete device.createRenderPipeline;
      delete device.createComputePipeline;
    };
    warmed.set(device, glue.buildPipelines(float16, begin, end).then(() => Promise.allSettled(compiled), end).catch(() => {}));
  }
  return warmed.get(device);
}

// Starts the module, its device, and the compile of the pipelines ahead of the first engine; the page's entry module calls it while the app's modules load.
export function warmUp({ float16 = false } = {}) {
  queued(async () => {
    const { glue } = await loadEngineModule();
    await warmPipelines(glue, await engineDevice({ float16 }), float16);
  }).catch(() => {});
}

// The slots of a playback cache entry (host/web/play/frameCache.js), and the ones a post stage draws.
const CACHE_SLOTS = ['plate', 'primary', 'ghosts', 'starburst', 'glare', 'contamination', 'edgeScatter'];
const POST_SLOTS = ['starburst', 'glare', 'contamination', 'edgeScatter'];
// Presented entries whose sensor stage tables are kept.
const PRESENT_TABLES = 256;
// The longest time the pack Worker may stay silent while a pack, a refined pack, or an answer is due, before it counts as dead; its pool stops a job after 60 s (wasmPackWorker.js), so a live Worker answers well within this.
const WORKER_TIMEOUT_MS = 120000;

// While globalThis.LENSED_PACK_PROFILE is set, the stage times of every packed scene (the Worker's pack and the upload on this thread, lensed_core::profile) are appended to globalThis.LENSED_PACK_LOG, which tests/perf.js prints with profile=1.
const profiling = () => !!globalThis.LENSED_PACK_PROFILE;

// Counts over every engine of the page, for the tools: engines created, scenes packed and set, frames drawn, frames drawn to a canvas, errors reported by engines, and device errors (onDeviceError).
export const engineCounts = { engines: 0, scenes: 0, frames: 0, canvasFrames: 0, errors: 0, deviceErrors: 0 };

// Creates an engine.
// The engine draws with the module's own device: `device` itself when engineDevice resolved to it, else the module's device with float32 blending when `device` is left out or has it.
// `context` is an unconfigured canvas context to composite to; without it render only draws the layers.
// Returns the members of docs/ENGINE.md (Entry point and Browser host extensions), with `device` (the GPUDevice the engine draws with, once ready) and `onError` (called with the Error of a failed frame or pack).
export function createEngine(device, { context = null } = {}) {
  const float16 = device && moduleDevices.has(device) ? moduleDevices.get(device) : !!(device && device.features && !device.features.has('float32-blendable'));
  let handle = null;
  let disposed = false;
  let lost = null;
  let onChange = null;
  let onError = null;

  // The view: the last render's options, the layer gains, and the display transform.
  let lastView = {};
  const viewGains = { primary: 1, ghost: 1, plate: { on: 1, gain: 1 } };
  let viewDisplay = 'clip';
  let cullHeadroom = 0;
  // The draft settings as JSON text, or null at full quality.
  let draft = null;
  // What the last pack reported: whether the rig's flicker is on (true until a pack says), its quality, and each ghost's on axis energy by id.
  let flicker = true;
  let quality = 'full';
  // The cull headroom the Worker's packer held for the last pack.
  let packedHeadroom = 0;
  let energies = {};
  // The packs set on the engine so far, the Worker's number of the pack the engine holds, and the rim loss ledger with the number of the pack it was traced for.
  let packSeq = 0;
  let heldPack = -1;
  let rim = { pack: -2, list: [] };
  // The Worker's times in ms: the last pack, its ghost energies, and the last rim loss ledger.
  const packMs = { pack: 0, energies: 0, rimLoss: 0 };
  // What a present reads from the rig of the last pack: the gains of the post layers and whether the halation is on.
  let presentSettings = { starburst: 0, glare: 0, contamination: 0, edgeScatter: 0, halation: false };
  // True from a change of the rig, the draft, or the cull headroom until the engine holds it; a present waits for it, and not for a pack of other emitters, a plate, or a frame.
  let rigPending = false;
  // The rig changes the engine holds so far, the emitters (JSON text) and frame of the scene it holds, and those of the pack being made.
  let rigSeq = 0;
  let held = { emitters: null, frame: null };
  let sent = null;
  // Scene changes made for one call (the frame of a capture or an export while the rig flickers) that the page is not told of.
  let quiet = 0;

  // The module's exports once loaded, and the layer sizes of the rig as set by draft text ('' for full quality), with the rig text they were read for.
  let glue = null;
  let sizes = { rig: null, byDraft: new Map() };

  // The layer sizes the rig as set is drawn at with draft settings as JSON text (null for full quality), {layerSize, ghostLayerSize, patternLayerSize}, or null before the module loads or for a rig that does not pack.
  function sizesAt(text) {
    if (!glue || !scene.rig) return null;
    if (sizes.rig !== scene.rig) sizes = { rig: scene.rig, byDraft: new Map() };
    const key = text ?? '';
    if (!sizes.byDraft.has(key)) {
      let value = null;
      try {
        const s = glue.layerSizes(scene.rig, text ?? undefined);
        value = { layerSize: [s[0], s[1]], ghostLayerSize: [s[2], s[3]], patternLayerSize: [s[4], s[5]] };
      } catch {
        // A rig that does not pack has no sizes.
      }
      sizes.byDraft.set(key, value);
    }
    return sizes.byDraft.get(key);
  }

  // The layer sizes of the scene as set, while a scene change is still being packed: the sizes the engine draws at once it is.
  // The playback cache lays out an entry from them before the capture that waits for the pack (host/web/play/controller.js).
  // A rig that does not pack keeps the sizes of the scene the engine holds.
  function pendingSizes() {
    if (!(packing || patch)) return null;
    return sizesAt(draft);
  }

  // The layer sizes the rig as set is drawn at with draft settings (host/web/gpu/draft.js, null for full quality), as sizesAt returns them.
  function layerSizes(settings) {
    return sizesAt(settings ? JSON.stringify(settings) : null);
  }

  // True when a render call drew nothing because the scene or the engine was not there yet; the frame is drawn when it is.
  let pendingRender = false;
  let hasScene = false;
  let stats = {};

  // The kept ghost meshes of the scene the engine holds by grid size, {gridSize: count}, from each ghost's spans.
  function gridSizes(st) {
    const out = {};
    for (const g of st.ghosts || []) {
      for (const [from, to, size] of g.spans || []) out[size] = (out[size] || 0) + to - from;
    }
    return out;
  }

  const noScatter = () => ({ ledger: [0, 0, 0], redistributed: [0, 0, 0], sampled: [0, 0, 0], landed: [0, 0, 0], inFrame: [0, 0, 0], points: 0, samples: 0 });

  function report(err) {
    const error = err instanceof Error ? err : new Error(String(err));
    engineCounts.errors += 1;
    console.error(`Lensed engine: ${error.message}`);
    if (onError) onError(error);
  }

  function applyView() {
    if (handle) handle.setView(viewGains.primary, viewGains.ghost, !!viewGains.plate.on, viewGains.plate.gain, viewDisplay);
  }

  // The error of a start that failed (the module load, the pipeline compile, or the engine's creation), or null; render throws it and stats.error holds its message.
  let startError = null;

  const ready = queued(async () => {
    ({ glue } = await loadEngineModule());
    if (disposed) return;
    await warmPipelines(glue, await engineDevice({ float16 }), float16);
    if (disposed) return;
    handle = await glue.createEngine(context ? context.canvas : undefined, float16);
    handle.setErrorHandler(report);
    engineCounts.engines += 1;
    applyView();
    handle.device().lost.then((info) => {
      lost = new Error(`GPU device lost (${info.reason || 'unknown'}): ${info.message}`);
      if (info.reason !== 'destroyed') console.error(`Lensed engine: ${lost.message}`);
    });
  }).catch((err) => {
    startError = new Error(`the engine did not start: ${(err && err.message) || err}`);
    if (!disposed) report(startError);
    throw startError;
  });
  ready.catch(() => {});

  // ---- Packing ----

  // The scene as set, as the Worker takes it: the rig and the emitters as JSON text, the plate, and the frame.
  const scene = {};
  // The parts set since the last pack was sent, or null.
  let patch = null;
  // True from a pack's send until its scene is set on the engine.
  let packing = false;
  // True while the scene the engine holds was packed before every field probe it reads had arrived; the Worker sends it again when they have.
  let refining = false;
  // Probe jobs running in the Worker's pool, as its last message counted them.
  let probeJobs = 0;
  let packError = null;
  // The error of a refined pack that failed, which settled() rejects with until the next pack is sent.
  let refineError = null;
  let scheduled = false;
  let sentAt = 0;
  // Those waiting for settled(), and those waiting for applied().
  let waiters = [];
  let appliedWaiters = [];
  let worker = null;
  // True when the next pack sends the whole scene, to a Worker that has none.
  let resend = false;
  // The check that the Worker answers while something is due from it, its timer, and the silence it allows.
  let watchdog = 0;
  let lastHeard = 0;
  let workerTimeout = WORKER_TIMEOUT_MS;

  // Ends a Worker that failed, died, or never started: it holds no scene, so the next scene change starts a new one with the whole scene, and everything waiting on it is rejected with `err`.
  function workerFailed(failedWorker, err) {
    if (worker !== failedWorker || !worker) return;
    worker.terminate();
    worker = null;
    clearTimeout(watchdog);
    watchdog = 0;
    patch = null;
    resend = true;
    refining = false;
    probeJobs = 0;
    for (const a of asks.values()) a.reject(err);
    asks.clear();
    finishPack(err, false);
  }

  // True while a pack, a refined pack, or an answer to a question is due from the Worker.
  const due = () => !!worker && (packing || refining || asks.size > 0);

  // Checks that the Worker answered within workerTimeout while something is due from it; a Worker that died without an error event never answers.
  function watch() {
    if (watchdog || !due()) return;
    const check = () => {
      watchdog = 0;
      if (!due()) return;
      const silent = performance.now() - lastHeard;
      if (silent >= workerTimeout) workerFailed(worker, new Error(`pack worker: no answer in ${Math.round(silent)} ms`));
      else watchdog = setTimeout(check, workerTimeout - silent);
    };
    watchdog = setTimeout(check, workerTimeout);
  }

  function startWorker() {
    const started = new Worker(new URL('./wasmPackWorker.js', import.meta.url), { type: 'module' });
    worker = started;
    lastHeard = performance.now();
    started.onmessage = (event) => {
      lastHeard = performance.now();
      packed(event.data);
      if (!due()) {
        clearTimeout(watchdog);
        watchdog = 0;
      }
      watch();
    };
    started.onerror = (event) => workerFailed(started, new Error(`pack worker: ${event.message || 'failed'}`));
    loadEngineModule().then(({ compiled }) => {
      if (worker === started) started.postMessage({ type: 'start', glue: moduleUrl(`${MODULE_NAME}.js`), module: compiled });
    }, (err) => workerFailed(started, new Error(`pack worker: the engine module did not load: ${(err && err.message) || err}`)));
  }

  function pump() {
    scheduled = false;
    if (packing || !patch || disposed) return;
    packing = true;
    // Every pack carries the frame number, which a frame change alone does not send, and the number of emitters of the rim loss ledger the Worker traces after it.
    // A Worker that holds no scene (a new one, or one whose packer was rebuilt) is sent every part of it, the draft settings and the cull headroom included.
    const send = { ...(resend ? { ...scene, draft, cullHeadroom } : patch), frame: scene.frame, rimLoss: RIM_LOSS_EMITTERS };
    if (profiling()) send.profile = true;
    sent = { emitters: scene.emitters ?? null, frame: scene.frame ?? null, rig: 'rig' in send || 'draft' in send || 'cullHeadroom' in send };
    patch = null;
    resend = false;
    refineError = null;
    if (!worker) startWorker();
    sentAt = performance.now();
    if (!due()) lastHeard = sentAt;
    worker.postMessage({ type: 'pack', ...send });
    watch();
  }

  function schedule() {
    if (scheduled) return;
    scheduled = true;
    queueMicrotask(pump);
  }

  function packed(message) {
    if (message.type === 'jobError') {
      // A job of the Worker failed and the pack went on without it.
      report(new Error(`pack worker: ${message.message}`));
    } else if (message.type === 'error') {
      // A refined pack that failed leaves the scene the engine holds as the last one.
      if (message.refine) refining = false;
      // A Worker whose packer was rebuilt after a panic holds no scene: the next pack sends the whole scene.
      if (message.reset) {
        resend = true;
        patch = patch || {};
      }
      finishPack(new Error(message.message), !!message.refine);
      if (message.reset) schedule();
    } else if (message.type === 'packed' && message.bytes) {
      // Every packed scene is set, in the order the Worker made them: each leaves out the tables the one before it carried.
      const refine = !!message.refine;
      queued(async () => {
        await ready;
        if (!handle) throw new Error('the engine is disposed');
        const tSet = performance.now();
        if (profiling()) glue.profile(true);
        await handle.setPacked(message.bytes);
        const setMs = performance.now() - tSet;
        const upload = profiling() ? JSON.parse(glue.takeProfile()) : null;
        if (Number.isFinite(scene.frame)) handle.setFrame(scene.frame);
        hasScene = true;
        flicker = !!message.flicker;
        quality = message.quality || 'full';
        packedHeadroom = message.headroom || 0;
        energies = message.energies || {};
        heldPack = message.pack;
        refining = !!message.provisional;
        probeJobs = message.jobs || 0;
        if (sent && !refine) {
          held = { emitters: sent.emitters, frame: sent.frame };
          if (sent.rig) rigSeq += 1;
        }
        packMs.pack = message.ms || 0;
        if (profiling()) (globalThis.LENSED_PACK_LOG ??= []).push({ ms: message.ms, bytes: message.bytes.byteLength, profile: { ...message.profile, ...upload }, setMs, sentAt, backAt: tSet, workerMs: message.total || 0, refine, provisional: !!message.provisional });
        packMs.energies = message.energyMs || 0;
        presentSettings = message.present || presentSettings;
        packSeq += 1;
        engineCounts.scenes += 1;
      }).then(() => finishPack(null, refine), (err) => {
        // The next packed scene carries every table again, in case this one was not read.
        if (worker) worker.postMessage({ type: 'forget' });
        finishPack(err, refine);
      });
    } else if (message.type === 'rimLoss') {
      rim = { pack: message.pack, list: message.list || [] };
      packMs.rimLoss = message.ms || 0;
    } else if (message.type === 'capture' || message.type === 'present' || message.type === 'failed') {
      const a = asks.get(message.id);
      asks.delete(message.id);
      if (a) (message.type === 'failed' ? a.reject(new Error(message.message)) : a.resolve({ bytes: message.bytes || null, pack: message.pack }));
    } else if (message.type === 'packed') {
      finishPack(null, !!message.refine);
    }
  }

  // Runs after a packed scene was set on the engine, or failed; `refine` is true for a scene the Worker sent again on its own.
  function finishPack(err, refine) {
    if (!refine) {
      packing = false;
      packError = err;
    } else {
      refineError = err;
    }
    if (err) {
      refining = false;
      report(err);
    }
    if (!refine && patch) pump();
    if (!packing && !patch) {
      rigPending = false;
      const release = (list) => {
        for (const w of list) (err ? w.reject(err) : w.resolve());
      };
      release(appliedWaiters.splice(0));
      if (!refining) release(waiters.splice(0));
    }
    if (!err && !disposed && !quiet) {
      if (pendingRender) draw();
      if (onChange) onChange();
    }
  }

  // Questions to the Worker about the last scene it packed, by id.
  const asks = new Map();
  let askSeq = 0;

  // Resolves to {bytes, pack}: the bytes the Worker answers `message` with, or null, and the number of the last pack it made, whose scene the bytes were packed for.
  function ask(message) {
    if (!worker) return Promise.reject(new Error('the pack worker is not running'));
    return new Promise((resolve, reject) => {
      askSeq += 1;
      if (!due()) lastHeard = performance.now();
      asks.set(askSeq, { resolve, reject });
      worker.postMessage({ ...message, id: askSeq });
      watch();
    });
  }

  // The calls of atFrame on this engine, which run one after another.
  let frameChain = Promise.resolve();

  // Runs `task` with the scene packed for frame number `n`, and packs it for the scene's own frame again afterwards.
  // While the rig's flicker is off the frame number changes no table, and the task runs on the scene as it is.
  // Calls on one engine run one at a time, so a call never draws at another call's frame or restores another call's frame as the scene's.
  function atFrame(n, task) {
    const run = frameChain.then(() => atFrameNow(n, task));
    frameChain = run.then(() => {}, () => {});
    return run;
  }

  async function atFrameNow(n, task) {
    await settled().catch(() => {});
    if (!flicker || !Number.isFinite(n) || n === scene.frame) return task();
    const kept = scene.frame;
    const set = (frame) => {
      scene.frame = frame;
      patch = { ...(patch || {}), frame };
      schedule();
    };
    quiet += 1;
    set(n);
    try {
      return await task();
    } finally {
      quiet -= 1;
      // A frame the page set meanwhile stays.
      if (scene.frame === n) set(kept);
    }
  }

  // Resolves when every scene change has been packed and set on the engine with every field probe it reads; rejects with the error of the last pack when it failed.
  // After dispose it resolves at once.
  function settled() {
    if (disposed) return Promise.resolve();
    if (!packing && !patch && !refining) {
      const err = packError || refineError;
      return err ? Promise.reject(err) : Promise.resolve();
    }
    return new Promise((resolve, reject) => waiters.push({ resolve, reject }));
  }

  // Resolves when the engine holds every scene change made so far, from provisional placements while probes are still being traced; rejects as settled does.
  function applied() {
    if (disposed) return Promise.resolve();
    if (!packing && !patch) return packError ? Promise.reject(packError) : Promise.resolve();
    return new Promise((resolve, reject) => appliedWaiters.push({ resolve, reject }));
  }

  // Sets the scene: plain data {rig, emitters, plate, frame}; fields left out keep their value.
  // The scene is packed in the Worker, and onChange is called when it is drawn from.
  function setScene(next = {}) {
    const part = {};
    if ('plate' in next) part.plate = next.plate ? { width: next.plate.width, height: next.plate.height, data: next.plate.data } : null;
    if ('rig' in next && next.rig) part.rig = JSON.stringify(next.rig);
    if ('emitters' in next) part.emitters = JSON.stringify(next.emitters || []);
    if ('frame' in next) part.frame = Number.isFinite(next.frame) ? next.frame : 0;
    if (part.rig && part.rig !== scene.rig) rigPending = true;
    // A part with the value the scene has is not packed again; a plate that is set counts as new, since its values are not compared.
    for (const key of Object.keys(part)) {
      if (key in scene && scene[key] === part[key] && !(key === 'plate' && part.plate)) delete part[key];
    }
    const keys = Object.keys(part);
    if (!keys.length) return;
    Object.assign(scene, part);
    // While the rig's flicker is off a frame number changes the noise and grain seed alone, which the engine takes without a pack.
    // A rig still being packed may turn the flicker on, so the frame then goes with the next pack.
    if (keys.length === 1 && keys[0] === 'frame' && !flicker && hasScene && !rigPending) {
      if (handle) handle.setFrame(part.frame);
      return;
    }
    patch = { ...(patch || {}), ...part };
    schedule();
  }

  // ---- Drawing ----

  function draw() {
    pendingRender = false;
    if (disposed || lost || startError) return;
    if (!handle) {
      pendingRender = true;
      return;
    }
    try {
      const drew = handle.render(Number.isFinite(lastView.exposure) ? lastView.exposure : undefined, lastView.isolate ?? undefined, lastView.radianceCap === false ? false : undefined);
      if (!drew) pendingRender = true;
      else {
        engineCounts.frames += 1;
        if (context) engineCounts.canvasFrames += 1;
      }
    } catch (err) {
      report(err);
    }
  }

  // Draws the layers and, with a canvas context, composites them to the canvas; view is {exposure, layerGains, isolate}, all optional.
  // A call made before the scene is packed, or while a readback runs, is drawn when the scene or the engine is there.
  // A call after the engine failed to start throws the error of the start.
  function render(view = {}) {
    if (startError) throw startError;
    lastView = view || {};
    if (lastView.layerGains) setViewGains(lastView.layerGains);
    draw();
  }

  // Runs a call that awaits the GPU, after the scene has settled.
  async function call(name, task) {
    await ready;
    await settled();
    return queued(async () => {
      if (!handle) throw new Error(`${name}: the engine is disposed`);
      if (lost) throw lost;
      try {
        return await task();
      } finally {
        if (pendingRender) draw();
      }
    });
  }

  // presented true reads the layers as the last render or present left them, without drawing them again.
  function readback({ exposure = 0, presented = false } = {}) {
    return call('readback', () => handle.readback(Number.isFinite(exposure) ? exposure : 0, presented ? true : undefined));
  }

  // Draws at full quality: a draft set on the engine is lifted for the call and set again after it, and the real quality stays.
  // The request's frame sets the flicker gain as well as the noise and grain.
  async function renderLayers(request = {}) {
    const kept = draft;
    const lift = !!kept && JSON.parse(kept).quality !== 'real';
    if (lift) setDraftText(null);
    try {
      return await atFrame(request.frame, () => call('renderLayers', () => handle.renderLayers(JSON.stringify(request))));
    } finally {
      if (lift) setDraftText(kept);
    }
  }

  // The rim loss ledger of the first RIM_LOSS_EMITTERS emitters of the scene the engine holds.
  // The Worker traces it once it has been idle after a pack (wasmPackWorker.js); a read before it has arrived returns an empty list and starts the trace at once.
  function rimLoss() {
    if (rim.pack === heldPack) return rim.list;
    if (worker && hasScene && !packing) worker.postMessage({ type: 'rimLoss' });
    return [];
  }

  // ---- Playback cache ----

  // The slots of a cache entry as the module takes them: [name, GPUTexture, scale] for each of `names` the entry holds.
  function slotList(slots, names) {
    return names.filter((name) => slots[name] && slots[name].texture).map((name) => [name, slots[name].texture, slots[name].scale || 1]);
  }

  // Draws the stages of `wantedStages` (a Set of cached stage names) that the entry has a slot for into the entry's textures, which the page made on the engine's device (ownDevice).
  // frameNumber is the entry's frame, whose flicker gain the emitters take; the scene's frame when left out.
  // Resolves to {provisional, cullExposure, plate, blurPending, starburstPending}; nothing is provisional or pending, since the scene is packed before it is drawn.
  async function capture(slots, wantedStages, frameNumber) {
    await ready;
    return atFrame(Number.isFinite(frameNumber) ? frameNumber : scene.frame, async () => {
      for (;;) {
        await settled();
        if (!hasScene) throw new Error('capture: no rig set');
        const seq = packSeq;
        const names = CACHE_SLOTS.filter((name) => wantedStages.has(name) && slots[name]);
        const post = names.filter((name) => POST_SLOTS.includes(name));
        // The post layers are drawn with their section enabled at gain 1, from tables the Worker packs for the scene it holds.
        const answer = post.length ? await ask({ type: 'capture', names: post }) : null;
        const tables = answer && answer.bytes;
        // A scene change made while the Worker answered is packed first, and the tables asked for again.
        if (packing || patch || packSeq !== seq || (answer && answer.pack !== heldPack)) continue;
        const headroom = cullHeadroom;
        const result = await queued(() => {
          if (!handle) throw new Error('capture: the engine is disposed');
          if (lost) throw lost;
          return handle.capture(slotList(slots, names), names, tables || undefined);
        });
        return { provisional: false, cullExposure: result.exposure + headroom, plate: !!result.plate, blurPending: null, starburstPending: false };
      }
    });
  }

  // The emitters of cache entries as JSON text, by the list itself.
  const emitterText = new WeakMap();
  // The sensor stage tables of presented entries, by frame number: {seq, emitters, bytes}, with seq the rig change they were packed for.
  const presentTables = new Map();

  // The sensor stage tables of a present: {bytes, check}, with bytes null when the scene's own tables serve (the halation is off, or the entry has the scene's emitters at the scene's flicker frame), and check() true while they still serve the scene the engine holds.
  async function sensorTables(list, number) {
    if (!presentSettings.halation) {
      const seq = packSeq;
      return { bytes: null, check: () => packSeq === seq || !presentSettings.halation };
    }
    let text = emitterText.get(list);
    if (!text) {
      text = JSON.stringify(list);
      emitterText.set(list, text);
    }
    const own = () => text === held.emitters && (!flicker || number === held.frame);
    if (own()) return { bytes: null, check: own };
    const kept = presentTables.get(number);
    if (kept && kept.seq === rigSeq && kept.emitters === list) {
      const seq = rigSeq;
      return { bytes: kept.bytes, check: () => rigSeq === seq && !own() };
    }
    const seq = rigSeq;
    const answer = await ask({ type: 'present', emitters: text, frame: number });
    // Tables of a scene the engine does not hold yet, or of a rig it no longer holds, are asked for again.
    const check = () => answer.pack === heldPack && rigSeq === seq && !own();
    if (check()) {
      if (presentTables.size >= PRESENT_TABLES) presentTables.delete(presentTables.keys().next().value);
      presentTables.set(number, { seq, emitters: list, bytes: answer.bytes });
    }
    return { bytes: answer.bytes, check };
  }

  // Rebuilds the layers from a playback cache entry's slots and composites them to the canvas.
  // frame is {emitters, plate, number}: the emitters the entry was drawn with, whether it holds a plate layer, and its frame number.
  // The post layers are added at the gains of the rig set last, and the sensor stage, sensor dust, and sensor response run with that rig.
  // A present waits for a rig, draft, or cull headroom that is still being packed; a pack of other emitters, another plate, or another frame (a capture of the background fill) does not hold it.
  // The halation tables of the entry are asked of the Worker outside the queue of the module, and the frame is drawn in it only while they serve the scene the engine holds; else they are asked for again once the engine holds the Worker's scene.
  async function present(slots, frame = {}) {
    await ready;
    for (let again = false; ; again = true) {
      if (rigPending || !hasScene || again) await applied();
      if (!hasScene || disposed) return;
      const number = Number.isFinite(frame.number) ? frame.number : (scene.frame ?? 0);
      const sensor = await sensorTables(frame.emitters || [], number);
      const drew = await queued(async () => {
        if (!handle) return true;
        if (lost) throw lost;
        // The tables are checked inside the queue, where no pack is set on the engine between the check and the draw.
        if (!sensor.check()) return false;
        const g = presentSettings;
        const shown = handle.present(slotList(slots, CACHE_SLOTS), !!frame.plate, number, new Float64Array([g.starburst, g.glare, g.contamination, g.edgeScatter]), sensor.bytes || undefined);
        if (shown) {
          pendingRender = false;
          engineCounts.frames += 1;
          if (context) engineCounts.canvasFrames += 1;
        }
        return true;
      });
      if (drew) return;
    }
  }

  function setDraftText(text) {
    if (text === draft) return;
    draft = text;
    rigPending = true;
    patch = { ...(patch || {}), draft: text };
    schedule();
  }

  // Sets draft quality (settings of host/web/gpu/draft.js; the real quality when its quality field is "real") or full quality (null); the scene is packed again at it.
  function setDraft(settings) {
    setDraftText(settings ? JSON.stringify(settings) : null);
  }

  // Sets the stops added to render.exposure for ghosts.minEnergy culling; 0 restores the rig's own culling.
  function setCullHeadroom(stops) {
    const next = Number.isFinite(stops) && stops > 0 ? stops : 0;
    if (next === cullHeadroom) return;
    cullHeadroom = next;
    rigPending = true;
    patch = { ...(patch || {}), cullHeadroom: next };
    schedule();
  }

  // Sets the host's display transform, or clears it with null: {size, data, shaperMinStops, shaperRangeStops, toLut}.
  // The canvas draws through it while the display is "host".
  function setHostView(view) {
    return queued(async () => {
      await ready;
      if (!handle) return;
      if (!view) handle.setHostView(0, undefined, 0, 0, new Float32Array(9));
      else handle.setHostView(view.size, view.data instanceof Float32Array ? view.data : new Float32Array(view.data), view.shaperMinStops, view.shaperRangeStops, new Float32Array(view.toLut.flat()));
    });
  }

  function setViewGains(gains = {}) {
    if (typeof gains.primary === 'number') viewGains.primary = gains.primary;
    if (typeof gains.ghost === 'number') viewGains.ghost = gains.ghost;
    if (gains.plate) viewGains.plate = { ...viewGains.plate, ...gains.plate };
    applyView();
  }

  function setView(view = {}) {
    if (view.display === 'clip' || view.display === 'rolloff' || view.display === 'host') viewDisplay = view.display;
    setViewGains(view.layerGains || {});
  }

  function dispose() {
    disposed = true;
    if (worker) worker.terminate();
    worker = null;
    clearTimeout(watchdog);
    watchdog = 0;
    const err = new Error('the engine is disposed');
    for (const a of asks.values()) a.reject(err);
    asks.clear();
    for (const w of [...waiters.splice(0), ...appliedWaiters.splice(0)]) w.resolve();
    queued(() => {
      if (!handle) return;
      handle.dispose();
      handle.free();
      handle = null;
    });
  }

  return {
    setScene,
    render,
    readback,
    renderLayers,
    dispose,
    setView,
    setHostView,
    setDraft,
    layerSizes,
    capture,
    present,
    setCullHeadroom,
    ready,
    settled,
    applied,
    // The counts of the scene and the last frame.
    // provisional is true while a scene change is being packed or a field probe the scene reads has not arrived, and the layer sizes are then those of the scene as set; rimLoss is read as rimLoss above describes.
    get stats() {
      if (handle) {
        try {
          stats = JSON.parse(handle.stats());
        } catch {
          // The last stats stay.
        }
      }
      return {
        engine: 'rust', primaryMeshes: 0, ghostMeshes: 0, coarseMeshes: [0, 0], gridSizes: {}, chunks: 0, chunkMeshes: 0, layerFormat: '', ghostPreScale: 1,
        layerSize: [0, 0], ghostLayerSize: [0, 0], patternLayerSize: [0, 0], float32Blendable: !float16, plate: null, ghosts: [],
        ...stats,
        ...(pendingSizes() || {}),
        gridSizes: gridSizes(stats),
        // The splat count and the energy accounting of the edge scatter of the scene the engine holds (core/edgescatter.js), zero while it draws no splat.
        edgeScatter: { splats: stats.edgeScatter ? stats.edgeScatter.splats : 0, accounting: (stats.edgeScatter && stats.edgeScatter.accounting) || noScatter() },
        ghosts: (stats.ghosts || []).map((g) => ({ ...g, energy: energies[g.id] ?? 0 })),
        error: startError ? startError.message : null,
        cullHeadroom, packedHeadroom, plateDrawn: !!(stats.plate && !lastView.isolate), provisional: packing || !!patch || refining, quality, draft: quality === 'draft' ? stats.drawn || null : null, probeJobs: probeJobs + (packing ? 1 : 0),
        get rimLoss() {
          return rimLoss();
        },
        packMs: { ...packMs },
      };
    },
    // Resolves to the GPUDevice the engine draws with.
    ownDevice: () => ready.then(() => (handle ? handle.device() : null)),
    // The GPUDevice the engine draws with, or null before ready.
    get device() {
      return handle ? handle.device() : null;
    },
    get onChange() {
      return onChange;
    },
    set onChange(fn) {
      onChange = typeof fn === 'function' ? fn : null;
    },
    get onError() {
      return onError;
    },
    set onError(fn) {
      onError = typeof fn === 'function' ? fn : null;
    },
    // Resolves when the GPU has finished the submitted work.
    done: () => call('done', () => handle.done()),
    // Makes a fault for the checks of the error paths: a GPU fault ("validation", "uncaptured", or "lost"), or a fault of the pack Worker ("panic", "rim", "pool", "afterPack", "die", or "probeDie", wasmPackWorker.js).
    // "timeouts" shortens the silence the engine allows its Worker to 1500 ms and the time the Worker allows a job of its pool to 500 ms.
    debugFault: (kind) => {
      if (['panic', 'rim', 'pool', 'afterPack', 'die', 'probeDie', 'timeouts'].includes(kind)) {
        if (kind === 'timeouts') {
          workerTimeout = 1500;
          clearTimeout(watchdog);
          watchdog = 0;
          watch();
        }
        if (!worker) startWorker();
        worker.postMessage({ type: 'fault', kind });
        return Promise.resolve();
      }
      return call('debugFault', () => handle.debugFault(kind));
    },
  };
}
