// @ts-check
// Sequential ray trace through a rig lens along the direct path or a two reflection ghost path.
// Frames, units, and signs follow docs/ARCHITECTURE.md: millimeters, +z from scene to sensor, radius positive when the center of curvature is toward +z.
// The functions call the Rust core (engine/lensed-core/src/trace.rs) through the WebAssembly module of core/wasm.js, and kernels/trace.wgsl implements the same mechanism.
// A lens, a surface, and a coating are kept in the module as handles, made once per JavaScript object; an object is treated as immutable once it has been passed here, and a handle is made again when one of the fields compared below changes.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.

import { isAir } from './glass.js';
import { lensEntry, useMedia, encodePath, encodeSequence } from './handles.js';
import { wasm, scratch } from './wasm.js';

const FLAG_GEOMETRY_ONLY = 1;
const FLAG_WALL_TILT = 2;
const FLAG_WALL_FACETS = 4;

// Returns the index of each medium along the axis at a wavelength.
// Entry k is the medium in front of surface k, and entry k + 1 is the medium after it, so entry 0 is object space air.
export function mediumIndices(lens, lambdaNm) {
  return lensEntry(lens).handle.media(lambdaNm);
}

// Returns the surface an encounter with index k visits.
// For k below the surface count it is lens.surfaces[k].
// For k equal to the surface count it is the sensor plane: a surface of type "sensor" at z = lens.sensorPlane.z, flat, whose reflectance at a wavelength is sensorReflectance(lens.sensorPlane, lambda).
// It has no round edge; when lens.sensorPlane.activeArea is set (sensor.activeArea), light that lands outside that rectangle dies there instead of reflecting.
// normalizeRig attaches lens.sensorPlane from sensor.z, sensor.reflectance, and sensor.irCut; a lens without it has no sensor plane encounter.
// Encounter indices past the sensor plane address the walls of lens.walls: index surface count + 1 + n is wall n.
export function encounterSurface(lens, k) {
  const surfaces = lens.surfaces;
  if (k >= 0 && k < surfaces.length) return surfaces[k];
  const n = k - surfaces.length - 1;
  if (n >= 0 && lens.walls && n < lens.walls.length) {
    const w = lens.walls[n];
    return { type: 'wall', radius: w.radiusMm, vertexZ: w.zStartMm, thickness: w.zEndMm - w.zStartMm, semiDiameter: Infinity, wall: w, index: n };
  }
  const plane = lens.sensorPlane;
  if (k !== surfaces.length || !plane) throw new Error(`encounterSurface: no surface ${k}`);
  return { type: 'sensor', radius: 0, vertexZ: plane.z, thickness: 0, semiDiameter: Infinity, reflectance: plane.reflectance, plane };
}

// Returns the reflectance of the IR cut filter of a sensor plane at a wavelength, 0 when plane.irCut is missing or off.
// The dichroic edge is a logistic step: irCut.reflectance / (1 + exp(-(lambda - edgeNm) / widthNm)), half its maximum at edgeNm, rising from 10 to 90 percent of it over 4.39 widthNm.
export function irCutReflectance(plane, lambdaNm) {
  const ir = plane && plane.irCut;
  if (!ir || !ir.enabled) return 0;
  return wasm().trace_ir_cut_reflectance(ir.reflectance, ir.edgeNm, ir.widthNm, lambdaNm);
}

// Returns the reflectance of a sensor plane at a wavelength, the same at every angle.
// Without an IR cut filter it is plane.reflectance, spectrally flat.
// With one, light reflects at the filter with Rir, or passes it, reflects at the sensor with plane.reflectance, and passes it again: Rir + (1 - Rir)^2 * reflectance, the two reflections added incoherently and further bounces between them left out.
export function sensorReflectance(plane, lambdaNm) {
  const ir = plane.irCut;
  const on = !!(ir && ir.enabled);
  return wasm().trace_sensor_reflectance(plane.reflectance, on, on ? ir.reflectance : 0, on ? ir.edgeNm : 0, on ? ir.widthNm : 1, lambdaNm);
}

