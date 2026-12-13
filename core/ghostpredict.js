// CPU prediction of ghost footprints for one distant point source.
// Pure module, no DOM, no fetch.
// Each ghost path is traced with a square grid of parallel rays over the iris opening, as the GPU ghost grid does (kernels/ghost_grid.wgsl), and summarized by where its rays land on the sensor.
// A ray passes when traceRay keeps it (semi diameters clip on every pass) and its first stop crossing lies inside the iris (irisEdgeRadius in core/starburst.js), matching the renderer's iris mask.

import { normalizeRig, AUTO_FOCUS_LAMBDA_NM } from './rig.js';
import { traceRay, propagateToZ, mediumIndices, encounterSequence } from './trace.js';
import { paraxialTrace } from './sensor.js';
import { enumerateGhosts, ghostPath } from './ghosts.js';
import { stmapSetup, chiefRayFromDirection } from './stmap.js';
import { irisEdgeRadius } from './starburst.js';
import { spectrumToRGB, luminance } from './color.js';

// Default grid size per side for the geometry pass.
export const PREDICT_GRID = 48;

// Default grid size per side for the per wavelength energy pass.
export const PREDICT_ENERGY_GRID = 16;

// Default wavelengths of the energy pass, nm.
export const PREDICT_LAMBDAS_NM = [450, 500, 550, 600, 650];

// Level of the radial irradiance profile that sets a ghost's level radius, as a fraction of the profile's maximum.
export const PREDICT_LEVEL = 0.5;

// Radial profile bins per hull radius when measuring the level radius.
export const PREDICT_PROFILE_BINS = 24;

// Radius of the ring of source samples as a fraction of the source's angular radius: the mean radius of the annulus outside the center sample's equal area disc (radius 1 / sqrt(7)).
export const SOURCE_RING = 0.7;

// Growth of the grid box of the source center sample for the ring samples, per side, as a fraction of its width.
export const SOURCE_BOX_MARGIN = 0.15;

// Cells per side of the lattice a grid box is snapped to, over twice the search half width.
export const BOX_LATTICE = 512;

// Most iterations of the grid box toward its fixed point.
export const BOX_PASSES = 6;

// Growth per side, as a fraction of its width, of a grid box hint (options.boxHints) before it is traced.
export const HINT_GROWTH = 0.15;

// Default grid size per side of the coarse search over the whole front aperture.
export const PREDICT_COARSE_GRID = 64;

// Iris radius in stop UV units: the wide open f-number over iris.fNumber, at most 1, as in host/web/gpu/renderer.js.
export function irisScale(rig, para = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM)) {
  // An iris mechanism's scale for the rig's f-number, written by normalization (lens.irisScale), takes the place of the rule.
  if (rig.lens.irisScale > 0) return Math.min(1, rig.lens.irisScale);
  // A lens that focuses by its groups keeps the wide open f-number of its prescription without travel (lens.focus.openFNumber).
  const held = rig.lens.focus && rig.lens.focus.openFNumber;
  const openF = held > 0 ? held : Math.abs(para.efl) / (2 * para.entrancePupilRadius);
  return Math.min(1, openF / rig.iris.fNumber);
}

// Area of a convex hull of 2D points (Andrew 1979 monotone chain), mm^2.
export function hullArea(points) {
  if (points.length < 3) return 0;
  const p = points.slice().sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const crossZ = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lower = [];
  for (const q of p) {
    while (lower.length >= 2 && crossZ(lower[lower.length - 2], lower[lower.length - 1], q) <= 0) lower.pop();
    lower.push(q);
  }
  const upper = [];
  for (let k = p.length - 1; k >= 0; k--) {
    const q = p[k];
    while (upper.length >= 2 && crossZ(upper[upper.length - 2], upper[upper.length - 1], q) <= 0) upper.pop();
    upper.push(q);
  }
  const hull = lower.slice(0, -1).concat(upper.slice(0, -1));
  let a = 0;
  for (let k = 0; k < hull.length; k++) {
    const u = hull[k];
    const v = hull[(k + 1) % hull.length];
    a += u[0] * v[1] - v[0] * u[1];
  }
  return Math.abs(a) / 2;
}

