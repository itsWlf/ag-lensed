// Packs scenes for host/web/gpu/wasmEngine.js off the main thread, with the WebAssembly module of the Rust engine.
// {type: "start", glue, module} instantiates the module from the page's compiled WebAssembly.Module; `glue` is the URL of its JavaScript glue.
// {type: "pack", rig, emitters, plate, frame, draft, cullHeadroom} sets the parts given (a part left out keeps its value) and packs the scene; `draft` is draft settings as JSON text or null, and `cullHeadroom` stops.
// The answer is {type: "packed", pack, bytes, ms, energies, flicker, quality, present, provisional, jobs}, with `pack` the number of the pack and `bytes` the Uint8Array WebEngine.setPacked takes (transferred), or null while no rig is set, or {type: "error", message}.
// `present` is what a present reads from the rig ({starburst, glare, contamination, edgeScatter}: each layer's gain, 0 while its section is off, and halation: whether it is on).
//
// Field probes.
// The pack traces the direct path's field probes itself and leaves every other path's to a pool of Workers (wasmProbeWorker.js): the cores of the machine minus 2, at least 1 and at most PROBE_WORKERS_MAX.
// A pack made before a probe it reads has arrived places that path from the nearest probed field angle and is answered with `provisional` true; `jobs` is the number of probe jobs running.
// As the jobs the scene waits for land, the scene is packed again and posted as {type: "packed", refine: true, ...}, at most once per REFINE_MS (or four times the last pack's time, when that is longer) and once more when the last one has landed, with `provisional` false.
// The starburst's patterns (the iris pattern, the iris patterns of lamp spectra, and the field buckets of starburst.fieldDependent), the glare kernel, the lens contamination model, and the lens blur atlas are built in Workers of the pool as well, at most STARBURST_FIELD_WORKERS_MAX at a time.
// A pack made before one has arrived draws the starburst from the last iris pattern and the glare with the last kernel (neither before the first), a lamp emitter with the smooth iris pattern, a field bucket as the iris pattern, the lens contamination section of the last pack (none before the first), and the plate without the lens blur, and is provisional too.
// When the pool cannot start, every pack traces its probes and builds these tables itself.
//
// Texture images.
// Each texture path the rig names (sensor.dust.texture and the contamination textures) is fetched once by its path from the repository root, decoded to 8 bit RGBA, and handed to the packer and to every probe Worker, which keep it as gray values.
// A pack made while an image the rig names is loading leaves its component out and is provisional; the scene is packed again when the image has arrived.
// An image that fails to load is reported as {type: "error", refine: true}, and its component stays out.
//
// A pack message with `rimLoss` (a number of emitters) is followed by {type: "rimLoss", pack, list, ms}, the rim loss ledger of the first `rimLoss` emitters of the last settled pack, once no message has arrived for RIM_LOSS_IDLE_MS; RIM_LOSS_PATHS paths are traced per task, and a newer pack ends the job.
// {type: "rimLoss"} starts the waiting job at once.
// {type: "forget"} makes the next packed scene carry every table: the bytes of a packed scene leave out the tables the scene before carried, which the engine holds unless it failed to read that scene.
// {type: "capture", id, names} is answered with {type: "capture", id, pack, bytes}: the tables WebEngine.capture draws the post stages `names` of the last scene packed from, or null when the scene's own tables serve.
// {type: "present", id, emitters, frame} is answered with {type: "present", id, pack, bytes}: the sensor stage tables of the last scene packed with a playback cache entry's emitters (JSON text) at its frame number, as WebEngine.present takes them.
// `pack` is the number of the last pack made, which every pack takes, also one that failed after its bytes, so the answer names the scene its tables were packed for.
// A capture or present message that fails is answered with {type: "failed", id, message}.
//
// Errors.
// A pack that fails is answered with {type: "error", refine, message}; a failed rim loss job, probe job, or stage job of the pool with {type: "jobError", message}, after which the pack goes on without it (a failed pool job stops the pool, and the pack traces and builds itself).
// A panic of the module aborts the call and leaves the packer borrowed, so every later call of it would fail: the Worker then makes a new instance of the module and a new packer, hands it the texture images it holds, and adds `reset: true` to the error, which asks the engine for the whole scene again.
// A pack that fails after the packer made its bytes makes the packer forget which tables the engine holds, so the next packed scene carries every table.
// A job of the pool that has not landed after JOB_TIMEOUT_MS stops the pool, as a failed job does: a Worker of the pool that died without an error event never answers.
// {type: "fault", kind} makes a fault for the checks of the error paths: "panic" a panic of the packer, "rim" a failed rim loss job, "pool" a failed probe job, "afterPack" a failure after the next pack made its bytes, "die" this Worker closing itself at the next pack without an error event, "probeDie" a Worker of the pool closing itself at its next job, and "timeouts" a JOB_TIMEOUT_MS of 500 ms.
// Each packed scene reports `headroom`, the cull headroom the packer holds.