// Returns the ordered list of encounters [{surface, reflect, forward}] a ray visits.
// `surface` is the surface index, `reflect` is true where the ray reflects, and `forward` is true when the ray arrives traveling toward +z.
// `path` is null for the direct path, {reflectAt: [j, i]} with i < j for a two reflection ghost, or {reflectAt: [j, i, j, i, ...]} for a ghost that bounces between the same two surfaces several times (core/ghosts.js, cavity ghosts).
// j may be the stop for an iris face path (core/ghosts.js, "f-i"): the ray reflects at the front face of the iris blades, over the closed part of the stop plane, and then at surface i in front of it.
// `path` may instead be {wallAt: n} for a wall path ("w-n"): the direct path with a reflection off wall n of lens.walls, an encounter with index surface count + 1 + n after the surface that begins the wall's air gap.
// A wall path of a grooved wall may carry `order`, its groove order m (core/wallsurface.js grooveOrder), which the wall encounter carries as `order` (0 when absent).
// The ghost path passes forward to surface j, reflects, travels back to surface i, reflects, and travels forward to the last surface.
// j may be the surface count, the sensor plane, when the lens has lens.sensorPlane: the ray then passes every surface, reflects at the sensor, travels back to surface i, reflects, and returns to the sensor.
export function encounterSequence(lens, path) {
  const code = lensEntry(lens).handle.sequence(encodePath(path));
  const count = lens.surfaces.length;
  const seq = new Array(code.length / 3);
  for (let i = 0; i < seq.length; i++) {
    const surface = code[3 * i];
    const e = { surface, reflect: (code[3 * i + 1] & 1) !== 0, forward: (code[3 * i + 1] & 2) !== 0 };
    if (surface > count) e.order = code[3 * i + 2];
    seq[i] = e;
  }
  return seq;
}

// Returns [Rs, Rp] of a wall of lens.walls at incidence cosine cosI and a wavelength: the Fresnel reflectances of a smooth dielectric whose normal incidence reflectance is wall.reflectance, times the specular attenuation of a rough surface exp(-(4 pi sigma cosI / lambda)^2) with sigma = wall.roughnessNm.
// The index of the dielectric is n = (1 + sqrt(R0)) / (1 - sqrt(R0)) from R0 = ((n - 1) / (n + 1))^2 (Born and Wolf, Principles of Optics, section 1.5).
// The attenuation is the specular reflectance of a surface with Gaussian height statistics (Davies 1954, Proc. IEE 101, 209; Bennett and Porteus 1961, JOSA 51, 123), so a rough black finish reflects little near normal incidence and more toward grazing incidence.
export function wallReflectanceSP(wall, cosI, lambdaNm) {
  wasm().trace_wall_reflectance_sp(wall.reflectance, wall.roughnessNm, cosI, lambdaNm);
  const s = scratch();
  return [s[0], s[1]];
}

// Returns the ray parameter t at which a ray from inside a coaxial cylinder of radius r meets it, the root where the ray leaves the cylinder, or -1 when it never does (a ray parallel to the axis, or one that lies outside the cylinder and never enters it).
export function intersectWall(r, origin, dir) {
  return wasm().trace_intersect_wall(r, origin[0], origin[1], origin[2], dir[0], dir[1], dir[2]);
}

// Returns the largest radius over the wall radius on the straight leg from point a to point b, over the part of the leg inside the wall's z range, or 0 when the leg does not reach the range.
// The radius is convex along a straight line, so its largest value lies at an end of that part.
// skipA (skipB) leaves out the end at a (b) when that end is a reflection on this wall, where the ratio is 1 up to rounding.
export function wallLegRatio(wall, a, b, skipA = false, skipB = false) {
  return wasm().trace_wall_leg_ratio(wall.radiusMm, wall.zStartMm, wall.zEndMm, a[0], a[1], a[2], b[0], b[1], b[2], !!skipA, !!skipB);
}

