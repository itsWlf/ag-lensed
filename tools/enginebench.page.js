// The page side of tools/enginebench.mjs: times the page's engine (host/web/gpu/wasmEngine.js) on the gate scenes of tools/gatescenes.mjs and checks its error paths.
// module=<path from the repository root> loads the engine wrapper from another file, for a comparison with another build.
// tools/enginebench.html loads this module, which sets window.bench when it is ready and window.benchStart when the URL carries start=1.

const engineModulePath = new URLSearchParams(location.search).get('module') || 'host/web/gpu/wasmEngine.js';
const moduleStart = performance.now();
// profile=1 records the stage times of every packed scene (host/web/gpu/wasmEngine.js), which the settle step returns as `packs`.
if (new URLSearchParams(location.search).get('profile')) globalThis.LENSED_PACK_PROFILE = true;

let parts = null;
// Loads the modules, the core's WebAssembly module, and the page device once.
async function load() {
  if (!parts) {
    const [{ scene, floatStats }, { requestDevice }, engineModule, { loadWasm }] = await Promise.all([
      import('./gatescenes.mjs'), import('../host/web/gpu/device.js'), import(`../${engineModulePath}`), import('../host/web/wasmLoader.js'),
    ]);
    await loadWasm();
    const dgauss = await (await fetch('../lenses/dgauss.50mm.json', { cache: 'no-store' })).json();
    const device = await requestDevice();
    parts = { scene, floatStats, device, createEngine: engineModule.createEngine, counts: engineModule.engineCounts || null, onDeviceError: engineModule.onDeviceError || null, dgauss };
  }
  return parts;
}

function gateScene(name) {
  return name === 'bare' ? parts.scene('emitter', parts.dgauss, { stages: [] }) : parts.scene(name, parts.dgauss);
}

// The packed scenes recorded with profile=1 since the last call, one line each with the stage times of at least `least` ms.
function packLog(least) {
  const list = globalThis.LENSED_PACK_LOG || [];
  globalThis.LENSED_PACK_LOG = [];
  return list.map((p) => `${p.refine ? 'refined ' : ''}pack${p.provisional ? ' (provisional)' : ''} ${p.ms.toFixed(1)} ms, worker ${p.workerMs.toFixed(1)} ms, set ${p.setMs.toFixed(1)} ms, ${p.bytes} bytes: ${Object.entries(p.profile || {}).filter(([k, v]) => v[0] >= least && !k.startsWith('count.')).map(([k, v]) => `${k} ${v[0].toFixed(1)}`).join(', ')}`);
}

// Resolves when the GPU has finished the engine's submitted work.
function done(engine) {
  return engine.done();
}

function summary(ms) {
  const s = [...ms].sort((a, b) => a - b);
  return { min: s[0], median: s[s.length >> 1], max: s[s.length - 1], n: s.length };
}

// Measures the longest time the main thread did not answer a message, from start() to stop().
function blockMonitor() {
  const channel = new MessageChannel();
  let last = 0;
  let longest = 0;
  let running = false;
  channel.port1.onmessage = () => {
    if (!running) return;
    const now = performance.now();
    longest = Math.max(longest, now - last);
    last = now;
    channel.port2.postMessage(0);
  };
  return {
    start() {
      running = true;
      longest = 0;
      last = performance.now();
      channel.port2.postMessage(0);
    },
    stop() {
      running = false;
      return Math.max(longest, performance.now() - last);
    },
  };
}

// Sets a scene on a new engine and times it: the time to settled with a settled frame finished, the longest main thread block in that time, and then the same for a change of the iris.
async function settle(name) {
  await load();
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  const monitor = blockMonitor();
  const timed = async (change) => {
    monitor.start();
    const t0 = performance.now();
    change();
    // The first frame that shows the change: the engine holds it once it is packed (applied), from provisional placements while probes are traced.
    await engine.applied();
    engine.render({});
    // The engine's own done() waits for the settled scene, so the frame is waited for on its device.
    await (await engine.ownDevice()).queue.onSubmittedWorkDone();
    const firstFrameMs = performance.now() - t0;
    await engine.settled();
    const settledMs = performance.now() - t0;
    engine.render({});
    await done(engine);
    return { firstFrameMs, settledMs, frameDoneMs: performance.now() - t0, longestBlockMs: monitor.stop() };
  };
  const sc = gateScene(name);
  const first = await timed(() => engine.setScene(sc));
  const rig = structuredClone(sc.rig);
  rig.iris.fNumber = (rig.iris.fNumber || 2) * 1.4;
  const change = await timed(() => engine.setScene({ rig }));
  const stats = { ...engine.stats, ghosts: undefined, rimLoss: undefined };
  engine.dispose();
  return { scene: name, emitters: sc.emitters.length, first, change, stats, packs: packLog(5) };
}

// Frame times after `warm` frames: a frame drawn and finished on the GPU, and a frame drawn and read back.
async function frames(name, warm, n) {
  await load();
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  engine.setScene(gateScene(name));
  await engine.settled();
  for (let i = 0; i < warm; i++) {
    engine.render({});
    await done(engine);
  }
  const frame = [];
  for (let i = 0; i < n; i++) {
    const t = performance.now();
    engine.render({});
    await done(engine);
    frame.push(performance.now() - t);
  }
  const readback = [];
  let image = null;
  for (let i = 0; i < Math.min(n, 10); i++) {
    const t = performance.now();
    engine.render({});
    const img = await engine.readback();
    readback.push(performance.now() - t);
    image = { width: img.width, height: img.height, ...parts.floatStats(img.data) };
  }
  const st = engine.stats;
  engine.dispose();
  return { scene: name, frame: summary(frame), readback: summary(readback), image, chunks: st.chunks, layerSize: st.layerSize };
}

