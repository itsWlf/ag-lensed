// GPU textures of the per frame playback cache (docs/RENDERING.md, Sequence playback).
// Each cached frame holds the layers of host/web/play/keys.js STAGES in its own textures (primary, ghosts, plate, starburst, glare, contamination, edgeScatter), plus a record per stage of the key it was drawn with, and the frame's emitters for the sensor stage.
// Textures are rgba32float or rgba16float (the precision setting); evicted textures go to a pool and are reused by the next frame of the same size and format.
// A float16 copy of a float32 ghost layer or post layer is stored times HALF_GHOST_SCALE, so values near 1e-6 stay in the float16 normal range, as the renderer's own float16 ghost and pattern layers do.
// The post layers (starburst, glare, contamination, edgeScatter) have the pattern layer size, the ghost layer the ghost layer size.

import { frameBytes } from './schedule.js';

// Scale of ghost and post layers stored as float16 from float32 layers; FP16_GHOST_PRESCALE of the engine (engine/lensed-gpu/src/gpu.rs).
export const HALF_GHOST_SCALE = 256;

const USAGE = () => GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING;

// Creates the cache on a device.
// Returns {ensure(frame, layout), get(frame), delete(frame), clear(), entries, bytes}.
export function createFrameCache(device) {
  // Frame to entry.
  const entries = new Map();
  // Free textures by "width x height format".
  const pool = new Map();
  let clock = 0;

  function take(width, height, format, label) {
    const key = `${width}x${height} ${format}`;
    const list = pool.get(key);
    if (list && list.length) return list.pop();
    return device.createTexture({ size: [width, height], format, usage: USAGE(), label });
  }

  function give(texture) {
    const key = `${texture.width}x${texture.height} ${texture.format}`;
    if (!pool.has(key)) pool.set(key, []);
    pool.get(key).push(texture);
  }

  // Gives an entry's textures to the pool, or destroys them when `destroy` is set.
  function release(entry, destroy = false) {
    for (const slot of Object.values(entry.slots)) {
      if (!slot) continue;
      if (destroy) slot.texture.destroy();
      else give(slot.texture);
    }
    entry.slots = {};
  }

  // Returns the entry of `frame` laid out as `layout`: {layerSize: [cols, rows], ghostSize: [cols, rows], patternSize: [cols, rows], format, layerFormat, plate}.
  // An entry with another layout destroys its textures, since later frames take the new layout too, and starts empty.
  // plate false leaves out the plate layer, for a frame without a plate.
  function ensure(frame, layout) {
    const sig = JSON.stringify([layout.layerSize, layout.ghostSize, layout.patternSize, layout.format, !!layout.plate]);
    let entry = entries.get(frame);
    if (entry && entry.layout !== sig) {
      release(entry, true);
      entries.delete(frame);
      entry = null;
    }
    if (!entry) {
      const [cols, rows] = layout.layerSize;
      const [gc, gr] = layout.ghostSize;
      const [pc, pr] = layout.patternSize || layout.layerSize;
      const half = layout.format === 'rgba16float';
      const ghostScale = half && layout.layerFormat === 'rgba32float' ? HALF_GHOST_SCALE : 1;
      const slots = {
        primary: { texture: take(cols, rows, layout.format, `cache primary ${frame}`), scale: 1 },
        ghosts: { texture: take(gc, gr, layout.format, `cache ghosts ${frame}`), scale: ghostScale },
        starburst: { texture: take(pc, pr, layout.format, `cache starburst ${frame}`), scale: ghostScale },
        glare: { texture: take(pc, pr, layout.format, `cache glare ${frame}`), scale: ghostScale },
        contamination: { texture: take(pc, pr, layout.format, `cache contamination ${frame}`), scale: ghostScale },
        edgeScatter: { texture: take(pc, pr, layout.format, `cache edgeScatter ${frame}`), scale: ghostScale },
      };
      if (layout.plate) slots.plate = { texture: take(cols, rows, layout.format, `cache plate ${frame}`), scale: 1 };
      entry = {
        frame,
        layout: sig,
        format: layout.format,
        slots,
        // Stage name to {key, quality, provisional, cullExposure, size} (host/web/play/keys.js stageValid).
        stages: {},
        emitters: [],
        plate: false,
        sourceSig: '',
        source: null,
        bytes: frameBytes({ cols, rows, ghostCols: gc, ghostRows: gr, patternCols: pc, patternRows: pr, plate: !!layout.plate, half }),
        lastUsed: 0,
      };
      entries.set(frame, entry);
    }
    entry.lastUsed = ++clock;
    return entry;
  }

  function get(frame) {
    const entry = entries.get(frame);
    if (entry) entry.lastUsed = ++clock;
    return entry || null;
  }

  function remove(frame) {
    const entry = entries.get(frame);
    if (!entry) return;
    release(entry);
    entries.delete(frame);
  }

  // Drops every entry and destroys the pooled textures.
  function clear() {
    for (const f of [...entries.keys()]) remove(f);
    for (const list of pool.values()) for (const t of list) t.destroy();
    pool.clear();
  }

  return {
    ensure,
    get,
    peek: (frame) => entries.get(frame) || null,
    delete: remove,
    clear,
    get entries() {
      return [...entries.values()];
    },
    // Bytes held by cached frames; pooled textures are not counted, since the next frame reuses them.
    get bytes() {
      let total = 0;
      for (const e of entries.values()) total += e.bytes;
      return total;
    },
    get pooledBytes() {
      let total = 0;
      for (const list of pool.values()) for (const t of list) total += t.width * t.height * (t.format === 'rgba16float' ? 8 : 16);
      return total;
    },
    // Destroys pooled textures, to give their memory back after the budget shrinks.
    drain() {
      for (const list of pool.values()) for (const t of list) t.destroy();
      pool.clear();
    },
  };
}