import { PROBE_WORKERS_MAX, MAX_WORKER_LENSES, STARBURST_FIELD_WORKERS_MAX } from './constants.js';

// The time without a message after which the rim loss ledger of the last pack is traced, and the paths traced per task.
const RIM_LOSS_IDLE_MS = 150;
const RIM_LOSS_PATHS = 8;
// The shortest time between two refined packs while probe jobs are still running, and the time the last pack took.
const REFINE_MS = 50;
let lastPackMs = 0;
// The longest time a job of the pool may take before the pool is stopped, and the check that runs while a job is out.
let JOB_TIMEOUT_MS = 60000;
let jobCheck = 0;

// The wait before the next refined pack: none once every job the scene waits for has landed, else REFINE_MS or four times the last pack's time, so a scene that is slow to pack spends most of its time on its jobs.
const refineWait = () => (packer.provisional() ? Math.max(REFINE_MS, 4 * lastPackMs) : 0);

let packer = null;
let module = null;
// What the probe Workers are started with.
let moduleStart = null;
// The number of the last pack, and the rim loss job that follows it: {pack, count, next, from, list, ms, timer}, or null.
let packs = 0;
let rim = null;
// The number of emitters of the rim loss ledger the last pack message asked for, and whether packs are profiled.
let rimCount = 0;
let profiled = false;
// The instance of the module the packer belongs to, counted up by each rebuild, and the rebuild running, or null.
let instance = 0;
let rebuilding = null;
// A fault the checks asked for that the next rim loss job, pool job, or pack takes.
let fault = null;
// The cull headroom set on the packer, which a new packer holds as 0.
let headroom = 0;

// ---- Probe pool ----

// The probe Workers, each {worker, job, stage}: job is the id of the probe job it runs or 0, and stage the {kind, id} of the stage job it runs or null.
let pool = null;
let poolFailed = false;
// Lens keys registered in the probe Workers, oldest first.
const registered = [];
let refineTimer = 0;

function startPool() {
  if (pool || poolFailed) return;
  if (typeof Worker === 'undefined') {
    poolFailed = true;
    return;
  }
  const cores = (typeof navigator !== 'undefined' && navigator.hardwareConcurrency) || 4;
  const count = Math.max(1, Math.min(PROBE_WORKERS_MAX, cores - 2));
  try {
    pool = [];
    for (let i = 0; i < count; i++) {
      const worker = new Worker(new URL('./wasmProbeWorker.js', import.meta.url), { type: 'module' });
      const slot = { worker, job: 0, stage: null };
      worker.onmessage = (e) => landed(slot, e.data);
      worker.onerror = () => failPool();
      worker.postMessage({ type: 'start', ...moduleStart });
      pool.push(slot);
    }
    packer.deferProbes(true);
  } catch {
    failPool();
  }
}

// Stops the pool: every pack traces its own probes from here on, and a scene that waits for probes is packed again.
function failPool() {
  if (poolFailed) return;
  poolFailed = true;
  clearTimeout(jobCheck);
  jobCheck = 0;
  const list = pool || [];
  pool = null;
  for (const slot of list) {
    slot.worker.terminate();
    if (slot.job && slot.instance === instance) packer.insertProbes(slot.job, undefined);
    if (slot.stage && slot.stage.instance === instance) packer.insertStageJob(slot.stage.kind, slot.stage.id, undefined);
  }
  if (!packer) return;
  const waiting = packer.provisional();
  packer.deferProbes(false);
  if (waiting) refineSoon(0);
}

