// Interactive timing probe for the browser renderer, served by serve.py at /tests/perf.html.
// Each step is the main thread and GPU time of one interactive change: setRig or setEmitters, render, and the wait for the queue to finish.
// The rig is lenses/masterprime-2004.50mm.json with one emitter, as loaded in the designer.
// Query parameters: lens (a file in lenses/, default masterprime-2004.50mm.json), other (the lens switched to, default dgauss.50mm.json), steps (drag steps, default 20).
// A step waits until the engine holds the change (packed in a Worker, from provisional placements while field probes are traced) before it draws.
// Results are printed to the page and kept in window.perf.result.

import { normalizeRig } from '../core/rig.js';
import { createRenderer, requestRendererDevice } from '../host/web/gpu/renderer.js';
import { loadWasm } from '../host/web/wasmLoader.js';

await loadWasm();

const log = document.getElementById('log');
const lines = [];
const print = (s) => {
  lines.push(s);
  if (globalThis.LENSED_PACK_PROFILE) {
    for (const p of packLog()) lines.push(`  ${p.refine ? 'refined pack' : 'pack'}${p.provisional ? ' (provisional)' : ''} ${p.ms.toFixed(1)} ms, worker ${p.workerMs.toFixed(1)} ms, back ${(p.backAt - p.sentAt).toFixed(1)} ms after the send, set ${p.setMs.toFixed(1)} ms, ${p.bytes} bytes: ${Object.entries(p.profile || {}).filter(([, v]) => v[0] >= 0.5).map(([k, v]) => `${k} ${v[0].toFixed(1)}${v[1] > 1 ? `/${v[1]}` : ''}`).join(', ')}`);
  }
  log.textContent = lines.join('\n');
};

const params = new URLSearchParams(location.search);
const lensName = params.get('lens') || 'masterprime-2004.50mm.json';
const otherName = params.get('other') || 'dgauss.50mm.json';
const steps = Number(params.get('steps') || 20);
// profile=1 records the packer's stage times of every pack, printed after each line.
if (params.get('profile')) globalThis.LENSED_PACK_PROFILE = true;
const packLog = () => {
  const list = globalThis.LENSED_PACK_LOG || [];
  globalThis.LENSED_PACK_LOG = [];
  return list;
};

let draft = null;
try {
  draft = await import('../host/web/gpu/draft.js');
} catch (err) {
  void err;
}

const loadRig = async (name) => normalizeRig(await (await fetch(`../lenses/${name}`, { cache: 'no-store' })).json());
const clone = (r) => JSON.parse(JSON.stringify(r));

function emitterAt(xDeg, yDeg, radiance = 40, radiusDeg = 0.2) {
  const deg = Math.PI / 180;
  const tx = Math.tan(xDeg * deg);
  const ty = Math.tan(yDeg * deg);
  const l = Math.hypot(tx, ty, 1);
  return { dir: [tx / l, ty / l, -1 / l], distanceMm: 1e9, radiance: [radiance, radiance, radiance], angularRadius: radiusDeg * deg };
}

const device = await requestRendererDevice();
const canvas = document.createElement('canvas');
document.body.append(canvas);
const context = canvas.getContext('webgpu');

// Resolves when the GPU has finished the renderer's work: on the device the engine draws with when it has its own.
async function finished() {
  const own = renderer.ownDevice ? await renderer.ownDevice() : null;
  await (own || device).queue.onSubmittedWorkDone();
}

async function step(fn) {
  const t0 = performance.now();
  fn();
  await renderer.applied();
  const t1 = performance.now();
  renderer.render();
  const t2 = performance.now();
  await finished();
  if (globalThis.LENSED_PACK_PROFILE) lines.push(`  step: settled ${f(t1 - t0)}, render ${f(t2 - t1)}, finished ${f(performance.now() - t2)}`);
  return performance.now() - t0;
}

// Settles when the renderer has every probe the current emitters need, for renderers that report it.
async function settle() {
  const t0 = performance.now();
  if (typeof renderer.settled === 'function') await renderer.settled();
  return performance.now() - t0;
}

const summary = (list) => {
  const max = Math.max(...list);
  const mean = list.reduce((a, b) => a + b, 0) / list.length;
  const over = list.filter((v) => v > 100).length;
  return { mean, max, over100: over, list };
};
const f = (v) => v.toFixed(1);

