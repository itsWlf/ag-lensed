// @ts-check
// Ghost path enumeration.
// enumerateGhosts, ghostPath, and ghostIrisBlur call the Rust core (engine/lensed-core/src/ghosts.rs) through the WebAssembly module of core/wasm.js; the id helpers, remapGhostOverrides, ghostGroups, cullFade, and lodGridSize are computed here.
// The constants are written out here, since a module's exports are read before the WebAssembly module is loaded; tests/shims.test.js compares them with the Rust core's.
// Pure module, no DOM, no fetch.

import { ghostId } from './rig.js';
import { lensEntry, encodePath } from './handles.js';
import { wasm } from './wasm.js';

// Prefix of a sensor reflection ghost id: "s-i" reflects at the sensor plane and then at surface i.
export const SENSOR_GHOST_PREFIX = 's';

// Prefix of an iris face ghost id: "f-i" reflects at the front face of the iris blades and then at surface i in front of the stop.
export const FACE_GHOST_PREFIX = 'f';

// Prefix of a wall ghost id: "w-n" is the direct path with one specular reflection off wall n of lens.walls.
export const WALL_GHOST_PREFIX = 'w';

// Returns the id of the path that reflects once off wall n: "w-n", or "w-n:+m" and "w-n:-m" for groove order m other than 0 of a grooved wall (core/wallsurface.js grooveOrder).
export function wallGhostId(n, order = 0) {
  return order ? `${WALL_GHOST_PREFIX}-${n}:${order > 0 ? '+' : ''}${order}` : `${WALL_GHOST_PREFIX}-${n}`;
}

// True for the id of a wall path, "w-n" or "w-n:+m" and "w-n:-m": the paths the barrel layer holds.
export function isWallGhostId(id) {
  return typeof id === 'string' && id.startsWith(`${WALL_GHOST_PREFIX}-`);
}

// Returns the path of an enumerated ghost {id, reflectAt} or {id, wallAt}: {reflectAt} or {wallAt}, as encounterSequence in core/trace.js takes it.
export function ghostPathOf(g) {
  if (g.wallAt === undefined) return { reflectAt: g.reflectAt };
  return g.order ? { wallAt: g.wallAt, order: g.order } : { wallAt: g.wallAt };
}

// Separator of a cavity ghost id: "i-jxn" bounces n times between surfaces i and j, 2 n reflections in all.
export const CAVITY_MARK = 'x';

// True when a surface has optical power in one section only or different power in the two: a cylinder, or a biconic with different radii.
export function isAnamorphicSurface(s) {
  if (!s) return false;
  if (s.type === 'cylinder') return true;
  return s.type === 'biconic' && s.radiusX !== s.radiusY;
}

// Returns every two reflection ghost as {id, reflectAt: [j, i]} over refractive surfaces, excluding the stop.
// Lens ghosts come first: ids "i-j" with i < j, ordered by i ascending, then j ascending; for N refractive surfaces there are N (N - 1) / 2.
// Sensor reflection ghosts follow when the lens has a sensor plane (lens.sensorPlane, attached by normalizeRig): ids "s-i" with reflectAt [surface count, i], ordered by i ascending; there are N.
// Ids use surface indices in the lens, so the stop keeps its place in the numbering.
// maxReflections (ghosts.maxReflections) above 2 adds cavity ghosts after them: for every pair i < j of anamorphic surfaces (isAnamorphicSurface), the path that bounces between them n times for n = 2 up to maxReflections / 2, with id "i-jxn" and reflectAt [j, i] repeated n times.
// Light trapped between two facing cylindrical surfaces is the reported source of the long anamorphic streak (US 11,237,400); it is focused in one section only, so these ghosts come out as lines.
export function enumerateGhosts(lens, maxReflections = 2) {
  const list = JSON.parse(lensEntry(lens).handle.enumerate_ghosts(maxReflections));
  // A ghost carries its id first, as callers list its keys.
  return list.map(({ id, ...path }) => ({ id, ...path }));
}

// Parses a ghost id into a path {reflectAt: [j, i]}.
// "i-j" is a lens ghost; "s-i" is a sensor reflection ghost and needs `lens` for the sensor plane index, its surface count; "f-i" is an iris face ghost and needs `lens` for the stop index.
export function ghostPath(id, lens = null) {
  return JSON.parse(lens ? lensEntry(lens).handle.ghost_path(String(id)) : wasm().ghosts_path(String(id)));
}

// Carries ghost overrides (ghosts.overrides, keyed by ghost id) across an edit of the lens's surface or wall list.
// `surface(k)` gives the new index of surface k and `wall(n)` the new index of wall n, or null when it was removed; an id whose indices move is rewritten (a lens ghost keeps the smaller index first), and an id that names a removed surface or wall is dropped.
// With `ghosts` (the ids enumerateGhosts gives for the edited lens), an id that is not among them is dropped too, so the overrides the edit leaves name only ghosts that exist.
export function remapGhostOverrides(overrides, { surface = (k) => k, wall = (n) => n, ghosts = null } = {}) {
  const out = {};
  const exists = ghosts ? new Set(ghosts) : null;
  for (const [id, value] of Object.entries(overrides || {})) {
    let next = null;
    const w = /^w-(\d+)((?::[+-]\d+)?)$/.exec(id);
    const single = /^([sf])-(\d+)$/.exec(id);
    const pair = /^(\d+)-(\d+)((?:x\d+)?)$/.exec(id);
    if (w) {
      const n = wall(Number(w[1]));
      next = n === null ? null : `${wallGhostId(n)}${w[2]}`;
    } else if (single) {
      const k = surface(Number(single[2]));
      next = k === null ? null : `${single[1]}-${k}`;
    } else if (pair) {
      const i = surface(Number(pair[1]));
      const j = surface(Number(pair[2]));
      next = i === null || j === null ? null : `${ghostId(i, j)}${pair[3]}`;
    }
    if (next === null || (exists && !exists.has(next))) continue;
    out[next] = value;
  }
  return out;
}