// Hands a job to every idle probe Worker while jobs are left.
function pumpJobs() {
  if (!pool) return;
  // Stage jobs (starburst patterns, the glare kernel, the lens contamination model, the lens blur atlas) go to idle Workers first, to at most STARBURST_FIELD_WORKERS_MAX of them and never to all, so probe jobs keep running.
  const most = Math.max(1, Math.min(STARBURST_FIELD_WORKERS_MAX, pool.length - 1));
  while (pool.filter((s) => s.stage).length < most) {
    const slot = pool.find((s) => !s.job && !s.stage);
    const job = slot && packer.nextStageJob();
    if (!job) break;
    slot.stage = { kind: job.kind, id: job.id, instance };
    slot.since = performance.now();
    slot.worker.postMessage({ type: 'stage', kind: job.kind, id: job.id, rig: job.rig, lambdas: job.lambdas, bucket: job.bucket, lamp: job.lamp });
  }
  watchJobs();
  for (const slot of pool) {
    if (slot.job || slot.stage) continue;
    const job = packer.nextProbeJob();
    if (!job) return;
    if (!registered.includes(job.lens)) {
      const rig = packer.probeRig(job.lens);
      for (const s of pool) s.worker.postMessage({ type: 'lens', id: job.lens, rig });
      registered.push(job.lens);
      while (registered.length > MAX_WORKER_LENSES) {
        const old = registered.shift();
        for (const s of pool) s.worker.postMessage({ type: 'drop', id: old });
      }
    }
    slot.job = job.id;
    slot.instance = instance;
    slot.since = performance.now();
    if (fault === 'probeDie') {
      fault = null;
      slot.worker.postMessage({ type: 'die' });
    }
    slot.worker.postMessage({ type: 'job', id: job.id, lens: job.lens, k: job.k, from: job.from, to: job.to, input: job.input }, job.input ? [job.input.buffer] : []);
  }
  watchJobs();
}

// Stops the pool when a job has been out longer than JOB_TIMEOUT_MS, and checks again while jobs are out.
function checkJobs() {
  jobCheck = 0;
  if (!pool) return;
  const now = performance.now();
  const late = pool.find((s) => (s.job || s.stage) && now - s.since > JOB_TIMEOUT_MS);
  if (late) {
    self.postMessage({ type: 'jobError', message: `${late.stage ? `${late.stage.kind} job` : 'probe job'}: no answer from its Worker in ${JOB_TIMEOUT_MS} ms` });
    failPool();
    return;
  }
  if (pool.some((s) => s.job || s.stage)) jobCheck = setTimeout(checkJobs, Math.min(1000, JOB_TIMEOUT_MS / 4));
}

// Starts the check of the jobs that are out, unless it runs.
function watchJobs() {
  if (!jobCheck && pool && pool.some((s) => s.job || s.stage)) jobCheck = setTimeout(checkJobs, Math.min(1000, JOB_TIMEOUT_MS / 4));
}

// Reports the failure of a job of the pool: the job's message, or the fault the checks asked for.
function jobFailed(m) {
  self.postMessage({ type: 'jobError', message: `${m.type === 'stage' ? `${m.kind} job` : 'probe job'}: ${m.message || 'failed'}` });
}

function landed(slot, m) {
  if (!pool) return;
  if (fault === 'pool' && m.bytes) {
    fault = null;
    m = { ...m, bytes: null, message: 'a fault the checks asked for' };
  }
  if (m.type === 'stage') {
    const stale = !slot.stage || slot.stage.instance !== instance;
    slot.stage = null;
    // A job handed out by a packer that was rebuilt since belongs to no packer.
    if (stale) {
      pumpJobs();
      return;
    }
    try {
      // A stage job that failed in its Worker stops the pool, and the pack builds the table and reports its error.
      if (!m.bytes) {
        jobFailed(m);
        packer.insertStageJob(m.kind, m.id, undefined);
        failPool();
        return;
      }
      if (packer.insertStageJob(m.kind, m.id, m.bytes)) refineSoon(refineWait());
    } catch (err) {
      failed(err, true);
    }
    pumpJobs();
    return;
  }
  if (m.type !== 'result') return;
  slot.job = 0;
  if (slot.instance !== instance) {
    pumpJobs();
    return;
  }
  try {
    // A job that failed in its Worker is given back, and the pool is stopped so the pack traces the probe and reports its error.
    if (!m.bytes) {
      jobFailed(m);
      packer.insertProbes(m.id, undefined);
      failPool();
      return;
    }
    if (packer.insertProbes(m.id, m.bytes)) refineSoon(refineWait());
  } catch (err) {
    failed(err, true);
  }
  pumpJobs();
}

// Packs the scene again after `ms`; a wait of 0 replaces a longer one.
function refineSoon(ms) {
  if (refineTimer && ms > 0) return;
  clearTimeout(refineTimer);
  refineTimer = setTimeout(() => {
    refineTimer = 0;
    try {
      pack(true);
    } catch (err) {
      failed(err, true);
    }
  }, ms);
}

