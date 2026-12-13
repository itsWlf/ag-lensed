// @ts-check
// STMaps for relensing a plate: the direct path chief ray of every pixel, mapped between the lensed sensor image and an ideal pinhole image.
// kernels/stmap.wgsl implements the same mechanism, and tests/stmap.test.js compares the two.
// Pure module, no DOM, no fetch.
//
// Conventions.
// The ideal image is a pinhole at distance efl in front of the same sensor, with efl the paraxial focal length at STMAP_EFL_LAMBDA_NM, the pinhole of core/sources.js.
// A direction d (from the lens toward the scene, d.z < 0) lands on the ideal sensor at (efl d.x / d.z, efl d.y / d.z).
// The lensed image of a direction is where its chief ray (the ray through the center of the stop) crosses the sensor plane at rig.sensor.z.
// Semi diameters do not clip these rays: an STMap is geometry only, and vignetting belongs to the render.
// A ray that misses a surface or is totally internally reflected marks its pixel invalid.
//
// Map values follow the Nuke STMap convention: u = 0 at the left edge and 1 at the right edge, v = 0 at the bottom edge and 1 at the top edge.
// With sensorToPixel in core/sensor.js, u = col / cols and v = 1 - row / rows, so for a sensor point (x, y) in mm: u = 0.5 - x / width, v = 0.5 - y / height.
// Rows are stored top first, as /api/exr/write expects, so row 0 of a map is the top of the image.
// A map is a Float32Array of cols * rows * 3 values (u, v, 0) per pixel; invalid pixels hold (INVALID_UV, INVALID_UV, 0).
//
// The distort map holds, for each lensed pixel, the ideal pixel its light came from: STMap applied to an ideal render gives the lensed image.
// The undistort map holds, for each ideal pixel, the lensed pixel that shows the same direction: STMap applied to a plate removes the lens.

import { intersectSurface, mediumIndices } from './trace.js';
import { lensEntry, useMedia } from './handles.js';
import { scratch } from './wasm.js';
import { paraxialTrace } from './sensor.js';
import { stopIndex } from './prescription.js';

// Wavelength of the mono maps, in nanometers.
export const STMAP_LAMBDA_NM = 550;

// Wavelengths of the chromatic maps, written as the layers red, green, and blue: red is the long wavelength.
export const CHROMATIC_LAMBDAS_NM = [650, 550, 450];

// Layer names of the chromatic maps, in the order of CHROMATIC_LAMBDAS_NM.
export const CHROMATIC_LAYERS = ['red', 'green', 'blue'];

// The ideal pinhole uses the paraxial efl at this wavelength for every map, so the chromatic maps share one ideal image.
export const STMAP_EFL_LAMBDA_NM = 550;

// Value written to u and v of a pixel whose chief ray could not be traced; Nuke samples outside the image there.
export const INVALID_UV = -1;

// Settings of the chief ray solver, shared with kernels/stmap.wgsl through its parameter buffer.
// The solver is Newton's method on the stop hit, with a forward difference Jacobian.
export const SOLVER = {
  // Newton iterations at most.
  iterations: 8,
  // Difference step for ray slopes traced from the sensor (dimensionless).
  slopeStep: 1e-3,
  // Difference step in millimeters for ray offsets traced from the scene.
  offsetStep: 1e-2,
  // A stop hit within this many millimeters of the stop center ends the iteration early.
  convergedMm: 1e-9,
  // A chief ray whose final stop hit is farther than this many millimeters from the stop center is invalid.
  acceptMm: 1e-3,
};

// Returns the geometry both the CPU and GPU solvers read for a normalized rig.
// `startZ` is the plane rays from the scene start on, in front of every surface.
export function stmapSetup(rig) {
  const lens = rig.lens;
  const surfaces = lens.surfaces;
  const stop = stopIndex(surfaces);
  if (stop < 0) throw new Error('stmap: lens has no stop');
  const para = paraxialTrace(lens, STMAP_EFL_LAMBDA_NM);
  if (!(para.efl > 0) || !Number.isFinite(para.efl)) throw new Error('stmap: the lens needs a positive finite paraxial efl');
  const sd0 = surfaces[0].semiDiameter;
  return {
    stop,
    efl: para.efl,
    sensorZ: rig.sensor.z,
    sensorWidth: rig.sensor.width,
    sensorHeight: rig.sensor.height,
    exitPupilZ: para.exitPupilZ,
    entrancePupilZ: para.entrancePupilZ,
    startZ: Math.min(surfaces[0].vertexZ, para.entrancePupilZ) - 2 * sd0 - 1,
  };
}

// Converts a sensor point in mm to STMap (u, v).
export function sensorToUV(setup, x, y) {
  return [0.5 - x / setup.sensorWidth, 0.5 - y / setup.sensorHeight];
}