// Steps the frame number of a scene over `n` frames as playback does, each frame set, settled, drawn, and finished, with the rig's flicker section on or off.
// Returns the frames per second, the scenes packed per second, and the frame time.
async function playback(name, n, flickerOn) {
  await load();
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  const sc = gateScene(name);
  sc.rig.flicker.enabled = !!flickerOn;
  engine.setScene({ ...sc, frame: 1 });
  await engine.settled();
  engine.render({});
  await done(engine);
  const packsBefore = parts.counts ? parts.counts.scenes : 0;
  packLog(0);
  const times = [];
  const t0 = performance.now();
  for (let i = 0; i < n; i++) {
    const t = performance.now();
    engine.setScene({ frame: 2 + i });
    await engine.settled();
    engine.render({});
    await done(engine);
    times.push(performance.now() - t);
  }
  const seconds = (performance.now() - t0) / 1000;
  const packs = parts.counts ? parts.counts.scenes - packsBefore : null;
  engine.dispose();
  return { module: engineModulePath, scene: name, flicker: !!flickerOn, frames: n, framesPerSecond: n / seconds, packs, packsPerSecond: packs === null ? null : packs / seconds, frame: summary(times), packLog: packLog(0.2).slice(-3) };
}

// The host extensions of the engine: draft quality, cull headroom, ghost energies, and the rim loss ledger; each step's outcome as a sentence.
async function extensions() {
  await load();
  const out = { ok: true, steps: [] };
  const step = (name, ok, detail) => {
    out.steps.push(`${ok ? 'ok' : 'FAIL'}: ${name}${detail ? ` (${detail})` : ''}`);
    if (!ok) out.ok = false;
  };
  const sc = gateScene('emitter');
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  // The stats are read after a settled frame.
  const drawn = async () => {
    await engine.settled();
    engine.render({});
    await done(engine);
  };
  engine.setScene(sc);
  await drawn();
  const full = engine.stats;
  const fullSum = parts.floatStats((await engine.readback()).data).sum;
  const lit = full.ghosts.filter((g) => g.energy > 0).length;
  step('every enabled ghost has an on axis energy', lit > 0 && full.ghosts.every((g) => Number.isFinite(g.energy)), `${lit} of ${full.ghosts.length} above 0, largest ${Math.max(...full.ghosts.map((g) => g.energy)).toExponential(3)}`);
  step('quality reads full', full.quality === 'full' && full.draft === null);
  engine.setDraft({ quality: 'fast' });
  await drawn();
  const draft = engine.stats;
  const draftSum = parts.floatStats((await engine.readback()).data).sum;
  step('draft halves the sensor and caps the grid', draft.quality === 'draft' && draft.layerSize[0] === Math.round(full.layerSize[0] / 2) && draft.draft && draft.draft.gridSize <= 16 && draft.draft.wavelengths <= 3, JSON.stringify({ layerSize: draft.layerSize, ghostLayerSize: draft.ghostLayerSize, patternLayerSize: draft.patternLayerSize, draft: draft.draft }));
  step('the draft frame holds a quarter of the light per pixel count', Math.abs(draftSum * 4 / fullSum - 1) < 0.05, `${(draftSum * 4 / fullSum).toFixed(4)} of the full sum`);
  const layers = await engine.renderLayers({ beauty: true });
  step('renderLayers lifts the draft', layers.width === full.layerSize[0]);
  await drawn();
  step('the draft is set again after it', engine.stats.quality === 'draft' && engine.stats.layerSize[0] === draft.layerSize[0]);
  engine.setDraft({ quality: 'real' });
  await drawn();
  const real = engine.stats;
  step('real culls nothing', real.quality === 'real' && real.coarseMeshes[1] === real.coarseMeshes[0] && real.layerSize[0] === full.layerSize[0], JSON.stringify({ coarse: real.coarseMeshes, fullCoarse: full.coarseMeshes, ghostMeshes: real.ghostMeshes }));
  engine.setDraft(null);
  await drawn();
  const again = engine.stats;
  step('full quality comes back', again.quality === 'full' && again.ghostMeshes === full.ghostMeshes && again.coarseMeshes[1] === full.coarseMeshes[1]);
  engine.setCullHeadroom(4);
  await drawn();
  const room = engine.stats;
  const kept = (s) => s.ghostMeshes - (s.coarseMeshes[1] - s.coarseMeshes[0]);
  step('cull headroom keeps more ghosts on the full grid', room.cullHeadroom === 4 && kept(room) >= kept(full), `${kept(full)} kept meshes at 0 stops, ${kept(room)} at 4`);
  engine.setCullHeadroom(0);
  await drawn();
  step('headroom 0 restores the culling', kept(engine.stats) === kept(full));
  // A new engine's first read a second after its scene has settled, as the rig panel's read button makes it.
  const fresh = parts.createEngine(parts.device, {});
  await fresh.ready;
  fresh.setScene(sc);
  await fresh.settled();
  await new Promise((r) => setTimeout(r, 1000));
  const first = fresh.stats.rimLoss;
  if (fresh.stats.packMs) out.packMs = fresh.stats.packMs;
  fresh.dispose();
  const r = first[0];
  step('the rim loss ledger is there on the first read', first.length === 1 && r.emitter === 0 && Number.isFinite(r.fieldDeg) && r.direct.length > 0 && r.ghosts.length === r.direct.length && Number.isFinite(r.iris), r ? JSON.stringify({ fieldDeg: r.fieldDeg, direct: r.direct.reduce((a, b) => a + b, 0), ghosts: r.ghosts.reduce((a, b) => a + b, 0), iris: r.iris, complete: r.complete }) : 'none');
  const later = engine.stats.rimLoss;
  step('the ledger follows the scene the engine holds', later.length === 1 && later[0].fieldDeg === r.fieldDeg && later[0].direct.length === r.direct.length);
  out.energies = Object.fromEntries(full.ghosts.slice(0, 6).map((g) => [g.id, g.energy]));
  engine.dispose();
  return out;
}