const main = await loadRig(lensName);
const other = await loadRig(otherName);

const tCold = performance.now();
let renderer = createRenderer(device, context);
await renderer.ready;
canvas.width = main.sensor.cols;
canvas.height = main.sensor.rows;
renderer.setRig(main);
renderer.setEmitters([emitterAt(0, 0)]);
await renderer.applied();
renderer.render();
await finished();
const cold = performance.now() - tCold;
print(`cold load ${f(cold)} ms (pipelines, rig, first frame)`);
const coldSettle = await settle();
print(`cold settle ${f(coldSettle)} ms`);

// The drag runs from (-13, -9) to (13, 3) degrees, which does not pass the axis, so its two halves cross different field buckets.
const dragPath = (k) => emitterAt(-13 + (26 * k) / (steps - 1), -9 + (12 * k) / (steps - 1));

// Each drag starts on a new renderer, with no probes traced yet, as right after a lens loads.
async function drag(rig, label, draftOn = false) {
  if (renderer.destroy) renderer.destroy();
  renderer = createRenderer(device, context);
  await renderer.ready;
  renderer.setRig(rig);
  renderer.setEmitters([dragPath(0)]);
  await renderer.applied();
  renderer.render();
  await finished();
  if (draftOn) renderer.setDraft({ ...draft.DRAFT_DEFAULTS, mode: 'always' });
  const times = [];
  for (let k = 0; k < steps; k++) times.push(await step(() => renderer.setEmitters([dragPath(k)])));
  const s = summary(times);
  if (draftOn) renderer.setDraft(null);
  print(`${label}: mean ${f(s.mean)} ms, max ${f(s.max)} ms, steps over 100 ms ${s.over100}; ${times.map(f).join(' ')}`);
  return s;
}

const result = { lens: lensName, other: otherName, cold, coldSettle };
result.dragFull = await drag(main, 'drag full');
if (draft) {
  result.dragDraft = await drag(main, 'drag draft', true);
  // The drag ends by leaving draft: a frame at full quality is drawn before draft is entered again and timed.
  await step(() => {});
  result.draftEnter = await step(() => renderer.setDraft({ ...draft.DRAFT_DEFAULTS, mode: 'always' }));
  result.draftLeave = await step(() => renderer.setDraft(null));
  print(`enter draft ${f(result.draftEnter)} ms, leave draft ${f(result.draftLeave)} ms`);
}
renderer.setRig(main);
renderer.setEmitters([emitterAt(3, 2)]);
await step(() => {});
await settle();

const exposed = clone(main);
exposed.render.exposure = 1;
result.exposure = await step(() => renderer.setRig(exposed));
print(`exposure change ${f(result.exposure)} ms`);
result.exposureBack = await step(() => renderer.setRig(main));

const coated = clone(main);
for (const s of coated.lens.surfaces) if (s.coating && s.coating.type !== 'none') s.coating = { type: 'preset', name: 'single-mgf2' };
const coatedN = normalizeRig(coated);
result.coating = await step(() => renderer.setRig(coatedN));
result.coatingSettle = await settle();
print(`coating change ${f(result.coating)} ms, settle ${f(result.coatingSettle)} ms`);
result.coatingBack = await step(() => renderer.setRig(main));
print(`coating back ${f(result.coatingBack)} ms`);

const switches = [];
for (const [r, name] of [[other, otherName], [main, lensName], [other, otherName], [main, lensName]]) {
  const ms = await step(() => renderer.setRig(r));
  const settleMs = await settle();
  switches.push({ name, ms, settleMs });
  print(`switch to ${name}: ${f(ms)} ms, settle ${f(settleMs)} ms`);
}
result.switches = switches;

if (draft) {
  renderer.setRig(main);
  renderer.setDraft({ ...draft.DRAFT_DEFAULTS, mode: 'always' });
  await step(() => {});
  result.draftExposure = await step(() => renderer.setRig(exposed));
  result.draftCoating = await step(() => renderer.setRig(coatedN));
  renderer.setDraft(null);
  print(`draft exposure change ${f(result.draftExposure)} ms, draft coating change ${f(result.draftCoating)} ms`);
}
print('done');
window.perf = { result };