// Builds a ray grid on the plane z = startZ: start points chief + a er + b et for a in [a0, a1], b in [b0, b1], with er the radial unit vector and et across it.
// Grid cells are aligned with the meridional plane, so a range symmetric in b gives a sample set symmetric about it.
function rayGrid(frame, box, size) {
  const starts = [];
  const da = (box.a1 - box.a0) / size;
  const db = (box.b1 - box.b0) / size;
  const { chief, er, et, startZ } = frame;
  for (let i = 0; i < size; i++) {
    for (let j = 0; j < size; j++) {
      const a = box.a0 + (i + 0.5) * da;
      const b = box.b0 + (j + 0.5) * db;
      starts.push({
        origin: [chief[0] + a * er[0] + b * et[0], chief[1] + a * er[1] + b * et[1], startZ],
        a, b, edgeA0: i === 0, edgeA1: i === size - 1, edgeB: j === 0 || j === size - 1,
      });
    }
  }
  return { starts, cellArea: da * db, da, db };
}

// Finds the box of the entrance region whose rays pass along a path, and returns {box, grid, hits} at the final grid, or null when no ray passes.
// With `hint`, a box returned by an earlier call for a nearby lens, that box is traced as it is and kept when rays pass and none passes at its edge.
// Otherwise a coarse search over the whole front aperture gives the passing extent, and the box is iterated to a fixed point: the passing extent of the final grid plus one of its cells, snapped outward to a lattice of 2 maxHalf / BOX_LATTICE, grown by one lattice cell on any side where a ray passes at the edge; the fixed point is then grown by HINT_GROWTH per side.
// The tangential range is symmetric about the meridional plane, so the samples are too.
// Without hints the result depends only on the lens; with hints it depends on the box history at the level of the grid sampling.
function placeGrid(r, frame, w, lambdaNm, path, scale, size, coarseSize, maxHalf, hint = null) {
  const lattice = (2 * maxHalf) / BOX_LATTICE;
  const trace = (box, n) => {
    const grid = rayGrid(frame, box, n);
    return { grid, hits: traceGrid(r, grid, w, lambdaNm, path, scale, { geometryOnly: true }) };
  };
  const edgeOf = (box, hits) => ({
    a0: hits.some((h) => h.edgeA0) && box.a0 > -maxHalf,
    a1: hits.some((h) => h.edgeA1) && box.a1 < maxHalf,
    b: hits.some((h) => h.edgeB) && box.b1 < maxHalf,
  });
  const extentOf = (hits, grid) => {
    let a0 = Infinity;
    let a1 = -Infinity;
    let b = 0;
    for (const h of hits) {
      a0 = Math.min(a0, h.a);
      a1 = Math.max(a1, h.a);
      b = Math.max(b, Math.abs(h.b));
    }
    return { a0: a0 - grid.da, a1: a1 + grid.da, b: b + grid.db };
  };
  const snap = (e) => {
    const b = Math.min(maxHalf, Math.ceil(e.b / lattice) * lattice);
    return { a0: Math.max(-maxHalf, Math.floor(e.a0 / lattice) * lattice), a1: Math.min(maxHalf, Math.ceil(e.a1 / lattice) * lattice), b0: -b, b1: b };
  };

  // A hint is used as it is while no ray passes at its edge, so nearby lenses (the finite difference steps of a solve) sample the same entrance plane points and their results change smoothly.
  if (hint) {
    const t = trace(hint, size);
    const e = edgeOf(hint, t.hits);
    if (t.hits.length >= 3 && !e.a0 && !e.a1 && !e.b) return { box: hint, grid: t.grid, hits: t.hits };
  }
  let ext = null;
  if (!ext) {
    const t = trace({ a0: -maxHalf, a1: maxHalf, b0: -maxHalf, b1: maxHalf }, coarseSize);
    if (t.hits.length === 0) return null;
    ext = extentOf(t.hits, t.grid);
  }
  let fixed = null;
  for (let pass = 0; pass < BOX_PASSES; pass++) {
    const box = snap(ext);
    if (fixed && box.a0 === fixed.box.a0 && box.a1 === fixed.box.a1 && box.b1 === fixed.box.b1) break;
    const t = trace(box, size);
    if (t.hits.length === 0) break;
    fixed = { box, grid: t.grid, hits: t.hits };
    const e = edgeOf(box, t.hits);
    ext = extentOf(t.hits, t.grid);
    if (e.a0) ext.a0 = box.a0 - lattice;
    if (e.a1) ext.a1 = box.a1 + lattice;
    if (e.b) ext.b = box.b1 + lattice;
  }
  if (!fixed) return null;
  // The returned box is the fixed point grown by HINT_GROWTH per side, so it stays valid as a hint while the passing region drifts.
  const f = fixed.box;
  const ga = HINT_GROWTH * (f.a1 - f.a0);
  const gb = HINT_GROWTH * (f.b1 - f.b0);
  const grown = { a0: Math.max(-maxHalf, f.a0 - ga), a1: Math.min(maxHalf, f.a1 + ga), b0: Math.max(-maxHalf, f.b0 - gb), b1: Math.min(maxHalf, f.b1 + gb) };
  const t = trace(grown, size);
  return t.hits.length >= 3 ? { box: grown, grid: t.grid, hits: t.hits } : fixed;
}