// ---- Texture images ----

// The state of each texture path asked for: "loading", "loaded", or "failed", and the decoded images, which a rebuilt packer is handed again.
const textures = new Map();
const images = new Map();

// Fetches the image at a path from the repository root and decodes it to {width, height, rgba}.
async function decodeTexture(path) {
  const url = new URL(`../../../${path.replace(/^\/+/, '')}`, import.meta.url);
  const res = await fetch(url, { cache: 'no-store' });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const bitmap = await createImageBitmap(await res.blob(), { colorSpaceConversion: 'none', premultiplyAlpha: 'none' });
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
  const ctx = canvas.getContext('2d');
  ctx.drawImage(bitmap, 0, 0);
  const rgba = new Uint8Array(ctx.getImageData(0, 0, bitmap.width, bitmap.height).data.buffer);
  return { width: bitmap.width, height: bitmap.height, rgba };
}

// Starts loading every texture path of the rig as set that has not been asked for.
function requestTextures() {
  for (const path of packer.texturePaths()) {
    if (textures.has(path)) continue;
    textures.set(path, 'loading');
    decodeTexture(path).then(({ width, height, rgba }) => {
      images.set(path, { width, height, rgba });
      packer.setImage(path, width, height, rgba);
      if (pool) for (const slot of pool) slot.worker.postMessage({ type: 'image', path, width, height, rgba });
      textures.set(path, 'loaded');
    }).catch((err) => {
      textures.set(path, 'failed');
      failed(new Error(`texture ${path}: ${(err && err.message) || err}`), true);
    }).finally(() => refineSoon(0));
  }
}

// True while an image the rig as set names is loading.
const texturesLoading = () => packer.texturePaths().some((path) => textures.get(path) === 'loading');

// ---- Rim loss ----

// Traces a few paths of the rim loss job and posts the ledger when it is whole.
function rimStep() {
  const job = rim;
  if (!job) return;
  job.timer = 0;
  const t0 = performance.now();
  try {
    const more = () => job.next < packer.emitterCount() && job.list.length < job.count;
    if (more()) {
      if (packer.rimLossWarm(job.next, job.from, RIM_LOSS_PATHS)) {
        job.from += RIM_LOSS_PATHS;
      } else {
        const entry = JSON.parse(packer.rimLossAt(job.next));
        if (entry) job.list.push(entry);
        job.next += 1;
        job.from = 0;
      }
    }
    job.ms += performance.now() - t0;
    if (more()) {
      job.timer = setTimeout(rimStep, 0);
      return;
    }
    if (fault === 'rim') {
      fault = null;
      throw new Error('a fault the checks asked for');
    }
  } catch (err) {
    // The ledger is posted as far as it was traced, and the failure is reported.
    self.postMessage({ type: 'jobError', message: `rim loss: ${(err && err.message) || err}` });
    if (panicked(err)) rebuild();
  }
  rim = null;
  self.postMessage({ type: 'rimLoss', pack: job.pack, list: job.list, ms: job.ms });
}

// ---- Packing ----

let started = null;
let start = null;
const starting = new Promise((resolve, reject) => { start = { resolve, reject }; });

// True for the error a panic of the module leaves: the abort of the call, or a later call of the packer it left borrowed.
function panicked(err) {
  return err instanceof WebAssembly.RuntimeError || /recursive use of an object|already borrowed|attempted to take ownership/i.test(String(err && err.message));
}

// Makes a new instance of the module and a new packer after a panic, and hands it the texture images and the probe deferral the Worker holds.
// The probe Workers forget the lenses of the old packer, and the jobs it handed out are dropped as they land.
function rebuild() {
  if (rebuilding) return rebuilding;
  instance += 1;
  rebuilding = (async () => {
    clearTimeout(refineTimer);
    refineTimer = 0;
    if (rim) clearTimeout(rim.timer);
    rim = null;
    module = await import(`${moduleStart.glue}${moduleStart.glue.includes('?') ? '&' : '?'}instance=${instance}`);
    await module.default({ module_or_path: moduleStart.module });
    if (profiled) module.profile(true);
    packer = new module.ScenePacker();
    headroom = 0;
    if (pool) packer.deferProbes(true);
    for (const [path, { width, height, rgba }] of images) packer.setImage(path, width, height, rgba);
    if (pool) for (const s of pool) for (const id of registered) s.worker.postMessage({ type: 'drop', id });
    registered.length = 0;
  })().finally(() => {
    rebuilding = null;
  });
  return rebuilding;
}

