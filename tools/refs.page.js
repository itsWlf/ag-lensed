// The page side of tools/refs.mjs: renders the gate scenes of tools/gatescenes.mjs with the engine of the page and returns their numbers.
// tools/refs.html loads this module, which sets window.refs when it is ready.

import { scene, referenceStats } from './gatescenes.mjs';
import { createRenderer, requestRendererDevice } from '../host/web/gpu/renderer.js';
import { engineDevice } from '../host/web/gpu/wasmEngine.js';
import { loadWasm } from '../host/web/wasmLoader.js';

// The modules of core/ call the WebAssembly module, which the page loads first.
await loadWasm();

const dgauss = await (await fetch('../lenses/dgauss.50mm.json', { cache: 'no-store' })).json();

// The engine's device without float32-blendable, so the engine takes its rgba16float path.
function float16Device() {
  return engineDevice({ float16: true });
}

const devices = {};

function device(float16) {
  const key = float16 ? 'float16' : 'float32';
  if (!devices[key]) devices[key] = float16 ? float16Device() : requestRendererDevice();
  return devices[key];
}

// The gate scene `name` of the Double Gauss rig; "bare" is the test emitter with every artifact section off.
function gateScene(name) {
  return name === 'bare' ? scene('emitter', dgauss, { stages: [] }) : scene(name, dgauss);
}

// referenceStats of one gate scene on a new renderer of the float32 or the float16 device.
async function nativeStats(name, float16) {
  const renderer = createRenderer(await device(float16), null);
  await renderer.ready;
  try {
    return await referenceStats(renderer, gateScene(name));
  } finally {
    renderer.destroy();
  }
}

// Writes the emitter scene through runRender on the browser engine, as the Render dialog does for a float EXR with every layer and every ghost, and returns the files written.
async function appExport(outputDir) {
  const { runRender } = await import('../host/web/export/jobs.js');
  const sc = gateScene('emitter');
  const app = { rig: sc.rig, doc: dgauss, error: null, emitters: sc.emitters, plate: null, sequence: null, frameNumber: () => sc.frame };
  const layers = { primary: true, plate: true, ghosts: true, barrel: true, starburst: true, glare: true, contamination: true, edgeScatter: true, bloom: true, halation: true, dust: true, response: true, perGhost: 'all' };
  const result = await runRender(app, { outputDir, pattern: 'equivalence.%04d.exr', fileType: 'exr-float', engine: 'browser', layers });
  return result.files;
}

// The adapter the references were drawn on, for the record in each file.
async function adapterInfo() {
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
  const info = adapter.info || {};
  return { vendor: info.vendor || '', architecture: info.architecture || '', device: info.device || '', description: info.description || '' };
}

window.refs = { nativeStats, appExport, adapterInfo };
