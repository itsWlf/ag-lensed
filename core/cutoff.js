// @ts-check
// Field cutoff: which light paths of a lens survive at a field angle, how much of the pupil survives, and whether the surviving rays land on the sensor.
// Mechanical vignetting at a field angle is found by tracing, as in Hullin et al. 2011 section 5.
// Each path is probed at field angles spaced FIELD_STEP_DEG apart, lazily, the first time a direction falls between two of them, and the probes are kept per table.
// A probe has two parts: its geometry (which samples survive, their stop radius and sensor landing point), which depends only on the lens geometry, and the throughput of its fine samples, which also depends on the coatings and the sensor reflectance.
// A table can take both parts from outside (insert), so a host can compute them in a worker and keep the geometry when only coatings change.
// The lens is rotationally symmetric, so a probe is traced for rays tilted along +x only and rotated to any azimuth.
// The packer places the ghost ray grids from the same probes (engine/lensed-pack/src/bounds.rs), and fieldReach is the single test of whether an emitter still reaches the sensor.
// The functions call the Rust core (engine/lensed-core/src/cutoff.rs) through the WebAssembly module of core/wasm.js, and a field table is a FieldTableHandle of the module.
// A lens crosses as its handle (core/handles.js), a path as JSON text, and a probe as the object of typed arrays below.
// A probe is {tan, empty, fine, coarse, ledger}: `fine` (present once anything survived the coarse pass) and `coarse` are blocks {nr, nt, r0, r1, t0, t1, dr, dt, r, t, alive, stopRadius, sx, sy, rim, cross, landLo, landHi} (landLo and landHi for a wavy wall path only), and `ledger` is {start, stop, dense} (ledgerEncounters).
// Pure module, no DOM, no fetch.

import { lensHandle } from './handles.js';
import { wasm } from './wasm.js';

// Field angle between probes, in degrees.
export const FIELD_STEP_DEG = 1;

// Coarse probe: samples along the meridional line, where a region symmetric about that line is widest radially, and a radial by tangential block.
export const COARSE_LINE = 96;
export const COARSE_RADIAL = 16;
export const COARSE_TANGENTIAL = 8;

// Fine probe samples, radial by tangential, over the coarse survivors grown by one coarse spacing.
export const FINE_RADIAL = 20;
export const FINE_TANGENTIAL = 10;

// Ledger block of the direct path, radial by tangential: a uniform grid over the probed window, traced for the rim loss ledger only (ledgerBlock).
export const LEDGER_RADIAL = 64;
export const LEDGER_TANGENTIAL = 32;

// Throughput states a field table keeps unless options.keepThroughputStates says otherwise.
const KEEP_THROUGHPUT_STATES = 4;

const pathText = (path) => (path ? JSON.stringify(path) : null);
const orUndefined = (v) => (v === null || v === undefined ? undefined : v);

// The cone of a wavy wall path (kernels/ghost_grid.wgsl, facet cells): the tilts of its members in radians, the smooth wall and one rms slope each way along the axis and around the circumference, or null for any other path.
// A probe sample of such a path lives when any member lives, since the facets send the light of a pupil point over the cone, so the placement and the reach cover what the facets send into the frame.
export function coneTilts(lens, path) {
  const t = wasm().cutoff_cone_tilts(lensHandle(lens), pathText(path));
  return t ? [[t[0], t[1]], [t[2], t[3]], [t[4], t[5]], [t[6], t[7]], [t[8], t[9]]] : null;
}

// Probes the geometry of one path at one field slope `tan`, for a parallel bundle traveling along +x, without Fresnel factors.
// `ctx` holds entranceZ, startZ, sensorZ, and lambdaNm.
// Every ray that can clear the first surface crosses the plane z = 0 within sd0 plus the rim sag times the slope, which is the window [c - half, c + half] on the entrance plane with c = entranceZ times the slope.
// The coarse pass traces that window along the meridional line (t = 0) and as a block over the upper half (t in [0, sd0]); the lens is rotationally symmetric, so the lower half is the mirror image.
// The fine block covers the coarse survivors grown by one coarse spacing; while survivors touch one of its free borders that border moves out by half the block size, up to 4 times.
// Its samples are kept so a fit can be made at any iris opening.
// A region narrower than one line spacing radially can still be missed, which happens only close to the angle where a path dies.
// Every block keeps per sample `rim`, the encounter index at which the ray left a surface's semi diameter (-1 for any other fate), and `cross`, the stop radius at the first stop crossing (NaN when the ray died before it), for the rim loss ledger.
// Returns {tan, empty, coarse, ledger} and, when anything survives the coarse pass, the fine block.
export function probeFieldGeometry(lens, path, ctx, tan) {
  return wasm().cutoff_probe_geometry(lensHandle(lens), pathText(path), ctx, tan);
}

