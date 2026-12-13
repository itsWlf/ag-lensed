// @ts-check
// Source tracking across frames: matches emitters frame to frame, estimates their angular velocity, and carries sources that leave the frame until the lens no longer puts any of their light on the sensor.
// The rule and its limits are in docs/TRACKING.md.
// The functions call the Rust core (engine/lensed-core/src/track.rs) through the WebAssembly module of core/wasm.js; emitters cross as JSON text, and the returned emitters keep every field of the caller's emitters.
// Pure module, no DOM, no fetch.

import { normalizeRig } from './rig.js';
import { fieldContext, rigPaths, createFieldTable, fieldReach } from './cutoff.js';
import { wasm } from './wasm.js';

// Field tables kept between calls, keyed by the rig fields they depend on.
const TABLE_CACHE_SIZE = 4;
const tableCache = new Map();

const flat = (dirs) => Float64Array.from(dirs.flat());

// Angle in radians between two unit vectors, accurate for small angles.
export function angleBetween(a, b) {
  return wasm().track_angle_between(a[0], a[1], a[2], b[0], b[1], b[2]);
}

// Rotates the unit vector v by the rotation vector w (axis times angle in radians), with the Rodrigues formula.
export function rotate(v, w) {
  return Array.from(wasm().track_rotate(v[0], v[1], v[2], w[0], w[1], w[2]));
}

// Gain of a carried source's radiance after `carriedFrames` frames off the plate (sources.track.fadeStartFrames and maxCarryFrames).
// 1 up to fadeStartFrames, then falling linearly so the frame after maxCarryFrames, where the source is dropped, would be 0; 1 throughout when fadeStartFrames is at or past maxCarryFrames.
export function carryFade(carriedFrames, track) {
  return wasm().track_carry_fade(carriedFrames, track.fadeStartFrames, track.maxCarryFrames);
}

// Paths the renderer draws for a rig, as indices into rigPaths(rig).paths: the direct path when render.primary is set, and each ghost not disabled by an override when render.ghosts is set.
export function drawnPathIndices(rig) {
  return Array.from(wasm().track_drawn_path_indices(JSON.stringify(rig)));
}

// Returns a field table (core/cutoff.js createFieldTable) for a normalized rig, reusing one built for the same lens, sensor, and ghost settings.
function tableFor(r) {
  const key = JSON.stringify([r.lens.surfaces, r.sensor.z, r.sensor.width, r.sensor.height, r.ghosts.maxReflections]);
  let table = tableCache.get(key);
  if (!table) {
    table = createFieldTable(r.lens, rigPaths(r).paths, fieldContext(r));
    tableCache.set(key, table);
    while (tableCache.size > TABLE_CACHE_SIZE) tableCache.delete(tableCache.keys().next().value);
  }
  return table;
}

// Minimum cost assignment of an n by n cost matrix (rows of arrays), by the Hungarian method with potentials (Kuhn 1955, Munkres 1957), O(n^3).
// Returns, per row, the assigned column.
// Rows are processed in order and columns are scanned in order with a strict comparison, so among assignments of equal total cost the result depends only on the order of the rows and columns.
export function assign(cost) {
  const n = cost.length;
  return wasm().track_assign(n, Float64Array.from(cost.flat()));
}

// Matches predicted track directions to detected directions.
// A pair is feasible when the angle between them is at most `gate` radians.
// The matching minimizes the sum of matched angles plus `gate` for every track and every detection left unmatched, so a feasible pair is always preferred to leaving both unmatched.
// Tracks and detections are split into groups connected by feasible pairs, and each group is solved with assign() on a matrix padded with one unmatched slot per track and per detection.
// Within a group rows follow the track order and columns the detection order.
// Returns, per track, the matched detection index or -1.
export function matchDirections(predicted, detected, gate) {
  return wasm().track_match_directions(flat(predicted), flat(detected), gate);
}