// The display transforms on a canvas: the mean red, green, and blue code values of a 480 by 320 canvas for "clip", "rolloff", "host" without a host view, and "host" with a synthetic LUT, on the bare scene and on the emitter scene (whose sensor response replaces the composite).
// The LUT maps a shaped code (r, g, b) to (r, g / 2, 1 - b), so a frame drawn through it differs from every other transform.
async function hostview() {
  await load();
  const n = 17;
  const data = new Float32Array(n * n * n * 3);
  for (let b = 0, i = 0; b < n; b++) for (let g = 0; g < n; g++) for (let r = 0; r < n; r++, i += 3) data.set([r / (n - 1), g / (n - 1) / 2, 1 - b / (n - 1)], i);
  const lut = { size: n, data, shaperMinStops: -8, shaperRangeStops: 12, toLut: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], name: 'bench' };
  const out = {};
  for (const name of ['bare', 'emitter']) {
    const canvas = document.createElement('canvas');
    canvas.width = 480;
    canvas.height = 320;
    document.body.append(canvas);
    const engine = parts.createEngine(parts.device, { context: canvas.getContext('webgpu') });
    await engine.ready;
    engine.setScene(gateScene(name));
    await engine.settled();
    const copy = new OffscreenCanvas(480, 320).getContext('2d', { willReadFrequently: true });
    const mean = async (display, view) => {
      await engine.setHostView(view);
      engine.setView({ display });
      engine.render({ exposure: 6 });
      await done(engine);
      // The canvas holds the frame until the browser presents it, so it is drawn again and copied in the same task.
      engine.render({ exposure: 6 });
      copy.drawImage(canvas, 0, 0);
      const px = copy.getImageData(0, 0, 480, 320).data;
      const sum = [0, 0, 0];
      for (let i = 0; i < px.length; i += 4) for (let c = 0; c < 3; c++) sum[c] += px[i + c];
      return sum.map((s) => +(s / (px.length / 4)).toFixed(3));
    };
    out[name] = { clip: await mean('clip', null), rolloff: await mean('rolloff', null), hostWithout: await mean('host', null), host: await mean('host', lut), clipAfter: await mean('clip', lut) };
    engine.dispose();
    canvas.remove();
  }
  return out;
}

// Times from the start of the page load: the engine ready, the first finished frame, and the finished frame with every asynchronous input.
async function start() {
  const out = { moduleStart };
  await load();
  out.loaded = performance.now();
  const engine = parts.createEngine(parts.device, {});
  // The scene is set before the engine is ready, as the page sets it, so the pack runs while the kernels compile.
  engine.setScene(gateScene('emitter'));
  await engine.ready;
  out.engineReady = performance.now();
  await engine.settled();
  out.settled = performance.now();
  engine.render({});
  await done(engine);
  out.settledFrame = performance.now();
  out.firstFrame = out.settledFrame;
  return out;
}