// Newton iteration for asphere intersections stops when a Newton step in the ray parameter is at most this many millimeters (for a unit direction).
export const ASPHERE_TOLERANCE_MM = 1e-12;

// Largest number of Newton steps of an asphere or biconic intersection.
export const ASPHERE_MAX_ITERATIONS = 20;

// Largest number of even asphere coefficients, A4 to A22.
export const ASPHERE_MAX_COEFFICIENTS = 10;

// Largest number of odd asphere coefficients, A3 to A21.
export const ASPHERE_MAX_ODD_COEFFICIENTS = 10;

const surfaceEntries = new WeakMap();

// Returns the module's handle of a surface object, made on the first call and again when its type, radius, conic, semi diameter, vertexZ, a2, axis, coefficient lists, or biconic radii change.
function surfaceHandle(s) {
  const e = surfaceEntries.get(s);
  if (e && e.type === s.type && e.radius === s.radius && e.conic === s.conic && e.semiDiameter === s.semiDiameter && e.vertexZ === s.vertexZ && e.a2 === s.a2 && e.axis === s.axis && e.coefficients === s.coefficients && e.oddCoefficients === s.oddCoefficients && e.radiusX === s.radiusX && e.radiusY === s.radiusY && e.glass === s.glass) return e.handle;
  if (e) e.handle.free();
  const { SurfaceHandle } = wasm();
  // The parts of an encounterSurface result that are not a surface's own (the sensor plane, the wall) do not cross.
  const { plane, wall, ...own } = s;
  const handle = new SurfaceHandle(JSON.stringify(own));
  surfaceEntries.set(s, { handle, type: s.type, radius: s.radius, conic: s.conic, semiDiameter: s.semiDiameter, vertexZ: s.vertexZ, a2: s.a2, axis: s.axis, coefficients: s.coefficients, oddCoefficients: s.oddCoefficients, radiusX: s.radiusX, radiusY: s.radiusY, glass: s.glass });
  return handle;
}

// Returns the scale of the squared height rho = x^2 + y^2 in which an asphere's polynomial is evaluated: 1 / semiDiameter^2, or 1 without a semi diameter above 0.
// With t = rho * scale in [0, 1] over the aperture, the scaled coefficients of asphereTerms stay within float32 range in kernels/trace.wgsl.
export function asphereRhoScale(surface) {
  return surfaceHandle(surface).rho_scale();
}

// Returns the even asphere coefficients in the scaled height, b[j] = coefficients[j] / scale^(j + 2), as a Float64Array of ASPHERE_MAX_COEFFICIENTS.
export function asphereTerms(surface) {
  return surfaceHandle(surface).terms();
}

// Returns the odd asphere coefficients in the scaled height, b[j] = oddCoefficients[j] / scale^(j + 1.5), as a Float64Array of ASPHERE_MAX_ODD_COEFFICIENTS.
export function asphereOddTerms(surface) {
  return surfaceHandle(surface).odd_terms();
}

// Returns the A2 coefficient in the scaled height, a2 / scale.
export function asphereA2Term(surface) {
  return surfaceHandle(surface).a2_term();
}

// Returns {sag, slope} of an asphere at squared height rho: the sag z - vertexZ = c rho / (1 + sqrt(1 - (1 + k) c^2 rho)) + A2 rho + sum of A(2j + 4) rho^(j + 2) + sum of A(2j + 3) rho^(j + 1.5), and its derivative in rho.
// Returns null where the conic has no surface, (1 + k) c^2 rho >= 1.
export function asphereSag(surface, rho) {
  if (!surfaceHandle(surface).asphere_sag(rho)) return null;
  const s = scratch();
  return { sag: s[0], slope: s[1] };
}