// Encounter indices the rim loss ledger of a path counts from: {start, stop, dense}.
// Light shared by several paths is counted in one of them only.
// The direct path counts every encounter but the first, whose rim only bounds the probed beam.
// A two reflection ghost counts the encounters after its second reflection, and the one with the smallest i for its j (the first surface that is not the stop) also counts those after its first reflection; a cavity ghost counts the encounters after its last reflection.
// stop is the index of the first stop crossing, where the ledger counts the light the iris blocks, for the direct path only; -1 for a ghost.
// dense is true for the direct path, whose ledger is counted on its own uniform ledger block (ledgerBlock) rather than on the probe's blocks.
export function ledgerEncounters(sequence, lens) {
  const code = new Int32Array(sequence.length * 3);
  sequence.forEach((e, i) => {
    code[3 * i] = e.surface;
    code[3 * i + 1] = (e.reflect ? 1 : 0) | (e.forward ? 2 : 0);
    code[3 * i + 2] = e.order || 0;
  });
  return wasm().cutoff_ledger_encounters(lensHandle(lens), code);
}

// Throughput of the fine samples of a geometry probe: the product of the Fresnel factors along the path at ctx.lambdaNm, 0 where a sample is dead.
// A wavy wall path's sample carries the mean throughput of its cone's members, a blocked member counting 0.
export function probeThroughput(lens, path, ctx, probe) {
  if (probe.empty) return new Float64Array(0);
  return wasm().cutoff_probe_throughput(lensHandle(lens), pathText(path), ctx, probe);
}

// Ledger block of the direct path at field slope `tan`: LEDGER_RADIAL by LEDGER_TANGENTIAL samples over the probed window (the window of probeFieldGeometry), geometry only.
export function ledgerBlock(lens, ctx, tan) {
  return wasm().cutoff_ledger_block(lensHandle(lens), ctx, tan);
}

// Throughputs the rim loss ledger weights its samples by (rimLoss), traced with the Fresnel factors at ctx.lambdaNm.
// `block` is the direct path's ledger block (ledgerBlock), ignored for a ghost.
// With nf samples in the fine block the ledger counts (0 for the direct path) and nc in its coarse block (the ledger block for the direct path):
// entries [0, nf) and [nf, nf + nc) hold the throughput of the light arriving at the rim where a sample dies, for the samples whose death the ledger counts, and 0 for the others;
// entries [nf + nc, 2 nf + nc) and [2 nf + nc, 2 nf + 2 nc) hold the throughput of the light arriving at the first stop crossing, for the direct path only.
export function ledgerThroughput(lens, path, ctx, probe, block = null) {
  return wasm().cutoff_ledger_throughput(lensHandle(lens), pathText(path), ctx, probe, orUndefined(block));
}

// Probes one path at one field slope, geometry and throughput: probeFieldGeometry with fine.throughput from probeThroughput.
export function probeField(lens, path, ctx, tan) {
  const probe = probeFieldGeometry(lens, path, ctx, tan);
  if (!probe.empty) probe.fine.throughput = probeThroughput(lens, path, ctx, probe);
  return probe;
}

// Fits the surviving region of a field probe at an iris opening of `irisRadius` in stop UV units.
// A sample survives when it is alive, its stop radius is at most irisRadius, the circle that holds the iris polygon, and its throughput is above 0.
// `throughput` is the fine samples' throughput (probeThroughput), by default probe.fine.throughput; null fits the geometry alone, and flux is then NaN.
// Returns null when no sample survives, else {rLo, rHi, tHi, area, flux, live, landMin, landMax, probe, throughput}.
// rLo, rHi, and tHi bound the survivors on the entrance plane grown by one fine spacing, which covers the region between the last live sample and the first dead one.
// area is the surviving entrance plane area in mm^2 and flux is that area weighted by throughput, both over the full mirrored region.
// live lists the surviving sample indices, and landMin and landMax are the smallest and largest distance of their sensor landing points from the axis.
export function fitField(probe, irisRadius, throughput = probe.empty ? null : probe.fine.throughput) {
  if (probe.empty) return null;
  const tp = throughput || null;
  const fit = wasm().cutoff_fit_field(probe, irisRadius, orUndefined(tp));
  if (!fit) return null;
  fit.probe = probe;
  fit.throughput = tp;
  return fit;
}