// Converts STMap (u, v) to a sensor point in mm.
export function uvToSensor(setup, u, v) {
  return [(0.5 - u) * setup.sensorWidth, (0.5 - v) * setup.sensorHeight];
}

// Sensor point of the center of pixel (col, row) on a cols by rows grid over the sensor, row 0 at the top (pixelToSensor in core/sensor.js).
export function pixelCenterToSensor(setup, cols, rows, col, row) {
  return [(0.5 - (col + 0.5) / cols) * setup.sensorWidth, ((row + 0.5) / rows - 0.5) * setup.sensorHeight];
}

// Ideal pinhole sensor point of a direction toward the scene, or null when the direction does not point into the scene.
function idealSensorPoint(setup, d) {
  if (!(d[2] < 0)) return null;
  return [(setup.efl * d[0]) / d[2], (setup.efl * d[1]) / d[2]];
}

// Unit direction toward the scene seen at an ideal pinhole sensor point.
function idealDirection(setup, x, y) {
  const l = Math.hypot(x, y, setup.efl);
  return [-x / l, -y / l, -setup.efl / l];
}

function normalize(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return [v[0] / l, v[1] / l, v[2] / l];
}

// Traces from the sensor side toward the scene through surfaces hi down to lo (both inclusive).
function traceBackward(lens, n, p, d, hi, lo) {
  // One call of the Rust core (lensed_pack::stmap::trace_backward) for the whole segment, through the lens's handle.
  const e = lensEntry(lens);
  useMedia(e, n);
  if (!e.handle.trace_backward(p[0], p[1], p[2], d[0], d[1], d[2], hi, lo)) return null;
  const out = scratch();
  return { p: [out[0], out[1], out[2]], d: [out[3], out[4], out[5]] };
}

// Traces from the scene side toward the sensor through surfaces from..to-1 in order.
// Semi diameters do not clip the ray.
// Returns {p, d} at the last surface crossed, or null when the ray misses a surface or is totally internally reflected.
export function traceForward(lens, n, p, d, from, to) {
  // One call of the Rust core (lensed_pack::stmap::trace_forward) for the whole segment, through the lens's handle.
  const e = lensEntry(lens);
  useMedia(e, n);
  if (!e.handle.trace_forward(p[0], p[1], p[2], d[0], d[1], d[2], from, to)) return null;
  const out = scratch();
  return { p: [out[0], out[1], out[2]], d: [out[3], out[4], out[5]] };
}

// Hit of a ray on the stop plane, or null.
function stopHit(lens, ray, stop) {
  const t = intersectSurface(lens.surfaces[stop], ray.p, ray.d, true);
  if (t < 0) return null;
  return [ray.p[0] + t * ray.d[0], ray.p[1] + t * ray.d[1]];
}

// Newton's method on a two parameter aim q so that residual(q), the stop hit, is (0, 0).
// Returns {q, r} with the last residual, or null when a trace fails or the Jacobian is singular.
function solveAim(residual, q0, step) {
  let q = [q0[0], q0[1]];
  let r = residual(q);
  if (!r) return null;
  for (let it = 0; it < SOLVER.iterations; it++) {
    if (Math.hypot(r[0], r[1]) < SOLVER.convergedMm) break;
    const rx = residual([q[0] + step, q[1]]);
    const ry = residual([q[0], q[1] + step]);
    if (!rx || !ry) return null;
    const a = (rx[0] - r[0]) / step;
    const b = (ry[0] - r[0]) / step;
    const c = (rx[1] - r[1]) / step;
    const e = (ry[1] - r[1]) / step;
    const det = a * e - b * c;
    if (det === 0 || !Number.isFinite(det)) return null;
    q = [q[0] - (e * r[0] - b * r[1]) / det, q[1] - (a * r[1] - c * r[0]) / det];
    r = residual(q);
    if (!r) return null;
  }
  return { q, r };
}

// Traces the chief ray that lands on sensor point (x, y) backward into the scene at a wavelength.
// The aim is the ray slope (dx / -dz, dy / -dz) leaving the sensor, started toward the paraxial exit pupil center.
// Returns the unit direction toward the scene, or null.
export function chiefDirectionFromSensor(lens, setup, x, y, lambdaNm, n = mediumIndices(lens, lambdaNm)) {
  const ray = chiefRayFromSensor(lens, setup, x, y, lambdaNm, n);
  return ray ? ray.d : null;
}

