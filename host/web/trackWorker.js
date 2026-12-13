// Worker that runs trackSequence (core/track.js) off the main thread for the Track button of host/web/panes/sourcesSequence.js.
// core/ is pure, so tracking runs here unchanged and returns the same lists as on the main thread.
// Message in: {type: 'track', id, frames, raws, rig}, with `rig` a rig document or normalized rig (trackSequence normalizes it).
// Messages out: {type: 'progress', id, k, n} after each frame of each pass, then {type: 'done', id, lists} or {type: 'error', id, message}.
// Tracking always runs with options.cutoff false: every carried source is kept regardless of the lens, bounded only by maxCarryFrames.
// A source's direction, velocity, radiance, size, and carried state describe the scene, not the glass, so the result stays valid across a rig change.
// core/track.js applyCutoff then tests which carried sources reach the sensor of whichever rig is active when a frame is read (host/web/panes/sourcesSequence.js trackedAt), without re-tracking.
// The page keeps one worker between runs, so core/track.js keeps its field table cache, and cancels a run by terminating the worker.

import { trackSequence } from '../../core/track.js';
import { loadWasm } from './wasmLoader.js';

// The modules of core/ call the Rust core, so every message waits for the WebAssembly module; messages keep their order.
const ready = loadWasm();

self.onmessage = (event) => ready.then(() => handle(event));

function handle(event) {
  const m = event.data;
  if (!m || m.type !== 'track') return;
  try {
    const lists = trackSequence(m.frames, m.raws, m.rig, {
      cutoff: false,
      onProgress: (k, n) => self.postMessage({ type: 'progress', id: m.id, k, n }),
    });
    self.postMessage({ type: 'done', id: m.id, lists });
  } catch (err) {
    self.postMessage({ type: 'error', id: m.id, message: err && err.message ? err.message : String(err) });
  }
}