// Traces one ray grid along one path at one wavelength and returns the passing hits on the sensor plane: [{x, y, weight, edge}].
function traceGrid(r, grid, w, lambdaNm, path, scale, opts) {
  const lens = r.lens;
  const media = mediumIndices(lens, lambdaNm);
  const sequence = encounterSequence(lens, path);
  const out = [];
  for (const s of grid.starts) {
    const ray = traceRay(lens, s.origin, w, lambdaNm, path, { media, sequence, geometryOnly: opts.geometryOnly });
    if (!ray.alive || !ray.stopUV) continue;
    const [u, v] = ray.stopUV;
    if (Math.hypot(u, v) > irisEdgeRadius(r.iris, scale, Math.atan2(v, u))) continue;
    const hit = propagateToZ(ray.pos, ray.dir, r.sensor.z);
    if (!hit) continue;
    out.push({ x: hit[0], y: hit[1], weight: ray.throughput, a: s.a, b: s.b, edgeA0: s.edgeA0, edgeA1: s.edgeA1, edgeB: s.edgeB });
  }
  return out;
}

// Radius at which the radial irradiance profile about `center`, after its maximum, first falls below `level` times that maximum, mm.
// Each hit carries its share of the flux (weight); the profile is the flux in each annulus over the annulus area, smoothed with a three bin box.
// A first pass bins to twice the hull radius in hull radius / PREDICT_PROFILE_BINS steps; a second pass bins to three times that first estimate in steps of a quarter of PREDICT_PROFILE_BINS per estimate, so a small bright core is resolved however far a faint skirt reaches.
// Returns null when the profile never falls below the level.
export function levelRadius(hits, center, hullRadius, level = PREDICT_LEVEL) {
  if (!(hullRadius > 0)) return null;
  const crossing = (step, n) => {
    const flux = new Float64Array(n);
    for (const h of hits) {
      const k = Math.floor(Math.hypot(h.x - center[0], h.y - center[1]) / step);
      if (k < n) flux[k] += h.weight;
    }
    const prof = Array.from(flux, (f, k) => f / (Math.PI * step * step * (2 * k + 1)));
    const sm = prof.map((v, k) => (prof[Math.max(0, k - 1)] + v + prof[Math.min(n - 1, k + 1)]) / 3);
    let iMax = 0;
    for (let k = 1; k <= Math.floor(n * 0.6); k++) if (sm[k] > sm[iMax]) iMax = k;
    const top = sm[iMax];
    if (!(top > 0)) return null;
    for (let k = iMax + 1; k < n; k++) {
      if (sm[k] < level * top) {
        const a = sm[k - 1];
        const frac = a !== sm[k] ? (a - level * top) / (a - sm[k]) : 0.5;
        return (k - 1 + frac + 0.5) * step;
      }
    }
    return null;
  };
  const first = crossing(hullRadius / PREDICT_PROFILE_BINS, 2 * PREDICT_PROFILE_BINS + 1);
  if (!first) return null;
  const fine = first / (PREDICT_PROFILE_BINS / 4);
  return crossing(fine, Math.ceil((3 * first) / fine) + 1) ?? first;
}

// Weighted centroid, second moments, and ellipse semi axes of hits; axes of a uniform ellipse are 2 sqrt(eigenvalue).
function footprint(hits) {
  let sw = 0;
  let sx = 0;
  let sy = 0;
  for (const h of hits) {
    sw += h.weight;
    sx += h.weight * h.x;
    sy += h.weight * h.y;
  }
  if (!(sw > 0)) return null;
  const cx = sx / sw;
  const cy = sy / sw;
  // Shape moments are unweighted: the footprint outline, not its brightness profile.
  let mxx = 0;
  let myy = 0;
  let mxy = 0;
  for (const h of hits) {
    const dx = h.x - cx;
    const dy = h.y - cy;
    mxx += dx * dx;
    myy += dy * dy;
    mxy += dx * dy;
  }
  mxx /= hits.length;
  myy /= hits.length;
  mxy /= hits.length;
  const tr = mxx + myy;
  const det = mxx * myy - mxy * mxy;
  const disc = Math.sqrt(Math.max(0, (tr * tr) / 4 - det));
  const l1 = tr / 2 + disc;
  const l2 = Math.max(0, tr / 2 - disc);
  const angle = 0.5 * Math.atan2(2 * mxy, mxx - myy);
  const area = hullArea(hits.map((h) => [h.x, h.y]));
  const radius = Math.sqrt(area / Math.PI);
  // Level center and level radius: the flux centroid of the hits inside the level radius, iterated until it settles.
  let lc = [cx, cy];
  let lr = levelRadius(hits, lc, radius);
  for (let it = 0; it < 3 && lr; it++) {
    let w = 0;
    let x = 0;
    let y = 0;
    for (const h of hits) {
      if (Math.hypot(h.x - lc[0], h.y - lc[1]) > lr) continue;
      w += h.weight;
      x += h.weight * h.x;
      y += h.weight * h.y;
    }
    if (!(w > 0)) break;
    lc = [x / w, y / w];
    lr = levelRadius(hits, lc, radius);
  }
  return {
    center: [cx, cy],
    levelCenter: lr ? lc : [cx, cy],
    rmsRadius: Math.sqrt(tr),
    axes: [2 * Math.sqrt(l1), 2 * Math.sqrt(l2)],
    angle,
    areaMm2: area,
    radius,
    levelRadius: lr,
  };
}

