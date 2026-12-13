// Transport and cache scheduling for sequence playback (docs/RENDERING.md, Sequence playback).
// Frame stepping within an in and out range, the order in which uncached frames are filled, the order in which cached frames are evicted, the memory a cached frame takes, and the effective frame rate.
// Pure module: no DOM, no GPU.

// Default playback settings, a view setting saved under lensed.playback (host/web/play/controller.js).
// fps: frame rate override, or null for the source's own rate (DEFAULT_FPS when the source has none).
// loop: wrap from the out point to the in point.
// fill: background fill of uncached frames in idle time, "off", "draft", or "full".
// cacheMB: GPU memory for cached frames.
// precision: "auto" (float when every frame of the range fits the budget at float, else half), "half", or "float".
// sourceMB: browser memory for decoded plate frames.
// prefetch: frames ahead of the playhead whose plate and emitters are read before they are needed.
// cullHeadroom: stops above render.exposure at which ghosts.minEnergy culls the cached ghost layer, so the exposure can rise that far without a ghost retrace.
export const PLAYBACK_DEFAULTS = Object.freeze({
  fps: null, loop: true, fill: 'full', cacheMB: 2048, precision: 'auto', sourceMB: 1024, prefetch: 12, cullHeadroom: 2,
});

export const FILL_MODES = ['off', 'draft', 'full'];
export const PRECISIONS = ['auto', 'half', 'float'];

// Frame rate used when the source names none.
export const DEFAULT_FPS = 24;

// Returns playback settings with every field valid, taking defaults for missing or invalid fields.
export function playbackSettings(value) {
  const v = value && typeof value === 'object' ? value : {};
  const d = PLAYBACK_DEFAULTS;
  const num = (x, lo, hi, fallback) => (typeof x === 'number' && Number.isFinite(x) && x >= lo && x <= hi ? x : fallback);
  return {
    fps: typeof v.fps === 'number' && v.fps > 0 && v.fps <= 1000 ? v.fps : null,
    loop: typeof v.loop === 'boolean' ? v.loop : d.loop,
    fill: FILL_MODES.includes(v.fill) ? v.fill : d.fill,
    cacheMB: num(v.cacheMB, 16, 1 << 20, d.cacheMB),
    precision: PRECISIONS.includes(v.precision) ? v.precision : d.precision,
    sourceMB: num(v.sourceMB, 16, 1 << 20, d.sourceMB),
    prefetch: Number.isInteger(v.prefetch) && v.prefetch >= 0 && v.prefetch <= 1000 ? v.prefetch : d.prefetch,
    cullHeadroom: num(v.cullHeadroom, 0, 24, d.cullHeadroom),
  };
}

// Frame rate of a source from an EXR header's metadata object: the standard framesPerSecond attribute (a rational, written by OpenImageIO as FramesPerSecond) or lensed:framesPerSecond.
// Accepts a number, [numerator, denominator], {numerator, denominator}, or a string "24", "24000/1001".
// Returns null when no attribute gives a positive rate.
export function fpsFromMetadata(metadata) {
  if (!metadata || typeof metadata !== 'object') return null;
  for (const [name, value] of Object.entries(metadata)) {
    if (!/framespersecond$/i.test(name.replace(/[^a-z]/gi, ''))) continue;
    const rate = rateOf(value);
    if (rate) return rate;
  }
  return null;
}

function rateOf(value) {
  let n = null;
  if (typeof value === 'number') n = value;
  else if (Array.isArray(value) && value.length === 2) n = Number(value[0]) / Number(value[1]);
  else if (value && typeof value === 'object' && 'numerator' in value) n = Number(value.numerator) / Number(value.denominator);
  else if (typeof value === 'string') {
    const m = value.trim().match(/^([\d.]+)\s*(?:\/\s*([\d.]+))?$/);
    if (m) n = Number(m[1]) / (m[2] ? Number(m[2]) : 1);
  }
  return Number.isFinite(n) && n > 0 && n <= 1000 ? n : null;
}

// The frames of a sorted list within [inFrame, outFrame]; null bounds mean the list's own first and last frames.
export function rangeFrames(frames, inFrame, outFrame) {
  const lo = inFrame ?? frames[0];
  const hi = outFrame ?? frames[frames.length - 1];
  return frames.filter((f) => f >= lo && f <= hi);
}