// Groups ghost ids for the ghost lists of the UI: lens ghosts "i-j" and "i-jxn" by their front surface i, in surface order, then sensor ghosts "s-i", iris face ghosts "f-i", and wall paths "w-n", each in one group.
// Returns [{key, surface, label, ids}], where surface is i for a lens group and null for the other groups; `lens` adds the surface type to each label.
export function ghostGroups(ids, lens = null) {
  const bySurface = new Map();
  const sensor = [];
  const face = [];
  const walls = [];
  for (const id of ids) {
    if (id.startsWith(`${SENSOR_GHOST_PREFIX}-`)) {
      sensor.push(id);
      continue;
    }
    if (id.startsWith(`${FACE_GHOST_PREFIX}-`)) {
      face.push(id);
      continue;
    }
    if (id.startsWith(`${WALL_GHOST_PREFIX}-`)) {
      walls.push(id);
      continue;
    }
    const i = Number(id.split('-')[0]);
    if (!bySurface.has(i)) bySurface.set(i, []);
    bySurface.get(i).push(id);
  }
  const out = [...bySurface.keys()].sort((a, b) => a - b).map((i) => {
    const type = lens?.surfaces[i]?.type;
    return { key: `surface-${i}`, surface: i, label: type ? `surface ${i} (${type})` : `surface ${i}`, ids: bySurface.get(i) };
  });
  if (sensor.length) out.push({ key: 'sensor', surface: null, label: 'sensor reflections', ids: sensor });
  if (face.length) out.push({ key: 'iris-face', surface: null, label: 'iris face reflections', ids: face });
  if (walls.length) out.push({ key: 'walls', surface: null, label: 'wall reflections', ids: walls });
  return out;
}

// Returns the edge blur of a ghost's iris image in stop UV units, the Fresnel scale of the stop's image edge on the sensor over that image's radius there.
// The iris mask is applied at the path's first stop crossing, so the stop is imaged through every encounter after it: a paraxial trace of two rays from the stop plane (through its center, and parallel to the axis at unit height) along the rest of the path, with a reflection as a refraction into the negated index (Smith, Modern Optical Engineering, chapter 3; mirror systems in Kingslake, Lens Design Fundamentals, chapter 5) and the sensor plane as a flat mirror, gives the image distance z and the ray heights at the sensor.
// The geometric edge of an aperture at distance L from a screen spreads over about sqrt(lambda L) (Fresnel diffraction of a straight edge, Born and Wolf, Principles of Optics, section 8.7), so the blur is sqrt(lambda L) over the stop's radius at the sensor, |m| times its semi diameter.
// 0 for the direct path, a wall path, and a lens without a sensor plane; capped at 1, a mask blurred over its whole extent, where the stop's image is near the sensor.
export function ghostIrisBlur(lens, path, lambdaNm) {
  // A wall path is the direct path with one bounce off a wall, drawn sharp as the direct path is.
  if (!path || !lens.sensorPlane || path.wallAt !== undefined) return 0;
  return lensEntry(lens).handle.ghost_iris_blur(encodePath(path), lambdaNm);
}

// The weight of a ghost pair's meshes on its own grid at `rendered` peak energy (build_meshes in engine/lensed-pack/src/meshes.rs): 0 below ghosts.minEnergy, 1 at ghosts.cullFadeStops above it or more, and linear in stops between; 1 at or above the threshold when fadeStops is 0.
// The pair's meshes on the coarse grid of ghosts.culledGridSize take the rest, so a ghost crossing the threshold between frames fades between the two grids instead of switching.
export function cullFade(rendered, minEnergy, fadeStops) {
  // Computed here as cull_fade of the Rust core computes it: the renderer calls it for every emitter and ghost pair of a frame, and tests/shims.test.js compares the two.
  if (!(rendered >= minEnergy)) return 0;
  if (!(fadeStops > 0)) return 1;
  return Math.min(1, Math.max(0, Math.log2(rendered / minEnergy) / fadeStops));
}

// The grid size a drawn (emitter, ghost) pair is traced at, from its extent on the sensor in ghost layer pixels (ghosts.cellPixels): the smallest of gridSize, and its cells per side halved (rounded up) again and again, whose cells still span no more than cellPixels across the extent; gridSize when cellPixels is 0.
// A pair's grid is a stage of this ladder so that the meshes of one path group into few spans of equal grid size (build_meshes in engine/lensed-pack/src/meshes.rs).
export function lodGridSize(gridSize, extentPixels, cellPixels) {
  // Computed here as lod_grid_size of the Rust core computes it: the renderer calls it for every drawn pair of a frame, and tests/shims.test.js compares the two.
  if (!(cellPixels > 0) || !(extentPixels >= 0)) return gridSize;
  // Cells across the extent the allowance asks for, at least one.
  const needed = Math.max(1, Math.ceil(extentPixels / cellPixels));
  let cells = gridSize - 1;
  while (cells > 1 && Math.ceil(cells / 2) >= needed) cells = Math.ceil(cells / 2);
  return cells + 1;
}