// Rim loss ledger of one probe at an iris opening of `irisRadius` in stop UV units: the light of the probed beam that dies at each encounter's semi diameter, and the light the iris blocks.
// A sample is counted where it first leaves the path: at the iris when it crosses the stop farther than irisRadius from the axis (the direct path only), else at the encounter where it left a semi diameter, when ledgerEncounters counts that encounter.
// Each sample stands for its entrance plane cell, twice its area for the mirrored half, weighted by the throughput of the light arriving where it dies (ledgerThroughput).
// The direct path counts the samples of its ledger block (`block`) alone; a ghost counts its fine block's samples inside the fine block's rectangle and its coarse block's samples outside it.
// Returns {encounters: Float64Array, iris}, in mm^2 of entrance plane area times throughput, with encounters indexed as the path's encounter sequence, or null when the blocks are missing.
// `throughput` null counts every sample with throughput 1, the geometry alone.
export function rimLoss(probe, irisRadius, throughput = null, block = null) {
  return wasm().cutoff_rim_loss(probe, irisRadius, orUndefined(throughput), orUndefined(block));
}

// Returns the paths a rig renders: null for the direct path first, then {reflectAt} for each ghost and {wallAt, order} for each wall path, with the ghost ids alongside in the same order (null for the direct path).
export function rigPaths(rig) {
  return JSON.parse(wasm().cutoff_rig_paths(JSON.stringify(rig)));
}

// Returns the probe context and iris opening for a rig, with the same expressions the renderer uses.
// {entranceZ, startZ, sensorZ, lambdaNm} feed probeField; irisRadius is min(1, (efl / (2 entrance pupil radius)) / iris.fNumber) in stop UV units; sensor is {width, height} in mm.
export function fieldContext(rig) {
  return wasm().cutoff_field_context(JSON.stringify(rig));
}

// Field angle in radians, the probe bucket at or below it, the weight toward the next bucket, and the unit radial axis, for a unit direction toward an emitter: {theta, tan, axis, slope, k, w}.
// Returns null for a direction at or behind the lens plane, which cannot enter the lens.
export function fieldOfDirection(dir) {
  const f = wasm().cutoff_field_of_direction(dir[0], dir[1], dir[2]);
  return f ? { theta: f[0], tan: f[1], axis: [f[2], f[3]], slope: [f[4], f[5]], k: f[6], w: f[7] } : null;
}

const tables = new FinalizationRegistry((handle) => handle.free());

// Creates a field table for a lens and a list of paths (null for the direct path, {reflectAt} for a ghost).
// `ctx` holds entranceZ, startZ, sensorZ, and lambdaNm, as returned by fieldContext.
// fit(k, pathIndex, irisRadius) returns fitField of that path at field angle k * FIELD_STEP_DEG.
// By default a missing probe is traced on first use, geometry and throughput, which is the reference behavior.
// options.sync(pathIndex), when given, says which paths are traced on first use; it is asked once per path when the table is made.
// For the other paths a missing geometry probe is taken from the nearest bucket that has one, and the fit is provisional until insert supplies the real one.
// Throughput belongs to a throughput state named by a key (setThroughput, options.throughputKey for the first one).
// A geometry probe without throughput in the current state uses the throughput of the previous state, also provisional, or none (flux NaN).
// insert(k, pathIndex, probe, throughput, key) adds a probe computed elsewhere, such as in a worker, with its throughput for the state `key`.
// missing(k, pathIndex) returns 'geometry', 'throughput', or null.
// provisionalCount counts the provisional fits returned; the caller resets it.
// rimLoss(k, pathIndex, irisRadius) returns the rim loss ledger of a path at field angle k as fractions of the pupil flux, {surfaces: Float64Array, iris}, surfaces indexed by surface and summed over the path's encounters of each, or null when k is outside the table, the path's geometry probe has not arrived (a path that is not traced on first use), or the table has no direct path.
// The table holds the module's handle as `handle`, which core/track.js hands to the tracker.
export function createFieldTable(lens, paths, ctx, options = {}) {
  const sync = options.sync ? Uint8Array.from(paths, (_, i) => (options.sync(i) ? 1 : 0)) : undefined;
  const key = options.throughputKey === undefined ? '' : String(options.throughputKey);
  const handle = new (wasm().FieldTableHandle)(lensHandle(lens), JSON.stringify(paths.map((p) => p || null)), ctx, sync, options.keepThroughputStates || KEEP_THROUGHPUT_STATES, key);
  // The probe objects handed out or inserted, by bucket and path; a geometry probe never changes once the table holds it.
  const probes = new Map();
  const probeAt = (k, i) => {
    const at = `${k}:${i}`;
    if (!probes.has(at)) {
      const p = handle.geometryProbe(k, i);
      if (!p) return null;
      probes.set(at, p);
    }
    return probes.get(at);
  };
  const withProbe = (fit, i) => {
    if (!fit) return null;
    fit.probe = probeAt(fit.source, i);
    delete fit.source;
    return fit;
  };
  const table = {
    lens,
    paths,
    ctx,
    handle,
    lastBucket: handle.lastBucket,
    directIndex: handle.directIndex,
    get provisionalCount() {
      return handle.provisionalCount;
    },
    set provisionalCount(n) {
      handle.provisionalCount = n;
    },
    get throughputKey() {
      return handle.throughputKey();
    },
    // Switches to the throughput state `key`, whose fine sample throughput is traced with `lensWithCoatings`.
    // The state switched from stays as the provisional fallback, and at most options.keepThroughputStates (default 4) states are kept.
    setThroughput(stateKey, lensWithCoatings) {
      handle.setThroughput(String(stateKey), lensHandle(lensWithCoatings));
    },
    missing(k, pathIndex) {
      return handle.missing(k, pathIndex) ?? null;
    },
    geometryProbe(k, pathIndex) {
      return probeAt(k, pathIndex);
    },
    insert(k, pathIndex, probe, throughput, stateKey) {
      if (probe && !handle.geometryProbe(k, pathIndex) && k >= 0 && k <= table.lastBucket && pathIndex < paths.length) probes.set(`${k}:${pathIndex}`, probe);
      handle.insert(k, pathIndex, orUndefined(probe), orUndefined(throughput), String(stateKey));
    },
    fit(k, pathIndex, irisRadius) {
      return withProbe(handle.fit(k, pathIndex, irisRadius), pathIndex);
    },
    rimLoss(k, pathIndex, irisRadius) {
      return handle.rimLoss(k, pathIndex, irisRadius);
    },
    // The fits of fieldWindow for field bucket k.
    window(k, pathIndex, irisRadius) {
      return Array.from(handle.fieldWindow(k, pathIndex, irisRadius), (fit) => withProbe(fit, pathIndex));
    },
  };
  tables.register(table, handle);
  return table;
}