// Traces the chief ray that lands on sensor point (x, y) backward into the scene at a wavelength, as chiefDirectionFromSensor.
// Returns {p, d}: p the ray's hit on the first surface and d its unit direction toward the scene; or null.
export function chiefRayFromSensor(lens, setup, x, y, lambdaNm, n = mediumIndices(lens, lambdaNm)) {
  const origin = [x, y, setup.sensorZ];
  const toPupil = setup.sensorZ - setup.exitPupilZ;
  const q0 = toPupil > 1e-6 ? [-x / toPupil, -y / toPupil] : [0, 0];
  const last = lens.surfaces.length - 1;
  const launch = (q) => traceBackward(lens, n, origin, normalize([q[0], q[1], -1]), last, setup.stop + 1);
  const solved = solveAim((q) => {
    const ray = launch(q);
    return ray ? stopHit(lens, ray, setup.stop) : null;
  }, q0, SOLVER.slopeStep);
  if (!solved || Math.hypot(solved.r[0], solved.r[1]) > SOLVER.acceptMm) return null;
  const ray = launch(solved.q);
  if (!ray) return null;
  const out = traceBackward(lens, n, ray.p, ray.d, setup.stop, 0);
  if (!out || !(out.d[2] < 0)) return null;
  return out;
}

// Traces the chief ray arriving from direction d (toward the scene) forward through every surface at a wavelength.
// The aim is the ray's (x, y) on the plane z = setup.startZ, started through the paraxial entrance pupil center.
// Returns {q, p, d}: q the aim on the start plane, and p, d the ray at the last surface; or null.
export function chiefRayFromDirection(lens, setup, d, lambdaNm, n = mediumIndices(lens, lambdaNm)) {
  const w = [-d[0], -d[1], -d[2]];
  if (!(w[2] > 0)) return null;
  const z0 = setup.startZ;
  const t = (setup.entrancePupilZ - z0) / w[2];
  const q0 = [-t * w[0], -t * w[1]];
  const solved = solveAim((q) => {
    const ray = traceForward(lens, n, [q[0], q[1], z0], w, 0, setup.stop);
    return ray ? stopHit(lens, ray, setup.stop) : null;
  }, q0, SOLVER.offsetStep);
  if (!solved || Math.hypot(solved.r[0], solved.r[1]) > SOLVER.acceptMm) return null;
  const ray = traceForward(lens, n, [solved.q[0], solved.q[1], z0], w, 0, lens.surfaces.length);
  if (!ray || !(ray.d[2] > 0)) return null;
  return { q: solved.q, p: ray.p, d: ray.d };
}

// Traces the chief ray arriving from direction d (toward the scene) forward to the sensor plane at a wavelength.
// Returns the sensor point [x, y] in mm, or null.
export function chiefSensorPointFromDirection(lens, setup, d, lambdaNm, n = mediumIndices(lens, lambdaNm)) {
  const ray = chiefRayFromDirection(lens, setup, d, lambdaNm, n);
  if (!ray) return null;
  const s = (setup.sensorZ - ray.p[2]) / ray.d[2];
  if (s < 0) return null;
  return [ray.p[0] + s * ray.d[0], ray.p[1] + s * ray.d[1]];
}

// STMap value of one lensed pixel for the distort map: the ideal (u, v) its chief ray came from, or null.
export function distortUV(lens, setup, x, y, lambdaNm, n) {
  const d = chiefDirectionFromSensor(lens, setup, x, y, lambdaNm, n);
  if (!d) return null;
  const p = idealSensorPoint(setup, d);
  return p ? sensorToUV(setup, p[0], p[1]) : null;
}

// STMap value of one ideal pixel for the undistort map: the lensed (u, v) showing the same direction, or null.
export function undistortUV(lens, setup, x, y, lambdaNm, n) {
  const p = chiefSensorPointFromDirection(lens, setup, idealDirection(setup, x, y), lambdaNm, n);
  return p ? sensorToUV(setup, p[0], p[1]) : null;
}

// Builds a map over a cols by rows pixel grid covering the sensor.
// `kind` is "distort" or "undistort"; cols and rows default to rig.sensor.
// Returns {width, height, data: Float32Array (u, v, 0 per pixel, row 0 at the top), invalid}.
export function stmap(rig, { kind = 'distort', lambdaNm = STMAP_LAMBDA_NM, cols = rig.sensor.cols, rows = rig.sensor.rows } = {}) {
  if (kind !== 'distort' && kind !== 'undistort') throw new Error(`stmap: unknown kind ${kind}`);
  const lens = rig.lens;
  const setup = stmapSetup(rig);
  const n = mediumIndices(lens, lambdaNm);
  const fn = kind === 'distort' ? distortUV : undistortUV;
  const data = new Float32Array(cols * rows * 3);
  let invalid = 0;
  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      const [x, y] = pixelCenterToSensor(setup, cols, rows, col, row);
      const uv = fn(lens, setup, x, y, lambdaNm, n);
      const o = (row * cols + col) * 3;
      if (uv) {
        data[o] = uv[0];
        data[o + 1] = uv[1];
      } else {
        data[o] = INVALID_UV;
        data[o + 1] = INVALID_UV;
        invalid++;
      }
    }
  }
  return { width: cols, height: rows, data, invalid };
}
