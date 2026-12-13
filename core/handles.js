// @ts-check
// Keeps one handle of the WebAssembly module per lens object, so a lens crosses to the module once and every later call sends numbers only.
// A lens object is treated as immutable once it has been traced: normalizeRig returns a new lens for every document, and the page never edits a normalized rig in place.
// A handle is made again when the lens's surfaces, walls, sensorPlane, irisFace, or hoodAperture is replaced by another object; an edit inside one of them is not seen, and forgetLens drops the handle after such an edit.
// Pure module, no DOM, no fetch.

import { wasm } from './wasm.js';

// Numbers per ray given to traceRays: origin x, y, z, direction x, y, z, and the wavelength in nanometers.
export const RAY_STRIDE = 7;

// Numbers per ray returned by traceRays, and the place of each in a ray's block.
export const RESULT_STRIDE = 13;
export const RESULT = Object.freeze({ alive: 0, pos: 1, dir: 4, throughput: 7, stopUV: 8, stopThroughput: 10, rim: 11, rimThroughput: 12 });

// The keys of paraxialTrace (core/sensor.js) in the order the module returns their values.
export const PARAXIAL_KEYS = Object.freeze(['efl', 'eflX', 'eflY', 'bfl', 'entrancePupilZ', 'entrancePupilRadius', 'exitPupilZ', 'exitPupilRadius', 'backFocusZ', 'stopZ', 'bflX', 'backFocusZX', 'entrancePupilZX', 'entrancePupilRadiusX']);

const FLAG_GEOMETRY_ONLY = 1;
const FLAG_WALL_TILT = 2;
const FLAG_WALL_FACETS = 4;
const PATH_REFLECTIONS = 0;
const PATH_WALL = 1;

const NO_INTS = new Int32Array(0);
const NO_NUMBERS = new Float64Array(0);

const entries = new WeakMap();

// Returns the module's handle of a lens ({surfaces, walls, ...} with vertexZ on every surface, and the sensorPlane, irisFace, and hoodAperture normalizeRig attaches), making it on the first call.
export function lensHandle(lens) {
  return lensEntry(lens).handle;
}

// Returns the record kept for a lens: {handle}, with the fields traceRay of core/trace.js keeps on it to know which path, sequence, and media the handle holds.
export function lensEntry(lens) {
  const e = entries.get(lens);
  if (e && e.surfaces === lens.surfaces && e.count === lens.surfaces.length && e.walls === lens.walls && e.sensorPlane === lens.sensorPlane && e.irisFace === lens.irisFace && e.hoodAperture === lens.hoodAperture) return e;
  if (e) e.handle.free();
  const { LensHandle } = wasm();
  const handle = new LensHandle(JSON.stringify({ lens, sensorPlane: lens.sensorPlane ?? null, irisFace: lens.irisFace ?? null, hoodAperture: lens.hoodAperture ?? null }));
  const made = { handle, surfaces: lens.surfaces, count: lens.surfaces.length, walls: lens.walls, sensorPlane: lens.sensorPlane, irisFace: lens.irisFace, hoodAperture: lens.hoodAperture };
  entries.set(lens, made);
  return made;
}

const NO_MEDIA = new Float64Array(0);

// Makes the handle of a lens record use `media` (the index of each medium, treated as immutable) in place of the media of each ray's wavelength, or go back to those for a missing `media`.
// The media cross only when they are not the ones the handle holds.
export function useMedia(entry, media) {
  if (media) {
    const last = media[media.length - 1];
    if (entry.media !== media || entry.mediaLength !== media.length || entry.mediaLast !== last || entry.mediaSecond !== media[1]) {
      entry.handle.set_media(media);
      entry.media = media;
      entry.mediaLength = media.length;
      entry.mediaLast = last;
      entry.mediaSecond = media[1];
    }
  } else if (entry.media) {
    entry.handle.set_media(NO_MEDIA);
    entry.media = null;
  }
}

// Drops the handle of a lens, so the next call makes it again from the lens as it is now.
export function forgetLens(lens) {
  const e = entries.get(lens);
  if (!e) return;
  e.handle.free();
  entries.delete(lens);
}

// Returns a path as the module reads it: empty for the direct path (null), the code and the pairs for {reflectAt}, or the code, wall, and groove order for {wallAt, order}.
export function encodePath(path) {
  if (!path) return NO_INTS;
  if (path.wallAt !== undefined) return Int32Array.of(PATH_WALL, Number.isInteger(path.wallAt) ? path.wallAt : -1, path.order || 0);
  const at = Array.isArray(path.reflectAt) ? path.reflectAt : [];
  const out = new Int32Array(at.length + 1);
  out[0] = PATH_REFLECTIONS;
  for (let i = 0; i < at.length; i++) out[i + 1] = Number.isInteger(at[i]) ? at[i] : -1;
  return out;
}

// Returns a sequence of encounters [{surface, reflect, forward, order}] as the module reads it: per encounter the surface index, 1 for a reflection plus 2 for an arrival toward +z, and the groove order.
export function encodeSequence(sequence) {
  const out = new Int32Array(sequence.length * 3);
  for (let i = 0; i < sequence.length; i++) {
    const e = sequence[i];
    out[3 * i] = e.surface;
    out[3 * i + 1] = (e.reflect ? 1 : 0) | (e.forward ? 2 : 0);
    out[3 * i + 2] = e.order || 0;
  }
  return out;
}

// Returns the paraxial values of a lens at a wavelength with the keys of paraxialTrace (core/sensor.js).
export function paraxialOf(lens, lambdaNm) {
  const values = lensHandle(lens).paraxial(lambdaNm);
  const out = {};
  for (let i = 0; i < PARAXIAL_KEYS.length; i++) out[PARAXIAL_KEYS[i]] = values[i];
  return out;
}

// Traces rays through a lens along one path and returns a Float64Array of RESULT_STRIDE numbers per ray, laid out as RESULT names: what traceRay (core/trace.js) returns for each ray, with stopUV as NaN, NaN for a ray that never crossed the stop.
// `rays` holds RAY_STRIDE numbers per ray.
// `options` is that of traceRay: `media`, `sequence` (an array of encounters, or the Int32Array of encodeSequence), `geometryOnly`, `wallTilt`, and `wallFacets`.
export function traceRays(lens, rays, path = null, options = null) {
  const o = options || {};
  const sequence = o.sequence ? (o.sequence instanceof Int32Array ? o.sequence : encodeSequence(o.sequence)) : NO_INTS;
  const tilt = o.wallFacets ? null : o.wallTilt;
  const flags = (o.geometryOnly ? FLAG_GEOMETRY_ONLY : 0) | (tilt ? FLAG_WALL_TILT : 0) | (o.wallFacets ? FLAG_WALL_FACETS : 0);
  return lensHandle(lens).trace_rays(rays, sequence.length ? NO_INTS : encodePath(path), sequence, o.media || NO_NUMBERS, flags, tilt ? tilt[0] : 0, tilt ? tilt[1] : 0);
}