// The frame after `current` in playback order within the range, or null at the out point without loop.
// A current frame outside the range moves to the range's first frame.
export function nextFrame(range, current, loop) {
  if (!range.length) return null;
  const i = range.indexOf(current);
  if (i < 0) return range[0];
  if (i + 1 < range.length) return range[i + 1];
  return loop ? range[0] : null;
}

// Frames in the order the background fill renders them: the playhead, then the frames after it to the out point, then with loop from the in point up to the playhead, then without loop the frames before the playhead, nearest first.
export function fillOrder(range, playhead, loop) {
  const i = range.indexOf(playhead);
  if (i < 0) return range.slice();
  const ahead = range.slice(i);
  const before = range.slice(0, i);
  return loop ? [...ahead, ...before] : [...ahead, ...before.reverse()];
}

// Bytes of one cached frame: the primary and plate layers at the sensor size, the ghost layer at the ghost layer size, and the starburst, glare, contamination, and edgeScatter layers at the pattern layer size (the sensor size when it is not given), 4 channels of 2 (half) or 4 (float) bytes.
// plate false leaves the plate layer out.
export function frameBytes({ cols, rows, ghostCols, ghostRows, patternCols = cols, patternRows = rows, plate = true, half }) {
  const texel = half ? 8 : 16;
  return (cols * rows * (plate ? 2 : 1) + ghostCols * ghostRows + patternCols * patternRows * POST_LAYERS) * texel;
}

// The post layers a cached frame holds: starburst, glare, contamination, and edgeScatter.
export const POST_LAYERS = 4;

// Whether the cache stores half floats: "half" and "float" are fixed; "auto" uses float when `frames` frames fit the budget at float, else half.
export function useHalf(precision, budgetBytes, floatBytesPerFrame, frames) {
  if (precision === 'half') return true;
  if (precision === 'float') return false;
  return floatBytesPerFrame * Math.max(1, frames) > budgetBytes;
}

// Frames to evict, in order, so that the cached bytes fit within the budget.
// entries is [{frame, bytes, lastUsed}]; priority is the fill order (fillOrder), and protect a Set of frames never evicted.
// Frames outside the priority list go first, least recently used first, then the frames latest in the priority list.
export function evictionOrder(entries, priority, budgetBytes, protect = new Set()) {
  const rank = new Map(priority.map((f, i) => [f, i]));
  const sorted = entries.filter((e) => !protect.has(e.frame)).sort((a, b) => {
    const ra = rank.has(a.frame) ? rank.get(a.frame) : -1;
    const rb = rank.has(b.frame) ? rank.get(b.frame) : -1;
    if (ra === -1 && rb === -1) return a.lastUsed - b.lastUsed;
    if (ra === -1) return -1;
    if (rb === -1) return 1;
    return rb - ra;
  });
  let total = entries.reduce((s, e) => s + e.bytes, 0);
  const out = [];
  for (const e of sorted) {
    if (total <= budgetBytes) break;
    out.push(e.frame);
    total -= e.bytes;
  }
  return out;
}

// Frames of the fill order the budget holds, given the bytes of one frame; at least the playhead.
export function fillCapacity(budgetBytes, bytesPerFrame) {
  return Math.max(1, Math.floor(budgetBytes / Math.max(1, bytesPerFrame)));
}

// The next frame the background fill renders, or null when every frame of the fill order the budget holds is ready.
// order is the fill order (fillOrder); ready(f) is true when frame f's cache entry serves the fill; bytesOf(f) is the bytes of frame f's entry; perFrame is the bytes of a frame laid out at the fill's quality.
// Ready frames count their own bytes and the others perFrame, in fill order, and the fill stops at the first frame that would pass the budget, so it never renders a frame that evicting would cost a frame earlier in the order.
// The first frame of the order (the playhead) is always within the budget.
export function fillPlan(order, { ready, bytesOf, perFrame, budgetBytes }) {
  let used = 0;
  for (let i = 0; i < order.length; i++) {
    const f = order[i];
    const ok = ready(f);
    used += ok ? bytesOf(f) : perFrame;
    if (i > 0 && used > budgetBytes) return null;
    if (!ok) return f;
  }
  return null;
}

// Effective frame rate from the times frames were shown, over the last `windowMs`.
// Returns frames per second from the first to the last time in the window, or 0 with fewer than two.
export function measuredFps(times, now, windowMs = 1000) {
  const recent = times.filter((t) => now - t <= windowMs);
  if (recent.length < 2) return 0;
  const span = recent[recent.length - 1] - recent[0];
  return span > 0 ? ((recent.length - 1) * 1000) / span : 0;
}