// Returns {sag, gx, gy} of a biconic at (x, y) in the lens frame: the sag (cx u^2 + cy v^2) / (1 + sqrt(1 - (1 + kx) cx^2 u^2 - (1 + ky) cy^2 v^2)) with u, v in the surface's frame, and its gradient in x and y.
// Returns null where the square root has no real value.
export function biconicSag(surface, x, y) {
  if (!surfaceHandle(surface).biconic_sag(x, y)) return null;
  const s = scratch();
  return { sag: s[0], gx: s[1], gy: s[2] };
}

// Returns the z of a surface at (x, y) in the lens frame, NaN where the surface has no point there.
export function surfaceSagZ(surface, x, y) {
  return surfaceHandle(surface).sag_z(x, y);
}

// Returns the ray parameter t >= 0 at which a ray meets a surface, or -1 when it misses.
// A sphere and a cylinder are met at the root nearer the vertex plane; an asphere and a biconic by Newton iteration from the vertex plane; every other type is the plane z = vertexZ.
// A hit up to 1e-9 mm behind the origin counts as a hit at 0, which absorbs rounding when the origin lies on the previous surface.
// `forward` is not used.
export function intersectSurface(surface, origin, dir, forward) {
  void forward;
  return surfaceHandle(surface).intersect(origin[0], origin[1], origin[2], dir[0], dir[1], dir[2]);
}

// Returns the unit normal of a surface at a point on it, pointing toward -z for a surface whose center of curvature lies toward +z.
export function surfaceNormal(surface, point) {
  surfaceHandle(surface).normal(point[0], point[1], point[2]);
  const s = scratch();
  return [s[0], s[1], s[2]];
}

// Refracts a unit direction at a unit normal from index n1 into index n2 (Snell's law in vector form), or returns null on total internal reflection.
// The normal may point either way; the result is not normalized again.
export function refract(dir, normal, n1, n2) {
  if (!wasm().trace_refract(dir[0], dir[1], dir[2], normal[0], normal[1], normal[2], n1, n2)) return null;
  const s = scratch();
  return [s[0], s[1], s[2]];
}

// Reflects a direction about a unit normal: d - 2 (d . n) n.
export function reflect(dir, normal) {
  wasm().trace_reflect(dir[0], dir[1], dir[2], normal[0], normal[1], normal[2]);
  const s = scratch();
  return [s[0], s[1], s[2]];
}

const coatingEntries = new WeakMap();

// A number that changes when a coating's own values change: its type, index, wavelength, the thickness, index, and material of each layer, and the wavelengths and reflectances of a table.
function coatingStamp(c) {
  let stamp = `${c.type}|${c.n}|${c.lambda}|${c.name}`;
  if (Array.isArray(c.layers)) for (const l of c.layers) stamp += `|${l && l.material}|${l && l.n}|${l && l.thicknessNm}`;
  if (Array.isArray(c.wavelengthsNm)) stamp += `|${c.wavelengthsNm.join(',')}`;
  if (Array.isArray(c.reflectance)) stamp += `|${c.reflectance.join(',')}`;
  return stamp;
}

// Returns the module's handle of a coating object, or null for no coating; the handle is made again when the coating's values change.
function coatingHandle(coating) {
  if (!coating || typeof coating !== 'object') return null;
  const stamp = coatingStamp(coating);
  const e = coatingEntries.get(coating);
  if (e && e.stamp === stamp) return e.handle;
  if (e) e.handle.free();
  const { CoatingHandle } = wasm();
  const handle = new CoatingHandle(JSON.stringify(coating));
  coatingEntries.set(coating, { handle, stamp });
  return handle;
}

// Returns [Rs, Rp] of a {type: "stack"} coating between media n1 and n2 by the characteristic matrix method (Macleod, Thin-Film Optical Filters, chapter 2; Born and Wolf, Principles of Optics, section 1.6).
// ci and ct are the cosines of the angles of incidence and refraction, and sin2I is sin^2 of the angle of incidence.
// Layers are listed from the outer medium to the substrate; fromOuter false is light arriving from the substrate side, which meets them in the reverse order.
// Every layer is lossless, and a layer beyond its critical angle is evanescent.
export function stackReflectanceSP(n1, n2, ci, ct, sin2I, coating, lambdaNm, fromOuter = true) {
  coatingHandle(coating.type === 'stack' ? coating : { type: 'stack', layers: coating.layers }).stack_sp(n1, n2, ci, ct, sin2I, lambdaNm, !!fromOuter);
  const s = scratch();
  return [s[0], s[1]];
}