// Rim loss ledger of an emitter at unit direction `dir` (table.rimLoss), interpolated linearly between the two probed angles around its field angle.
// options are {irisRadius, pathIndices}; pathIndices defaults to every path of the table.
// Returns {fieldDeg, direct, ghosts, iris, complete, paths: [{index, surfaces, iris}]}: direct is the direct path's surfaces, ghosts the sum of the other listed paths' surfaces, iris the light the iris blocks, and complete false when a listed path had no probe yet and was left out.
// Returns null for a direction outside the table or a table without a direct path.
export function rimLossAt(table, dir, options = {}) {
  const iris = options.irisRadius === undefined ? 1 : options.irisRadius;
  return table.handle.rimLossAt(dir[0], dir[1], dir[2], iris, options.pathIndices ? Uint32Array.from(options.pathIndices) : undefined);
}

// The fits of a path at the probed angles k - 1, k, k + 1, and k + 2 around field f, null where vignetted or outside the table.
// A path counts at f when any of them survives: the probes are 1 degree apart, and a region as thin as a barrel wall's reflection can be missed by the two probes around f while it survives between them, so a path that waited for those two would switch on whole between frames.
// The ray trace of the mesh decides how much of it reaches the sensor.
export function fieldWindow(table, f, index, iris) {
  return table.window(f.k, index, iris);
}

// Tests whether an emitter at unit direction `dir` (lens frame, pointing from the lens toward the emitter) still reaches the sensor.
// This is the single vignetting test: the renderer's grid placer skips emitters with it, and a tracker that carries an emitter out of frame can stop when onSensor turns false.
// `table` is a createFieldTable result; options are {irisRadius, sensor: {width, height}, marginMm, pathIndices}.
// pathIndices lists the enabled paths to test and defaults to every path in the table; marginMm grows the sensor rectangle and defaults to 0; sensor defaults to the table context's.
// A path survives when any probe of its window (fieldWindow) survives, and lands on the sensor when the survivors of any of them do.
// Returns {vignetted, onSensor, paths: [{index, survives, onSensor}], pupilFraction}.
// vignetted is true when no tested path survives the lens; onSensor is true when some surviving ray of a tested path lands on the sensor.
// pupilFraction is the direct path's surviving entrance plane area over its on axis area at the same iris, interpolated linearly between probed angles, or null when the table has no direct path.
// The table assumes a parallel bundle, so for an emitter close to the lens it describes the bundle from infinity in the same direction.
export function fieldReach(table, dir, options = {}) {
  const iris = options.irisRadius === undefined ? 1 : options.irisRadius;
  const sensor = options.sensor;
  return table.handle.fieldReach(dir[0], dir[1], dir[2], iris, sensor ? sensor.width : NaN, sensor ? sensor.height : NaN, options.marginMm || 0, options.pathIndices ? Uint32Array.from(options.pathIndices) : undefined);
}