// The error paths of the engine: each step's outcome as a sentence, with `ok` false when one did not behave.
// A frame counts as the same when its sum is within 1e-4, the tolerance of the equivalence gate.
async function faults() {
  await load();
  const out = { ok: true, steps: [] };
  const step = (name, ok, detail) => {
    out.steps.push(`${ok ? 'ok' : 'FAIL'}: ${name}${detail ? ` (${detail})` : ''}`);
    if (!ok) out.ok = false;
  };
  const rejects = async (name, promise, pattern) => {
    try {
      await promise;
      step(name, false, 'resolved');
    } catch (err) {
      step(name, pattern.test(err.message), err.message.slice(0, 160));
    }
  };
  const sc = gateScene('bare');
  const reported = [];
  const a = parts.createEngine(parts.device, {});
  a.onError = (err) => reported.push(err.message);
  const b = parts.createEngine(parts.device, {});
  await Promise.all([a.ready, b.ready]);
  step('two engines share one device', a.device === b.device);
  a.setScene(sc);
  await a.settled();
  const before = parts.floatStats((await a.readback()).data).sum;
  await rejects('a validation error inside a call rejects it', a.debugFault('validation'), /GPU error/);
  step('the engine draws after it', Math.abs(parts.floatStats((await a.readback()).data).sum - before) <= 1e-4 * before);
  // An error that no scope of an engine call caught is a device error: it goes to onDeviceError and fails no call of any engine.
  const deviceErrors = [];
  const stopListening = parts.onDeviceError ? parts.onDeviceError((err) => deviceErrors.push(err.message)) : () => {};
  const moved = { ...sc, emitters: sc.emitters.map((e) => ({ ...e, radiance: e.radiance.map((v) => v * 2) })) };
  b.setScene(sc);
  await b.settled();
  await a.debugFault('uncaptured');
  await new Promise((r) => setTimeout(r, 100));
  const outcome = (p) => p.then(() => 'resolved', (err) => err.message.slice(0, 100));
  const afterUncaptured = [await outcome(a.readback()), await outcome(b.readback())];
  step('an uncaptured error is a device error and fails no call', afterUncaptured.every((o) => o === 'resolved') && deviceErrors.length === 1, `${afterUncaptured.join(', ')}; ${deviceErrors.length} device errors`);
  step('the engine draws after it', Math.abs(parts.floatStats((await a.readback()).data).sum - before) <= 1e-4 * before);
  // GPU work of the page on the engines' device while engine calls wait on the GPU: each error it makes is a device error, and no engine call fails with it.
  const dev = await a.ownDevice();
  const tooWide = dev.limits.maxTextureDimension2D + 1;
  const callErrors = [];
  const pageErrorsBefore = deviceErrors.length;
  for (let i = 0; i < 12; i++) {
    let pending;
    if (i % 2) pending = a.readback();
    else {
      b.setScene({ emitters: i % 4 ? sc.emitters : moved.emitters });
      pending = b.settled();
    }
    for (let k = 0; k < i % 3; k++) await new Promise((r) => setTimeout(r, 0));
    dev.createTexture({ size: [tooWide, 1], format: 'rgba8unorm', usage: GPUTextureUsage.TEXTURE_BINDING });
    await pending.catch((err) => callErrors.push(err.message.slice(0, 100)));
  }
  await new Promise((r) => setTimeout(r, 100));
  step('GPU errors of the page during engine calls fail none of them', callErrors.length === 0 && deviceErrors.length - pageErrorsBefore === 12, `${callErrors.length} calls failed${callErrors.length ? ` (${callErrors[0]})` : ''}; ${deviceErrors.length - pageErrorsBefore} device errors of 12`);
  b.setScene({ emitters: sc.emitters });
  await b.settled();
  step('the engines draw after them', Math.abs(parts.floatStats((await a.readback()).data).sum - before) <= 1e-4 * before && Math.abs(parts.floatStats((await b.readback()).data).sum - before) <= 1e-4 * before);
  a.setScene({ rig: { lens: 3 } });
  await rejects('a rig that does not pack rejects settled', a.settled(), /./);
  a.setScene({ rig: sc.rig });
  await a.settled();
  step('the engine packs after it', reported.length === 1, `${reported.length} errors reported`);
  // Faults of the pack Worker: a panic of the packer, which the Worker recovers from with a new packer and the whole scene, and a failed rim loss job and probe job, which it reports and goes on without.
  const errorsBefore = reported.length;
  await a.debugFault('panic');
  await new Promise((r) => setTimeout(r, 300));
  step('a panic of the packer is reported', reported.length === errorsBefore + 1 && /fault the checks asked for|unreachable|panic/i.test(reported[reported.length - 1] || ''), (reported[reported.length - 1] || '').slice(0, 120));
  a.setScene({ emitters: moved.emitters });
  await a.settled();
  const doubled = parts.floatStats((await a.readback()).data).sum;
  a.setScene({ emitters: sc.emitters });
  await a.settled();
  const again = parts.floatStats((await a.readback()).data).sum;
  step('the engine packs after the panic', Math.abs(again - before) <= 1e-4 * before && doubled > 1.5 * before, `${again} against ${before}, doubled ${doubled}`);
  const errorsRim = reported.length;
  await a.debugFault('rim');
  a.setScene({ rig: { ...sc.rig, render: { ...sc.rig.render, exposure: sc.rig.render.exposure + 0.5 } } });
  await a.settled();
  a.stats;
  await new Promise((r) => setTimeout(r, 600));
  step('a failed rim loss job is reported', reported.slice(errorsRim).some((m) => /rim loss/.test(m)), reported.slice(errorsRim).join(' | ').slice(0, 160));
  const errorsPool = reported.length;
  await a.debugFault('pool');
  const rig2 = structuredClone(sc.rig);
  // A sensor size the field tables do not hold, so the pool traces new probes.
  rig2.sensor.width *= 1.05;
  a.setScene({ rig: rig2 });
  await a.settled();
  step('a failed probe job is reported and the scene settles', reported.slice(errorsPool).some((m) => /job/.test(m)), reported.slice(errorsPool).join(' | ').slice(0, 160));
  a.setScene({ rig: sc.rig });
  await a.settled();
  const last = parts.floatStats((await a.readback()).data).sum;
  step('the engine draws the scene after the job faults', Math.abs(last - before) <= 1e-4 * before, `${last} against ${before}`);
  // A pack that fails after the packer made its bytes: the next scene still reaches the engine with every table it needs.
  await a.debugFault('afterPack');
  a.setScene({ emitters: moved.emitters });
  await rejects('a pack that fails after its bytes rejects settled', a.settled(), /fault the checks asked for/);
  // The next pack keeps every table the failed one made (the same emitters, a rig that differs in its name alone), which the engine never received.
  a.setScene({ rig: { ...sc.rig, name: `${sc.rig.name} again` } });
  await a.settled();
  const afterPack = parts.floatStats((await a.readback()).data).sum;
  step('the next pack after it draws the scene', Math.abs(afterPack - doubled) <= 1e-4 * doubled, `${afterPack} against ${doubled}`);
  a.setScene({ rig: sc.rig, emitters: sc.emitters });
  await a.settled();
  // Draft settings and cull headroom set before a panic of the packer reach the packer that replaces it.
  a.setDraft({ quality: 'fast' });
  a.setCullHeadroom(3);
  await a.settled();
  await a.debugFault('panic');
  await new Promise((r) => setTimeout(r, 300));
  a.setScene({ emitters: moved.emitters });
  await a.settled().catch(() => {});
  await a.settled();
  const st = a.stats;
  step('the rebuilt packer keeps the draft and the cull headroom', st.quality === 'draft' && st.packedHeadroom === 3, `quality ${st.quality}, packer headroom ${st.packedHeadroom}`);
  a.setDraft(null);
  a.setCullHeadroom(0);
  a.setScene({ emitters: sc.emitters });
  await a.settled();
  // The device is destroyed, which the browser reports as a lost device.
  await a.debugFault('lost');
  await new Promise((r) => setTimeout(r, 200));
  await rejects('a call on a lost device rejects', a.readback(), /lost/);
  await rejects('a call on the other engine of that device rejects', b.readback().then(() => b.done()), /lost|no scene/);
  a.render({});
  const c = parts.createEngine(parts.device, {});
  await c.ready;
  step('a new engine takes a new device', c.device !== a.device);
  c.setScene(sc);
  await c.settled();
  const after = parts.floatStats((await c.readback()).data).sum;
  step('the new engine draws the same frame', Math.abs(after - before) <= 1e-4 * before, `${after} against ${before}`);
  for (const e of [a, b, c]) e.dispose();
  stopListening();
  return out;
}

// Two frames against each other: the relative difference of their sums and of their peaks (the rule of tools/refs.mjs), and the largest difference of one value over the larger peak.
function frameDiff(a, b) {
  let sa = 0;
  let sb = 0;
  let pa = 0;
  let pb = 0;
  let worst = 0;
  for (let i = 0; i < a.length; i++) {
    sa += a[i];
    sb += b[i];
    if (a[i] > pa) pa = a[i];
    if (b[i] > pb) pb = b[i];
    const d = Math.abs(a[i] - b[i]);
    if (d > worst) worst = d;
  }
  const rel = (x, y) => (x === y ? 0 : Math.abs(x - y) / Math.max(Math.abs(x), Math.abs(y)));
  return { sum: rel(sa, sb), peak: rel(pa, pb), value: worst / Math.max(pa, pb, 1e-300), sums: [sa, sb], peaks: [pa, pb] };
}