// Returns [Rs, Rp], the Fresnel reflectances of the s and p polarizations at an interface from index n1 into n2 at incidence cosine cosI.
// `coatingIn` is the surface's coating: none, {type: "quarterwave", n, lambda} (one layer of optical thickness lambda / 4, Hullin et al. 2011, section 4.2), {type: "stack", layers}, {type: "preset", name}, which stands for its stack, or {type: "table", wavelengthsNm, reflectance}, traced as its equivalent layer (tableLayer in core/coatings.js).
// Both are 1 beyond the critical angle.
// fromOuter says whether the light arrives from the coating's outer side (arrivesFromOuter).
export function fresnelSP(n1, n2, cosI, coatingIn, lambdaNm, fromOuter = true) {
  const handle = coatingHandle(coatingIn);
  if (handle) handle.fresnel_sp(n1, n2, cosI, lambdaNm, !!fromOuter);
  else wasm().trace_fresnel_sp_bare(n1, n2, cosI, lambdaNm, !!fromOuter);
  const s = scratch();
  return [s[0], s[1]];
}

// Returns {R, T} for unpolarized light, R the mean of fresnelSP and T = 1 - R.
export function fresnel(n1, n2, cosI, coatingIn, lambdaNm, fromOuter = true) {
  const [rs, rp] = fresnelSP(n1, n2, cosI, coatingIn, lambdaNm, fromOuter);
  const R = 0.5 * (rs + rp);
  return { R, T: 1 - R };
}

// Returns whether a ray arrives at a surface from the coating's outer side, the side away from the glass: a forward ray at a surface with air after it arrives from inside, and so on.
export function arrivesFromOuter(surface, forward) {
  return forward === !isAir(surface.glass);
}