function failed(err, refine = false) {
  const reset = panicked(err);
  self.postMessage({ type: 'error', refine, reset, message: String((err && err.message) || err) });
  if (reset) rebuild();
}

// Packs the scene as set and posts it; `refine` marks a pack no message asked for.
function pack(refine) {
  if (rim) clearTimeout(rim.timer);
  rim = null;
  clearTimeout(refineTimer);
  refineTimer = 0;
  const t0 = performance.now();
  const bytes = packer.pack() || null;
  const ms = performance.now() - t0;
  // Every pack the packer made takes a number, also one that fails below, so a capture or present answer names the scene its tables were packed for.
  packs += 1;
  lastPackMs = ms;
  // The packer counts the tables of `bytes` as held by the engine; when the scene is not posted, it forgets them.
  let message;
  try {
    if (fault === 'afterPack') {
      fault = null;
      throw new Error('a fault the checks asked for');
    }
    const energies = bytes ? JSON.parse(packer.energies()) : null;
    const present = bytes ? JSON.parse(packer.presentSettings()) : null;
    const provisional = bytes ? packer.provisional() || texturesLoading() : false;
    message = { type: 'packed', refine, pack: packs, bytes, ms, energyMs: performance.now() - t0 - ms, energies, present, provisional, jobs: packer.probeJobs(), flicker: packer.flicker(), quality: packer.quality(), headroom };
    if (profiled) {
      message.profile = JSON.parse(module.takeProfile());
      message.total = performance.now() - t0;
    }
  } catch (err) {
    if (!panicked(err)) packer.forgetSent();
    throw err;
  }
  // The ledger is traced for a settled scene: a provisional one is packed again when its probes have landed.
  if (bytes && rimCount > 0 && !message.provisional) rim = { pack: packs, count: rimCount, next: 0, from: 0, list: [], ms: 0, timer: setTimeout(rimStep, RIM_LOSS_IDLE_MS) };
  self.postMessage(message, bytes ? [bytes.buffer] : []);
  pumpJobs();
}

self.onmessage = async (event) => {
  const m = event.data;
  if (m.type === 'start') {
    if (started) return;
    started = true;
    try {
      moduleStart = { glue: m.glue, module: m.module };
      module = await import(m.glue);
      await module.default({ module_or_path: m.module });
      packer = new module.ScenePacker();
      start.resolve();
    } catch (err) {
      start.reject(err);
    }
  } else if (m.type === 'fault') {
    await starting;
    if (rebuilding) await rebuilding;
    if (m.kind === 'panic') {
      try {
        packer.debugPanic('a fault the checks asked for');
      } catch (err) {
        failed(err, true);
      }
    } else if (m.kind === 'timeouts') {
      JOB_TIMEOUT_MS = 500;
    } else {
      fault = m.kind;
    }
  } else if (m.type === 'forget') {
    if (packer) packer.forgetSent();
  } else if (m.type === 'rimLoss') {
    if (rim && rim.timer) {
      clearTimeout(rim.timer);
      rimStep();
    }
  } else if (m.type === 'pack') {
    try {
      await starting;
      if (rebuilding) await rebuilding;
      if ('profile' in m) {
        profiled = !!m.profile;
        module.profile(profiled);
      }
      startPool();
      packer.set(m.rig, m.emitters, m.plate, m.frame);
      requestTextures();
      if ('draft' in m) packer.setDraft(m.draft ?? undefined);
      if ('cullHeadroom' in m) {
        packer.setCullHeadroom(m.cullHeadroom);
        headroom = m.cullHeadroom > 0 ? m.cullHeadroom : 0;
      }
      rimCount = m.rimLoss > 0 ? m.rimLoss : 0;
      if (fault === 'die') {
        fault = null;
        self.close();
        return;
      }
      pack(false);
    } catch (err) {
      failed(err);
    }
  } else if (m.type === 'capture' || m.type === 'present') {
    try {
      await starting;
      if (rebuilding) await rebuilding;
      const bytes = (m.type === 'capture' ? packer.captureStages(m.names) : packer.presentStages(m.emitters, m.frame)) || null;
      self.postMessage({ type: m.type, id: m.id, pack: packs, bytes }, bytes ? [bytes.buffer] : []);
    } catch (err) {
      self.postMessage({ type: 'failed', id: m.id, message: String((err && err.message) || err) });
      if (panicked(err)) failed(err, true);
    }
  }
};