// The playback cache: a frame captured into the textures of a cache entry (host/web/play/frameCache.js) and presented from them, read back as readback({presented: true}) reads it, against the frame rendered directly.
// `stages` lists the stage flags of the scene (every gate stage when left out), and `half` stores the entry as rgba16float.
// The direct frame and the presented frame are each drawn and read twice, and the two reads compared (directAgain, presentedAgain): the trace adds its cells in an order that differs from frame to frame, so two draws of one frame differ in the last bits, and by more where a later stage has a threshold.
// The engine also presents the entry after a rig change that needs no capture (the bloom gain halved; the starburst gain halved with the glare off) and with other emitters set on the engine than the entry's.
// Returns each comparison as frameDiff gives it.
async function cache(name, stages, half) {
  await load();
  const [{ createFrameCache }, { STAGES }] = await Promise.all([import('../host/web/play/frameCache.js'), import('../host/web/play/keys.js')]);
  const sc = stages ? parts.scene(name, parts.dgauss, { stages }) : gateScene(name);
  const exposure = sc.rig.render.exposure;
  let f = null;
  let info = null;
  {
    const engine = parts.createEngine(parts.device, {});
    await engine.ready;
    const direct = async () => {
      engine.render({});
      return (await engine.readback({ exposure })).data;
    };
    engine.setScene(sc);
    await engine.settled();
    // Stages that compile their pipelines on first use draw from the second frame on, so two frames are drawn first.
    await direct();
    await direct();
    f = { direct: await direct(), directAgain: await direct() };
    const st = engine.stats;
    const frameCache = createFrameCache(await engine.ownDevice());
    const format = half || !st.float32Blendable ? 'rgba16float' : 'rgba32float';
    const entry = frameCache.ensure(sc.frame, { layerSize: st.layerSize, ghostSize: st.ghostLayerSize, patternSize: st.patternLayerSize, format, layerFormat: st.layerFormat, plate: !!sc.plate });
    const captured = await engine.capture(entry.slots, new Set(STAGES), sc.frame);
    const shown = { emitters: sc.emitters, plate: captured.plate, number: sc.frame };
    const presented = async () => {
      await engine.present(entry.slots, shown);
      return (await engine.readback({ exposure, presented: true })).data;
    };
    await presented();
    f.presented = await presented();
    f.presentedAgain = await presented();
    // The bloom gain is in no cache key: the presented entry follows it without a capture.
    const bloom = structuredClone(sc.rig);
    bloom.sensor.bloom.gain *= 0.5;
    engine.setScene({ rig: bloom });
    await engine.settled();
    f.presentedBloom = await presented();
    f.directBloom = await direct();
    // The starburst gain and the glare switch are composite factors of their cached layers.
    const post = structuredClone(sc.rig);
    post.starburst.gain *= 0.5;
    post.glare.enabled = false;
    engine.setScene({ rig: post });
    await engine.settled();
    f.presentedPost = await presented();
    // The halation follows the entry's emitters, not the engine's.
    engine.setScene({ rig: sc.rig, emitters: [] });
    await engine.settled();
    f.presentedOther = await presented();
    info = { captured, format, layerFormat: st.layerFormat, layerSize: st.layerSize, slots: Object.keys(entry.slots) };
    frameCache.clear();
    engine.dispose();
  }
  return {
    scene: name, stages: stages || 'gate', info,
    directAgain: frameDiff(f.direct, f.directAgain),
    presentedAgain: frameDiff(f.presented, f.presentedAgain),
    presentedAgainstDirect: frameDiff(f.direct, f.presented),
    bloomPresentedAgainstDirect: frameDiff(f.directBloom, f.presentedBloom),
    bloomChange: frameDiff(f.presented, f.presentedBloom),
    postChange: frameDiff(f.presented, f.presentedPost),
    otherEmittersAgainstPresented: frameDiff(f.presented, f.presentedOther),
  };
}

// The times of two playback cache steps, each the median of `n` runs with its longest: a capture of the frame after one emitter moved (the scene set, settled, and captured into an entry), and a present after a change that only a post layer reads (the starburst gain; the scene set and the entry presented and finished).
async function interact(name, n) {
  await load();
  const [{ createFrameCache }, { STAGES }] = await Promise.all([import('../host/web/play/frameCache.js'), import('../host/web/play/keys.js')]);
  const sc = parts.scene(name, parts.dgauss, { stages: ['starburst', 'glare', 'bloom', 'halation'] });
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  engine.setScene(sc);
  await engine.settled();
  engine.render({});
  await done(engine);
  const st = engine.stats;
  const device = await engine.ownDevice();
  const frameCache = createFrameCache(device);
  const format = st.float32Blendable ? 'rgba32float' : 'rgba16float';
  const entry = frameCache.ensure(sc.frame, { layerSize: st.layerSize, ghostSize: st.ghostLayerSize, patternSize: st.patternLayerSize, format, layerFormat: st.layerFormat, plate: !!sc.plate });
  let captured = await engine.capture(entry.slots, new Set(STAGES), sc.frame);
  await device.queue.onSubmittedWorkDone();
  const captures = [];
  const presents = [];
  const emitters = structuredClone(sc.emitters);
  for (let i = 0; i < n; i++) {
    // The first emitter moves by a tenth of a degree, inside its field bucket after the first run.
    const d = emitters[0].dir;
    const moved = [d[0] + 0.0017, d[1], d[2]];
    const l = Math.hypot(...moved);
    emitters[0] = { ...emitters[0], dir: moved.map((v) => v / l) };
    let t = performance.now();
    engine.setScene({ emitters: structuredClone(emitters) });
    captured = await engine.capture(entry.slots, new Set(STAGES), sc.frame);
    await device.queue.onSubmittedWorkDone();
    captures.push(performance.now() - t);
    const rig = structuredClone(sc.rig);
    rig.starburst.gain = 1 + 0.01 * (i + 1);
    t = performance.now();
    engine.setScene({ rig });
    await engine.present(entry.slots, { emitters, plate: captured.plate, number: sc.frame });
    await device.queue.onSubmittedWorkDone();
    presents.push(performance.now() - t);
  }
  frameCache.clear();
  engine.dispose();
  return { scene: name, runs: n, captureAfterEmitterMove: summary(captures), presentAfterPostChange: summary(presents), captures, presents };
}