// Traces one ray through the lens along a path and returns {alive, pos, dir, throughput, stopUV, stopThroughput, rim, rimThroughput}.
// `origin` is in the lens frame, in front of the first surface, and `dir` points toward +z; it is normalized in the trace.
// `path` is null for the direct path, {reflectAt: [j, i]} for a ghost, where j may be the sensor plane (encounterSurface), or {wallAt: n} for a wall path.
// `pos` and `dir` are the ray at its last surface hit, or where it died; the caller propagates it to the sensor plane (see propagateToZ).
// `throughput` is the mean over the s and p polarizations of the product of Fresnel T at each transmission and R at each reflection, and is 0 when the ray is vignetted, misses a surface, or is totally internally reflected.
// Unpolarized light is an equal mix of s and p, and each polarization keeps its own product along the path, so the two products are averaged at the end.
// s and p are taken in each encounter's own plane of incidence; the rotation of that plane between non-coplanar encounters, which mixes the two, is left out.
// Every surface clips the ray at its semi diameter, the stop included, on every pass.
// A reflection at the stop is the iris front face (lens.irisFace): the hit must lie outside the iris edge (core/iris.js irisEdgeRadius at the rig's iris scale) and within the barrel radius, and the ray reflects as off a flat mirror with the face reflectance at every angle and wavelength.
// `stopUV` is the hit on the stop plane divided by the stop semi diameter at the ray's first stop crossing that passes through the stop, or null if the ray died before reaching it; a reflection at the face does not set it.
// The stop does not refract when the media on both sides match; otherwise it refracts as a flat interface with Fresnel transmission.
// The sensor plane reflects with throughput factor sensorReflectance(lens.sensorPlane, lambdaNm) at every angle; it clips the ray only outside lens.sensorPlane.activeArea, when that is set.
// A wall of lens.walls (encounterSurface) is a coaxial cylinder met from inside: the ray dies when it meets the cylinder outside the wall's z range, and otherwise reflects about the inward radial normal with wallReflectanceSP.
// Walls also block: on every path a ray dies when a leg between two encounters, or the leg from its last hit to the sensor plane, reaches beyond a wall's radius within its z range (wallLegRatio).
// The lens hood (lens.hoodAperture) cuts a ray outside its front opening before the first surface.
// `options` may carry `media` (mediumIndices of the lens at lambdaNm) and `sequence` (encounterSequence of the path), so a caller tracing many rays computes them once; both are treated as immutable.
// With options.geometryOnly the Fresnel factors are skipped and throughput is 1 for a ray that reaches its last surface; position, direction, alive, and stopUV are unchanged.
// options.wallTilt tilts the normal of a wall the path reflects at by a slope pair in radians, along the axis and around the circumference, and options.wallFacets by the wall's waviness at each hit (core/wallsurface.js).
// A ray that dies because its hit lies outside a surface's semi diameter also returns `rim`, the index of that encounter in the sequence, and `rimThroughput`, the throughput of the light arriving there (1 with geometryOnly); any other death, and a ray that lives, returns rim -1 and rimThroughput 0 (core/cutoff.js, the rim loss ledger).
// `stopThroughput` is the throughput of the light arriving at the first stop crossing, 0 when the ray died before it.
export function traceRay(lens, origin, dir, lambdaNm, path = null, options = null) {
  const e = lensEntry(lens);
  const sequence = options && options.sequence;
  if (sequence) {
    if (e.sequence !== sequence || e.sequenceLength !== sequence.length) {
      e.handle.set_sequence(sequence instanceof Int32Array ? sequence : encodeSequence(sequence));
      e.sequence = sequence;
      e.sequenceLength = sequence.length;
      e.path = undefined;
    }
  } else {
    const at = path ? path.reflectAt : undefined;
    if (e.sequence || e.path !== path || e.pathAt !== at || (at && (e.pathLength !== at.length || e.pathJ !== at[0] || e.pathI !== at[1])) || (path && (e.pathWall !== path.wallAt || e.pathOrder !== path.order))) {
      e.sequence = null;
      e.path = undefined;
      e.handle.set_path(encodePath(path));
      e.path = path;
      e.pathAt = at;
      e.pathLength = at ? at.length : 0;
      e.pathJ = at ? at[0] : undefined;
      e.pathI = at ? at[1] : undefined;
      e.pathWall = path ? path.wallAt : undefined;
      e.pathOrder = path ? path.order : undefined;
    }
  }
  useMedia(e, options && options.media);
  let flags = 0;
  let tilt = null;
  if (options) {
    if (options.geometryOnly) flags |= FLAG_GEOMETRY_ONLY;
    if (options.wallFacets) flags |= FLAG_WALL_FACETS;
    else if (options.wallTilt) {
      tilt = options.wallTilt;
      flags |= FLAG_WALL_TILT;
    }
  }
  e.handle.trace_one(origin[0], origin[1], origin[2], dir[0], dir[1], dir[2], lambdaNm, flags, tilt ? tilt[0] : 0, tilt ? tilt[1] : 0);
  const s = scratch();
  const u = s[8];
  return {
    alive: s[0] === 1,
    pos: [s[1], s[2], s[3]],
    dir: [s[4], s[5], s[6]],
    throughput: s[7],
    stopUV: u === u ? [u, s[9]] : null,
    stopThroughput: s[10],
    rim: s[11],
    rimThroughput: s[12],
  };
}

// Returns the point where a ray from `pos` along `dir` crosses the plane z = `z`, or null if it never does.
export function propagateToZ(pos, dir, z) {
  if (!wasm().trace_propagate_to_z(pos[0], pos[1], pos[2], dir[0], dir[1], dir[2], z)) return null;
  const s = scratch();
  return [s[0], s[1], s[2]];
}