// Advances the tracked emitters of the previous frame to the current frame.
// `previous` is the array this function returned for the previous frame, or [] to start; `current` is the list of emitters extracted for the current frame.
// `dt` is the number of frames from the previous frame to the current one, > 0.
// options.table is a field table of core/cutoff.js for the rig; by default one is built from the rig and kept between calls.
// options.cutoff, true by default, drops a carried emitter whose predicted direction does not reach the sensor (the fieldReach rule below).
// With options.cutoff false a carried emitter is kept regardless of the lens, bounded only by maxCarryFrames, so the same rig's field table is never built here; applyCutoff below re-applies the field reach of any rig afterward, without re-tracking.
// Returns the tracked emitters of the current frame: the current emitters in their order, each with trackId and velocity, followed by the carried emitters of tracks not matched this frame.
// velocity is the angular velocity in radians per frame as a rotation vector (axis times rate), so a direction moves as velocity x dir; it is null for a track seen in one frame only.
// Matching (sources.track.matchRadiusDeg): each previous track predicts its direction by rotating it by velocity times dt, and predictions are matched to current directions by matchDirections.
// A matched emitter keeps the track's trackId, and its velocity is the rotation from the track's previous direction to its current one over dt.
// An emitter whose component touches the plate edge (edge true) keeps the track's velocity instead when the track has one, since its center is an estimate.
// Every tracked emitter carries `whole`, the radiance and angularRadius of its track's last detection that did not touch the plate edge, or null when there is none yet.
// An emitter touching the plate edge takes its radiance and angularRadius from `whole` when its track has one, since a source partly or mostly off the plate is measured from what is visible (docs/EDGE.md).
// An unmatched current emitter starts a new track.
// Carrying (sources.track.enabled): an unmatched track with a velocity is carried when its predicted image disk is not entirely on the frame.
// Merging: when an unmatched track's prediction lies within the match radius of a current emitter matched to another track, and both tracks have a velocity, the two sources overlap on the plate; both tracks are carried at their predictions and the merged emitter is not returned.
// A carried emitter keeps its radiance and angularRadius (from `whole` when its track has one) and its distanceMm, moves to its predicted direction, and has carried true and carriedFrames counting the frames since it was last seen.
// Its velocity is multiplied by (1 - sources.track.damping) per frame before each step, so damping 0 keeps it constant.
// Its radiance is that radiance times carryFade (sources.track.fadeStartFrames), and it carries `carryBase`, the radiance and angularRadius before the fade, and `carryFade`, the gain.
// With options.cutoff true (the default), a carried emitter is dropped when fieldReach finds no surviving ray of a drawn path (drawnPathIndices) landing on the sensor at its predicted direction.
// A carried emitter is also dropped when carriedFrames would exceed sources.track.maxCarryFrames, whether or not the cutoff is applied here.
// A carried emitter that is matched again continues its track with carried false and carriedFrames 0.
// The returned array has a nextTrackId property, the id the next new track gets, so ids of dropped tracks are not reused.
export function trackEmitters(previous, current, rig, dt = 1, options = {}) {
  if (!(typeof dt === 'number' && dt > 0 && Number.isFinite(dt))) throw new Error('trackEmitters: dt must be a number of frames > 0');
  const r = normalizeRig(rig);
  const prev = previous || [];
  const cur = current || [];
  const nextTrackId = Number.isInteger(prev.nextTrackId) ? prev.nextTrackId : 0;
  const cutoff = r.sources.track.enabled && options.cutoff !== false;
  const args = [JSON.stringify(prev), nextTrackId, JSON.stringify(cur), JSON.stringify(r), dt];
  const state = JSON.parse(cutoff ? wasm().track_step(...args, (options.table || tableFor(r)).handle) : wasm().track_step_without_cutoff(...args));
  // The emitter a returned one stands for: a current emitter in its place, else the previous track it carries.
  const byTrack = new Map(prev.map((e) => [e.trackId, e]));
  const out = state.emitters.map((t, n) => {
    if (t.carried) {
      const { pixel, pixelCount, ...rest } = byTrack.get(t.trackId);
      return {
        ...rest,
        radiance: t.radiance,
        angularRadius: t.angularRadius,
        carryBase: t.carryBase,
        carryFade: t.carryFade ?? 1,
        dir: t.dir,
        inFrame: t.inFrame,
        edge: false,
        hiddenFraction: 1,
        velocity: t.velocity ?? null,
        carried: true,
        carriedFrames: t.carriedFrames,
      };
    }
    const e = cur[n];
    const whole = t.whole ?? null;
    const size = e.edge && whole ? { radiance: t.radiance, angularRadius: t.angularRadius } : {};
    return { ...e, ...size, trackId: t.trackId, velocity: t.velocity ?? null, carried: false, carriedFrames: 0, whole };
  });
  out.nextTrackId = state.nextTrackId;
  out.sharedVelocity = state.sharedVelocity ?? null;
  return out;
}