// The playback cache filled and scrubbed: `n` frames of a sequence whose first emitter moves a tenth of a degree per frame, each set on the engine and captured into an entry of its own (fill), then every entry presented in order, twice (scrub).
// With `flickerOn` the rig flickers, so each frame's emitters take the gain of its frame number.
// Returns the time of the whole fill, and the median and the longest time of one capture and of one present, each to the end of the GPU's work.
async function fill(name, n, flickerOn) {
  await load();
  const [{ createFrameCache }, { STAGES }] = await Promise.all([import('../host/web/play/frameCache.js'), import('../host/web/play/keys.js')]);
  const sc = parts.scene(name, parts.dgauss, { stages: ['starburst', 'glare', 'bloom', 'halation'] });
  if (flickerOn) {
    Object.assign(sc.rig.flicker, { enabled: true, variation: 1 });
    sc.rig.flicker.mains.amount = 0.8;
    sc.rig.flicker.organic.amount = 0.6;
  }
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  engine.setScene(sc);
  await engine.settled();
  engine.render({});
  await done(engine);
  const st = engine.stats;
  const device = await engine.ownDevice();
  const frameCache = createFrameCache(device);
  const format = st.float32Blendable ? 'rgba32float' : 'rgba16float';
  const frames = [];
  let emitters = structuredClone(sc.emitters);
  for (let k = 0; k < n; k++) {
    const d = emitters[0].dir;
    const moved = [d[0] + 0.0017, d[1], d[2]];
    const l = Math.hypot(...moved);
    emitters = structuredClone(emitters);
    emitters[0] = { ...emitters[0], dir: moved.map((v) => v / l) };
    frames.push({ number: sc.frame + k, emitters });
  }
  const captures = [];
  const t0 = performance.now();
  for (const f of frames) {
    const t = performance.now();
    f.entry = frameCache.ensure(f.number, { layerSize: st.layerSize, ghostSize: st.ghostLayerSize, patternSize: st.patternLayerSize, format, layerFormat: st.layerFormat, plate: !!sc.plate });
    engine.setScene({ emitters: f.emitters });
    f.captured = await engine.capture(f.entry.slots, new Set(STAGES), f.number);
    await device.queue.onSubmittedWorkDone();
    captures.push(performance.now() - t);
  }
  const fillMs = performance.now() - t0;
  const presents = [];
  for (let pass = 0; pass < 2; pass++) {
    for (const f of frames) {
      const t = performance.now();
      await engine.present(f.entry.slots, { emitters: f.emitters, plate: f.captured.plate, number: f.number });
      await device.queue.onSubmittedWorkDone();
      presents.push(performance.now() - t);
    }
  }
  frameCache.clear();
  engine.dispose();
  return { scene: name, frames: n, flicker: !!flickerOn, fillMs, capture: summary(captures), present: summary(presents), captures, presents };
}

// renderLayers with request.frame while the rig flickers: the layers of frame 7 asked for on a scene set at frame 3, against the same layers with the scene set at frame 7 and at frame 3.
// Returns the largest relative difference of a layer's sum or peak between the two frame 7 draws and between frame 7 and frame 3.
async function flicker() {
  await load();
  const sc = gateScene('emitter');
  Object.assign(sc.rig.flicker, { enabled: true, variation: 1 });
  sc.rig.flicker.mains.amount = 0.8;
  sc.rig.flicker.organic.amount = 0.6;
  const request = { beauty: true, primary: true, ghosts: true, starburst: true, glare: true, halation: true, bloom: true };
  const stats = (img) => Object.fromEntries(img.layers.filter((l) => l.data).map((l) => [l.key, parts.floatStats(new Float32Array(l.data.buffer, l.data.byteOffset, l.data.byteLength / 4))]));
  const rel = (x, y) => (x === y ? 0 : Math.abs(x - y) / Math.max(Math.abs(x), Math.abs(y)));
  const worst = (a, b) => {
    let out = { rel: 0, at: '' };
    for (const key of Object.keys(a)) {
      for (const q of ['sum', 'peak']) {
        const r = b[key] ? rel(a[key][q], b[key][q]) : 1;
        if (r > out.rel) out = { rel: r, at: `${key} ${q}` };
      }
    }
    return out;
  };
  const out = { scene: 'emitter', flicker: sc.rig.flicker };
  {
    const engine = parts.createEngine(parts.device, {});
    await engine.ready;
    engine.setScene(sc);
    await engine.settled();
    engine.render({});
    const before = parts.floatStats((await engine.readback()).data).sum;
    const asked = stats(await engine.renderLayers({ ...request, frame: 7 }));
    engine.render({});
    const after = parts.floatStats((await engine.readback()).data).sum;
    engine.setScene({ frame: 7 });
    await engine.settled();
    const set7 = stats(await engine.renderLayers({ ...request, frame: 7 }));
    engine.setScene({ frame: 3 });
    await engine.settled();
    const set3 = stats(await engine.renderLayers({ ...request, frame: 3 }));
    Object.assign(out, { layers: Object.keys(asked), askedAgainstSet: worst(asked, set7), frame7AgainstFrame3: worst(asked, set3), sceneFrameKept: rel(before, after) });
    engine.dispose();
  }
  return out;
}

if (new URLSearchParams(location.search).get('start')) {
  window.benchStart = await start().catch((e) => ({ error: String((e && e.stack) || e) }));
}
// The GPU textures and buffers made on `device` and not destroyed, counted from the moment this is called: {count, bytes, byLabel(), stop()}.
// It wraps createTexture, createBuffer, and destroy on the prototypes, so every engine and page call is seen, and keeps the live ones of `device`.
function liveResources(device) {
  const live = new Map();
  const texelBytes = { rgba32float: 16, rgba16float: 8, r32float: 4, rgba8unorm: 4, bgra8unorm: 4, 'rgba8unorm-srgb': 4, r16float: 2, rg32float: 8 };
  const size = (d) => {
    const s = Array.isArray(d.size) ? { width: d.size[0], height: d.size[1] ?? 1, depthOrArrayLayers: d.size[2] ?? 1 } : d.size;
    let total = 0;
    for (let level = 0; level < (d.mipLevelCount || 1); level++) total += Math.max(1, s.width >> level) * Math.max(1, (s.height ?? 1) >> level) * (s.depthOrArrayLayers ?? 1);
    return total * (texelBytes[d.format] || 4);
  };
  const wrapCreate = (proto, name, measure) => {
    const original = proto[name];
    proto[name] = function (descriptor) {
      const made = original.call(this, descriptor);
      if (this === device) live.set(made, { label: descriptor.label || name, bytes: measure(descriptor) });
      return made;
    };
    return () => {
      proto[name] = original;
    };
  };
  const wrapDestroy = (proto) => {
    const original = proto.destroy;
    proto.destroy = function () {
      live.delete(this);
      return original.call(this);
    };
    return () => {
      proto.destroy = original;
    };
  };
  const undo = [wrapCreate(GPUDevice.prototype, 'createTexture', size), wrapCreate(GPUDevice.prototype, 'createBuffer', (d) => d.size), wrapDestroy(GPUTexture.prototype), wrapDestroy(GPUBuffer.prototype)];
  return {
    get count() {
      return live.size;
    },
    get bytes() {
      let b = 0;
      for (const v of live.values()) b += v.bytes;
      return b;
    },
    byLabel() {
      const out = {};
      for (const v of live.values()) {
        out[v.label] = out[v.label] || [0, 0];
        out[v.label][0] += 1;
        out[v.label][1] += v.bytes;
      }
      return out;
    },
    stop() {
      for (const u of undo) u();
    },
  };
}