// Predicts every ghost of a rig for one distant point source in direction `dir` (lens frame, unit vector toward the scene).
// options: paths (ghost ids, default every path of enumerateGhosts at ghosts.maxReflections), grid, coarseGrid, energyGrid, lambdas, lambdaNm (geometry wavelength, default 550), energy (false skips the energy pass; energy fields are then null), sourceRadiusDeg (angular radius of a source disc, sampled by sourceSamples for the geometry; default 0, a point), boxHints (a Map of grid boxes reused between calls).
// Each path gets its own grid (placeGrid), as the GPU places one per mesh (engine/lensed-pack/src/bounds.rs): the region of the entrance plane whose rays pass the iris differs between paths.
// Returns {source, irisScale, ghosts}:
// source: {center: [x, y] mm, energy: per wavelength sum of direct throughput times cell area} from the direct path.
// ghosts: one entry per path with a passing ray, {id, center, t, offset, ratio, radius, levelRadius, rmsRadius, axes, angle, areaMm2, rays, energyRatio, rgbRatio, lumRatio, irradianceRatio}.
// levelRadius is the radius where the radial irradiance profile falls to PREDICT_LEVEL of its maximum (levelRadius).
// t and offset use the level center (levelCenter), the centroid inside the level radius that the detector measures; center is the flux centroid of the whole footprint.
// ratio is [x, y] of the level center over [x, y] of the source center, per axis: for an anamorphic lens a ghost leaves the line through the source, and each axis scales on its own; a ratio is null where the source sits on that axis.
// t is the ghost center projected on the line from the optical axis (sensor origin) to the source image, in units of the source distance from the axis; offset is the signed distance across that line, mm.
// energyRatio is ghost energy over direct energy per wavelength; rgbRatio converts it with spectrumToRGB; lumRatio is its Rec. 709 luminance.
// irradianceRatio is lumRatio over the footprint area in mm^2: the ghost's mean irradiance relative to the source's total flux per mm^2.
export function predictGhosts(rigIn, dir, options = {}) {
  const r = normalizeRig(rigIn);
  const lens = r.lens;
  const lambdaNm = options.lambdaNm ?? 550;
  const lambdas = options.lambdas ?? PREDICT_LAMBDAS_NM;
  const size = options.grid ?? PREDICT_GRID;
  const energySize = options.energyGrid ?? PREDICT_ENERGY_GRID;
  const para = paraxialTrace(lens, AUTO_FOCUS_LAMBDA_NM);
  const scale = irisScale(r, para);
  const setup = stmapSetup(r);
  const d = normalize(dir);
  const w = [-d[0], -d[1], -d[2]];
  const chief = chiefRayFromDirection(lens, setup, d, lambdaNm);
  if (!chief) throw new Error('predictGhosts: no chief ray for this direction');

  const rho = Math.hypot(d[0], d[1]);
  const er = rho > 0 ? [-d[0] / rho, -d[1] / rho] : [1, 0];
  const frame = { chief: chief.q, er, et: [-er[1], er[0]], startZ: setup.startZ };
  // Rays that clear surface 0 start within its semi diameter, widened by the slope, of the chief ray's start point; twice that bounds the search.
  const tan = rho / Math.abs(d[2]);
  const maxHalf = 2 * lens.surfaces[0].semiDiameter * (1 + tan);
  const coarseSize = options.coarseGrid ?? PREDICT_COARSE_GRID;
  // options.boxHints, a Map from path id ('direct' for the direct path) to a grid box, carries boxes between calls for nearby lenses; it is updated in place.
  const hints = options.boxHints ?? null;
  const place = (path, id) => {
    const placed = placeGrid(r, frame, w, lambdaNm, path, scale, size, coarseSize, maxHalf, hints?.get(id) ?? null);
    if (hints && placed) hints.set(id, placed.box);
    return placed;
  };
  const energyOf = (placed, path) => {
    const g = rayGrid(frame, placed.box, energySize);
    return lambdas.map((l) => sum(traceGrid(r, g, w, l, path, scale, {})) * g.cellArea);
  };

  // An extended source is sampled by directions over its disc; their hits are pooled, each ray carrying its cell's share of its sample's flux.
  const samples = sourceSamples(d, ((options.sourceRadiusDeg ?? 0) * Math.PI) / 180);
  const pooled = (placed, path) => {
    const out = placed.hits.map((h) => ({ ...h, weight: (h.weight * placed.grid.cellArea) / samples.length }));
    if (samples.length === 1) return out;
    const b = placed.box;
    const ma = SOURCE_BOX_MARGIN * (b.a1 - b.a0);
    const mb = SOURCE_BOX_MARGIN * (b.b1 - b.b0);
    const g = rayGrid(frame, { a0: b.a0 - ma, a1: b.a1 + ma, b0: b.b0 - mb, b1: b.b1 + mb }, size);
    for (const ds of samples.slice(1)) {
      for (const h of traceGrid(r, g, [-ds[0], -ds[1], -ds[2]], lambdaNm, path, scale, { geometryOnly: true })) {
        out.push({ ...h, weight: (h.weight * g.cellArea) / samples.length });
      }
    }
    return out;
  };

  const direct = place(null, 'direct');
  if (!direct) throw new Error('predictGhosts: no direct ray passes');
  const sourceShape = footprint(pooled(direct, null));
  const withEnergy = options.energy !== false;
  const sourceEnergy = withEnergy ? energyOf(direct, null) : null;

  const s = sourceShape.levelCenter;
  const s2 = s[0] * s[0] + s[1] * s[1];
  const sLen = Math.sqrt(s2);
  const ids = options.paths ?? enumerateGhosts(lens, r.ghosts.maxReflections).map((g) => g.id);
  const ghosts = [];
  for (const id of ids) {
    const path = ghostPath(id, lens);
    const placed = place(path, id);
    if (!placed || placed.hits.length < 3) continue;
    const hits = pooled(placed, path);
    const shape = footprint(hits);
    if (!shape) continue;
    const energyRatio = withEnergy ? energyOf(placed, path).map((e, k) => (sourceEnergy[k] > 0 ? e / sourceEnergy[k] : 0)) : null;
    const rgbRatio = withEnergy ? spectrumToRGB(lambdas, energyRatio) : null;
    const lumRatio = withEnergy ? luminance(rgbRatio) : null;
    const c = shape.levelCenter;
    ghosts.push({
      id,
      ...shape,
      t: s2 > 0 ? (c[0] * s[0] + c[1] * s[1]) / s2 : null,
      offset: sLen > 0 ? (s[0] * c[1] - s[1] * c[0]) / sLen : null,
      ratio: [s[0] !== 0 ? c[0] / s[0] : null, s[1] !== 0 ? c[1] / s[1] : null],
      rays: hits.length,
      energyRatio,
      rgbRatio,
      lumRatio,
      irradianceRatio: withEnergy && shape.areaMm2 > 0 ? lumRatio / shape.areaMm2 : null,
    });
  }
  return { source: { center: s, energy: sourceEnergy }, irisScale: scale, ghosts };
}

// Unit directions sampling a source disc of angular radius `radius` (radians) about `d`: the center and six at SOURCE_RING times the radius, each standing for an equal share of the disc.
export function sourceSamples(d, radius) {
  if (!(radius > 0)) return [d];
  const a = Math.abs(d[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0];
  const u = normalize(crossV(d, a));
  const v = crossV(d, u);
  const out = [d];
  const tr = Math.tan(SOURCE_RING * radius);
  for (let k = 0; k < 6; k++) {
    const phi = (k * Math.PI) / 3;
    out.push(normalize([0, 1, 2].map((i) => d[i] + tr * (Math.cos(phi) * u[i] + Math.sin(phi) * v[i]))));
  }
  return out;
}

function crossV(a, b) {
  return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
}

function sum(hits) {
  let t = 0;
  for (const h of hits) t += h.weight;
  return t;
}

function normalize(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return [v[0] / l, v[1] / l, v[2] / l];
}