// Re-applies the field cutoff of a rig to a frame list already returned by trackEmitters or trackSequence, without re-matching.
// Meant for a list tracked with options.cutoff false, so every carried source was kept regardless of the lens, bounded only by maxCarryFrames.
// A carried emitter is dropped from the returned list when fieldReach (core/cutoff.js) finds no surviving ray of a drawn path (drawnPathIndices) landing on the sensor at its `dir`; every other emitter, carried or not, is kept as is.
// A source dropped for one rig is not lost: its trackId, velocity, whole, and dir still come from the original track, so switching to a rig that reaches it again, including back to the one it was tracked with, resumes it without starting a new track.
// options.table reuses a field table (core/cutoff.js createFieldTable); by default one is built for the rig and kept between calls (the same cache trackEmitters uses, keyed by lens, sensor, and ghost settings).
export function applyCutoff(list, rig, options = {}) {
  if (!list.some((e) => e.carried)) return list;
  const r = normalizeRig(rig);
  const table = options.table || tableFor(r);
  const irisRadius = table.ctx?.irisRadius ?? fieldContext(r).irisRadius;
  const pathIndices = drawnPathIndices(r);
  const sensor = { width: r.sensor.width, height: r.sensor.height };
  return list.filter((e) => !e.carried || fieldReach(table, e.dir, { irisRadius, sensor, pathIndices }).onSensor);
}

// Smallest number of directions that agree on a shared motion before it is used.
export const SHARED_MOTION_MIN = 2;

// The angular velocity most tracks share, in radians per frame as a rotation vector, or null.
// With at least SHARED_MOTION_MIN tracks that have a velocity, it is the componentwise median of their step velocities.
// Otherwise each previous direction is paired with its nearest detection within `search` radians, and the componentwise median of those rotations is taken; it is kept only when it brings at least SHARED_MOTION_MIN of those directions, and at least half of them, within `gate` of a detection.
export function sharedMotion(prev, stepVelocity, detected, search, gate, dt) {
  const velocities = Float64Array.from(stepVelocity.flatMap((w) => w || [NaN, NaN, NaN]));
  const w = wasm().track_shared_motion(flat(prev.map((e) => e.dir)), velocities, flat(detected), search, gate, dt);
  return w ? Array.from(w) : null;
}

// Offset added to the trackId of a source carried backward, so its id never collides with a forward track's.
export const BACKWARD_TRACK_OFFSET = 1000000;

// Tracks a whole sequence: `frames` are the frame numbers in increasing order and `raws` the extracted emitters of each.
// The forward pass is trackEmitters from the first frame to the last.
// With sources.track.backward the same tracking runs from the last frame to the first, so a source that enters the frame is carried backward to the frames before it was first seen, as one leaving the frame is carried forward.
// A frame's result is its forward list plus the backward carried emitters that lie farther than sources.track.matchRadiusDeg from every forward emitter; those have carriedBackward true, trackId offset by BACKWARD_TRACK_OFFSET, and their velocity negated so it points forward in time.
// options.cutoff and options.table are forwarded to trackEmitters as is; options.onProgress(k, n), when given, is called after each frame of each pass.
// Returns an array of emitter lists, one per frame.
export function trackSequence(frames, raws, rig, options = {}) {
  const r = normalizeRig(rig);
  const n = frames.length;
  const passes = r.sources.track.backward ? 2 : 1;
  const step = (k) => { if (options.onProgress) options.onProgress(k, n * passes); };
  const forward = new Array(n);
  let prev = [];
  for (let k = 0; k < n; k++) {
    prev = trackEmitters(prev, raws[k], r, k === 0 ? 1 : frames[k] - frames[k - 1], options);
    forward[k] = prev;
    step(k + 1);
  }
  if (!r.sources.track.backward) return forward;
  const rigText = JSON.stringify(r);
  const out = new Array(n);
  prev = [];
  for (let k = n - 1; k >= 0; k--) {
    prev = trackEmitters(prev, raws[k], r, k === n - 1 ? 1 : frames[k + 1] - frames[k], options);
    const extra = Array.from(wasm().track_backward_extras(flat(forward[k].map((e) => e.dir)), JSON.stringify(prev), rigText), (i) => {
      const e = prev[i];
      return { ...e, trackId: BACKWARD_TRACK_OFFSET + e.trackId, velocity: e.velocity ? e.velocity.map((v) => -v) : null, carriedBackward: true };
    });
    out[k] = extra.length ? [...forward[k], ...extra] : forward[k];
    step(n + (n - k));
  }
  return out;
}