// The GPU textures and buffers an engine holds across scene changes, draft and full quality switches (new layer sizes), exports, playback cache presents, plates and relensed plates, and its disposal.
// Every cycle repeats the same calls, so the live resources after the third cycle must be those after the first, and a disposed engine must leave none.
async function resources() {
  await load();
  const [{ createFrameCache }, { STAGES }] = await Promise.all([import('../host/web/play/frameCache.js'), import('../host/web/play/keys.js')]);
  const out = { ok: true, steps: [] };
  const step = (name, ok, detail) => {
    out.steps.push(`${ok ? 'ok' : 'FAIL'}: ${name}${detail ? ` (${detail})` : ''}`);
    if (!ok) out.ok = false;
  };
  const listed = (byLabel) => Object.entries(byLabel).slice(0, 16).map(([k, v]) => `${k} ${v[0]}/${v[1]}`).join(', ');
  // A first engine compiles the pipelines and makes the device, so the count starts on a device that exists.
  const first = parts.createEngine(parts.device, {});
  await first.ready;
  const device = await first.ownDevice();
  const live = liveResources(device);
  const start = { count: live.count, bytes: live.bytes };
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  const emitter = gateScene('emitter');
  const plate = parts.scene('plate', parts.dgauss);
  const relensed = parts.scene('relensed', parts.dgauss);
  const frameCache = createFrameCache(device);
  const marks = [];
  for (let cycle = 0; cycle < 3; cycle++) {
    engine.setScene(emitter);
    await engine.settled();
    engine.render({});
    await engine.readback();
    engine.setDraft({ quality: 'fast' });
    await engine.settled();
    engine.render({});
    await engine.readback();
    engine.setDraft(null);
    await engine.settled();
    engine.render({});
    await engine.readback();
    await engine.renderLayers({ beauty: true, primary: true, ghosts: true, starburst: true, glare: true, perGhost: 'all' });
    const st = engine.stats;
    const format = st.float32Blendable ? 'rgba32float' : 'rgba16float';
    const entry = frameCache.ensure(emitter.frame, { layerSize: st.layerSize, ghostSize: st.ghostLayerSize, patternSize: st.patternLayerSize, format, layerFormat: st.layerFormat, plate: false });
    const captured = await engine.capture(entry.slots, new Set(STAGES), emitter.frame);
    await engine.present(entry.slots, { emitters: emitter.emitters, plate: captured.plate, number: emitter.frame });
    frameCache.clear();
    engine.setScene(plate);
    await engine.settled();
    engine.render({});
    await engine.readback();
    engine.setScene(relensed);
    await engine.settled();
    engine.render({});
    await engine.readback();
    await engine.renderLayers({ beauty: true, plate: true, primary: true });
    await engine.done();
    marks.push({ count: live.count, bytes: live.bytes, byLabel: live.byLabel() });
  }
  const grown = Object.entries(marks[2].byLabel).filter(([k, v]) => !marks[0].byLabel[k] || marks[0].byLabel[k][1] !== v[1]).map(([k, v]) => `${k} ${v[0]}/${v[1]} against ${(marks[0].byLabel[k] || [0, 0]).join('/')}`);
  step('the live resources after the third cycle are those after the first', marks[2].count === marks[0].count && marks[2].bytes === marks[0].bytes, `${marks.map((m) => `${m.count} resources ${(m.bytes / 1048576).toFixed(1)} MB`).join(', ')}${grown.length ? `; grew: ${grown.slice(0, 16).join(', ')}` : ''}`);
  engine.dispose();
  await first.done();
  step('dispose destroys every resource of the engine', live.count === start.count && live.bytes === start.bytes, `${live.count} resources ${(live.bytes / 1048576).toFixed(1)} MB against ${start.count} and ${(start.bytes / 1048576).toFixed(1)} MB at the start${live.count !== start.count ? `; live: ${listed(live.byLabel())}` : ''}`);
  first.dispose();
  await new Promise((r) => setTimeout(r, 50));
  step('with both engines disposed, no resource made since the count began is left', live.count === 0, `${live.count} resources ${(live.bytes / 1048576).toFixed(2)} MB left on the device${live.count ? `; live: ${listed(live.byLabel())}` : ''}`);
  live.stop();
  return out;
}

