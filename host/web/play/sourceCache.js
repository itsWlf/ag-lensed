// Per frame source cache for sequence playback: each frame's plate, its linear image, and its emitters, read ahead of the playhead within a memory budget.
// The provider is the sources pane's frame provider (host/web/panes/sourcesSequence.js frameProvider): plateAt(f), emittersAt(f), release(f), and signature(), which changes whenever an extraction or tracking setting changes the emitters.
// Entries made under another signature are dropped on the next read, so a threshold or tracking edit reloads the frames it affects.
// imageOf(plate) returns the plate's linear image (host/web/gpu/plate.js plateImage); its bytes count toward the budget, the emitters do not.
// Runs in Node with a fake provider, since it touches no DOM and no GPU.

import { emitterKey } from './keys.js';
import { evictionOrder } from './schedule.js';

// Creates the cache.
// Returns {get(f), peek(f), has(f), prefetch(frames, limit), trim(protect), clear(), setBudget(bytes), setPriority(frames), usage}.
// Frames are evicted as evictionOrder of host/web/play/schedule.js orders them against the priority list (the fill order from the playhead), so a looping playhead keeps the frames it needs next.
export function createSourceCache({ provider, imageOf, budgetBytes, concurrency = 2 }) {
  // Frame to {frame, sig, promise, value, bytes, lastUsed}.
  const entries = new Map();
  let budget = budgetBytes;
  let clock = 0;
  let loading = 0;
  let priority = [];
  const queue = [];

  function signature() {
    return provider ? provider.signature() : '';
  }

  // Drops frame f; release false keeps the provider's plate object, so the reread after a signature change reuses its decoded image.
  function drop(f, release = true) {
    const e = entries.get(f);
    if (!e) return;
    entries.delete(f);
    if (release && provider && provider.release) provider.release(f);
  }

  function current(f) {
    const e = entries.get(f);
    if (!e) return null;
    if (e.sig !== signature()) {
      drop(f, false);
      return null;
    }
    return e;
  }

  async function load(f) {
    const plate = await provider.plateAt(f);
    const emitters = await provider.emittersAt(f);
    const image = plate ? await imageOf(plate) : null;
    return {
      frame: f,
      plate,
      image,
      emitters: Array.isArray(emitters) ? emitters : [],
      emitterKey: emitterKey(emitters),
      plateId: plate ? (plate.path ? `${plate.path}#${f}` : `${plate.name}#${f}`) : null,
    };
  }

  // Resolves to {frame, plate, image, emitters, emitterKey, plateId} for frame f, read once per signature.
  function get(f) {
    let e = current(f);
    if (!e) {
      e = { frame: f, sig: signature(), value: null, bytes: 0, lastUsed: ++clock };
      e.promise = load(f).then((value) => {
        e.value = value;
        e.bytes = value.image && value.image.data ? value.image.data.byteLength : 0;
        if (entries.get(f) === e) trim(new Set([f]));
        return value;
      }, (err) => {
        if (entries.get(f) === e) entries.delete(f);
        throw err;
      });
      entries.set(f, e);
    }
    e.lastUsed = ++clock;
    return e.promise;
  }

  // The loaded value of frame f under the current signature, or null.
  function peek(f) {
    const e = current(f);
    return e && e.value ? e.value : null;
  }

  // Reads the first `limit` frames of `frames` that are not cached yet, at most `concurrency` at once.
  // Errors are left for get() to report.
  function prefetch(frames, limit) {
    queue.length = 0;
    const budgetLeft = budget - usage().bytes;
    for (const f of frames.slice(0, limit)) {
      if (current(f)) continue;
      queue.push(f);
    }
    // Plates of a frame are about the size of the last loaded one, so the prefetch stops where the budget would be exceeded.
    const sample = [...entries.values()].find((e) => e.bytes > 0);
    if (sample) {
      const fit = Math.max(0, Math.floor(budgetLeft / sample.bytes));
      queue.length = Math.min(queue.length, fit);
    }
    pump();
  }

  function pump() {
    while (loading < concurrency && queue.length) {
      const f = queue.shift();
      if (current(f)) continue;
      loading++;
      get(f).catch(() => {}).finally(() => {
        loading--;
        pump();
      });
    }
  }

  // Drops frames until the loaded bytes fit the budget, keeping the frames in `protect`: first those outside the priority list, least recently used first, then the latest in it.
  function trim(protect = new Set()) {
    if (usage().bytes <= budget) return;
    const loaded = [...entries.values()].filter((e) => e.value);
    for (const f of evictionOrder(loaded, priority, budget, protect)) drop(f);
  }

  function clear() {
    queue.length = 0;
    for (const f of [...entries.keys()]) drop(f);
  }

  function usage() {
    let bytes = 0;
    let frames = 0;
    for (const e of entries.values()) {
      if (!e.value) continue;
      bytes += e.bytes;
      frames++;
    }
    return { bytes, frames, loading };
  }

  return {
    get,
    peek,
    has: (f) => !!peek(f),
    prefetch,
    trim,
    clear,
    setPriority(frames) {
      priority = Array.isArray(frames) ? frames.slice() : [];
    },
    setBudget(bytes) {
      budget = bytes;
      trim();
    },
    get usage() {
      return usage();
    },
    // Frames loaded under the current signature.
    get frames() {
      return [...entries.values()].filter((e) => e.value && e.sig === signature()).map((e) => e.frame);
    },
  };
}