// Calls that overlap on one engine, and a pack Worker or pool Worker that dies without an error event: each step's outcome as a sentence, with `ok` false when one did not behave.
async function races() {
  await load();
  const [{ createFrameCache }, { STAGES }] = await Promise.all([import('../host/web/play/frameCache.js'), import('../host/web/play/keys.js')]);
  const out = { ok: true, steps: [] };
  const step = (name, ok, detail) => {
    out.steps.push(`${ok ? 'ok' : 'FAIL'}: ${name}${detail ? ` (${detail})` : ''}`);
    if (!ok) out.ok = false;
  };
  const rel = (x, y) => (x === y ? 0 : Math.abs(x - y) / Math.max(Math.abs(x), Math.abs(y)));
  const sc = gateScene('emitter');
  const off = structuredClone(sc.rig);
  off.flicker.enabled = false;
  const on = structuredClone(sc.rig);
  Object.assign(on.flicker, { enabled: true, variation: 1 });
  on.flicker.mains.amount = 0.8;
  on.flicker.organic.amount = 0.6;
  const engine = parts.createEngine(parts.device, {});
  await engine.ready;
  const sum = async () => parts.floatStats((await engine.readback()).data).sum;

  // A frame set while a rig that turns the flicker on is still being packed goes with that pack.
  engine.setScene({ ...sc, rig: off, frame: 10 });
  await engine.settled();
  engine.setScene({ rig: on });
  engine.setScene({ frame: 40 });
  await engine.settled();
  const raced = await sum();
  const racedFrame = engine.stats.frame;
  engine.setScene({ frame: 10 });
  await engine.settled();
  const at10 = await sum();
  engine.setScene({ frame: 40 });
  await engine.settled();
  const at40 = await sum();
  step('a frame set while a rig that turns the flicker on is packed draws that frame\'s flicker', rel(raced, at40) <= 1e-4 && racedFrame === 40 && rel(at10, at40) > 1e-3, `${raced} against ${at40} at frame 40 (${at10} at frame 10), scene frame ${racedFrame}`);

  // Two renderLayers calls at different frames that overlap draw their own frames and leave the scene at its frame.
  engine.setScene({ frame: 0 });
  await engine.settled();
  const beauty = (img) => {
    const l = img.layers.find((x) => x.key === 'beauty');
    return parts.floatStats(new Float32Array(l.data.buffer, l.data.byteOffset, l.data.byteLength / 4)).sum;
  };
  const [o5, o6] = await Promise.all([engine.renderLayers({ beauty: true, frame: 5 }), engine.renderLayers({ beauty: true, frame: 6 })]);
  await engine.settled();
  const frameAfter = engine.stats.frame;
  const s5 = beauty(await engine.renderLayers({ beauty: true, frame: 5 }));
  const s6 = beauty(await engine.renderLayers({ beauty: true, frame: 6 }));
  step('overlapping renderLayers at frames 5 and 6 draw their own frames and keep the scene\'s frame', rel(beauty(o5), s5) <= 1e-4 && rel(beauty(o6), s6) <= 1e-4 && rel(s5, s6) > 1e-4 && frameAfter === 0, `frame 5 ${beauty(o5)} against ${s5}, frame 6 ${beauty(o6)} against ${s6}, scene frame ${frameAfter}`);

  // A present of an entry with other emitters than the scene's, while the halation gain changes: the frame shows the halation of one rig, the one before the change or the one after it.
  // A read of the presented layers waits for the scene to settle, so a frame presented with rig A is read with rig B set: refA is that read.
  const rigA = structuredClone(sc.rig);
  rigA.flicker.enabled = false;
  rigA.sensor.halation.enabled = true;
  const rigB = structuredClone(rigA);
  rigB.sensor.halation.gain *= 4;
  engine.setScene({ rig: rigA, frame: sc.frame });
  await engine.settled();
  const st = engine.stats;
  const frameCache = createFrameCache(await engine.ownDevice());
  const format = st.float32Blendable ? 'rgba32float' : 'rgba16float';
  const entry = frameCache.ensure(sc.frame, { layerSize: st.layerSize, ghostSize: st.ghostLayerSize, patternSize: st.patternLayerSize, format, layerFormat: st.layerFormat, plate: false });
  const captured = await engine.capture(entry.slots, new Set(STAGES), sc.frame);
  const shown = { emitters: sc.emitters, plate: captured.plate, number: sc.frame };
  engine.setScene({ emitters: sc.emitters.map((e) => ({ ...e, radiance: e.radiance.map((v) => v * 0.5) })) });
  await engine.settled();
  const presented = async () => parts.floatStats((await engine.readback({ presented: true })).data).sum;
  const reference = async (rig) => {
    engine.setScene({ rig });
    await engine.settled();
    await engine.present(entry.slots, shown);
    return presented();
  };
  await reference(rigA);
  engine.setScene({ rig: rigB });
  await engine.settled();
  const refA = await presented();
  const refB = await reference(rigB);
  const outcomes = [];
  for (let k = 0; k < 8; k++) {
    engine.setScene({ rig: rigA });
    await engine.settled();
    const pending = engine.present(entry.slots, shown);
    for (let i = 0; i < k; i++) await new Promise((r) => setTimeout(r, k > 4 ? 1 : 0));
    engine.setScene({ rig: rigB });
    await pending;
    const x = await presented();
    outcomes.push(rel(x, refA) <= 1e-5 ? 'A' : rel(x, refB) <= 1e-5 ? 'B' : `neither (${x})`);
    await engine.settled();
  }
  step('a present while the halation changes draws the halation of one rig', outcomes.every((o) => o === 'A' || o === 'B') && rel(refA, refB) > 1e-4, `${outcomes.join(' ')}; rig A ${refA}, rig B ${refB}`);
  frameCache.clear();
  engine.dispose();

  // A pack Worker that closes without an error event: settled rejects once the Worker has been silent for the time the engine allows, and the next scene change starts a new Worker with the whole scene.
  const d = parts.createEngine(parts.device, {});
  const errors = [];
  d.onError = (err) => errors.push(err.message);
  await d.ready;
  d.setScene(sc);
  await d.settled();
  const before = parts.floatStats((await d.readback()).data).sum;
  await d.debugFault('timeouts');
  await d.debugFault('die');
  d.setScene({ rig: { ...sc.rig, name: `${sc.rig.name} again` } });
  const t0 = performance.now();
  const died = await d.settled().then(() => 'resolved', (err) => err.message);
  step('a pack Worker that dies without an error event rejects settled', /no answer/.test(died), `${died} after ${Math.round(performance.now() - t0)} ms`);
  d.setScene({ rig: sc.rig });
  await d.settled();
  const after = parts.floatStats((await d.readback()).data).sum;
  step('the next scene change draws the scene with a new Worker', rel(after, before) <= 1e-4, `${after} against ${before}`);
  // A Worker of the pool that closes without an error event: its job is given up after the time the pack Worker allows, and the scene settles.
  const errorsBefore = errors.length;
  await d.debugFault('timeouts');
  await d.debugFault('probeDie');
  const wider = structuredClone(sc.rig);
  wider.sensor.width *= 1.07;
  d.setScene({ rig: wider });
  const settledPool = await d.settled().then(() => 'resolved', (err) => err.message);
  step('a pool Worker that dies without an error event is given up and the scene settles', settledPool === 'resolved' && errors.slice(errorsBefore).some((m) => /no answer from its Worker/.test(m)), `${settledPool}; ${errors.slice(errorsBefore).join(' | ').slice(0, 160)}`);
  d.dispose();
  return out;
}

window.bench = { settle, frames, faults, playback, extensions, hostview, cache, flicker, interact, fill, resources, races };
