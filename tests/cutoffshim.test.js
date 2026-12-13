// The Rust shims of core/cutoff.js and core/track.js against the values the JavaScript modules gave before they became shims (tests/fixtures/cutoff_track_js.json, frozen).
// The cases are those the values were written with: probes, fits, ledgers, field tables (traced on first use, and filled by insert with a second throughput state), the field reach of 62 directions, and four tracking sequences with their carried, merged, faded, and backward carried sources.
// Every number must equal the frozen one or lie within 1e-12 of it relative to the larger magnitude; the largest difference is printed.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as C from '../core/cutoff.js';
import * as T from '../core/track.js';
import { normalizeRig, defaultRig } from '../core/rig.js';
import { encounterSequence } from '../core/trace.js';
import { paraxialTrace } from '../core/sensor.js';
import { emittersFromLuminance } from '../core/sources.js';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const TOLERANCE = 1e-12;

function compute() {
  // The frozen values were computed with the sensor on the paraxial image (sensor.focusPlane "paraxial").
  const readJSON = (p) => {
    const doc = JSON.parse(readFileSync(join(ROOT, p), 'utf8'));
    if (doc.sensor) doc.sensor.focusPlane = 'paraxial';
    return doc;
  };
  // Typed arrays as plain arrays, NaN and infinities as strings, so JSON keeps them.
  const plain = (v) => {
    if (v === null || v === undefined) return v ?? null;
    if (typeof v === 'number') return Number.isFinite(v) ? v : String(v);
    if (ArrayBuffer.isView(v)) return Array.from(v, plain);
    if (Array.isArray(v)) return v.map(plain);
    if (typeof v === 'object') {
      const o = {};
      for (const [k, x] of Object.entries(v)) if (typeof x !== 'function') o[k] = plain(x);
      return o;
    }
    return v;
  };
  const fitOf = (f) => (f ? plain({ rLo: f.rLo, rHi: f.rHi, tHi: f.tHi, area: f.area, flux: f.flux, live: f.live, landMin: f.landMin, landMax: f.landMax, tan: f.probe.tan }) : null);

  const out = { cutoff: {}, track: {} };
  const DEG = Math.PI / 180;
  const rigs = { dgauss: normalizeRig(readJSON('lenses/dgauss.50mm.json')) };
  const walled = readJSON('lenses/dgauss.50mm.json');
  walled.lens.barrel = { enabled: true, wavinessRad: 0.03 };
  try {
    rigs.walled = normalizeRig(walled);
  } catch (err) {
    out.cutoff.walledError = String(err.message);
  }

  for (const [name, rig] of Object.entries(rigs)) {
    const { paths, ids } = C.rigPaths(rig);
    const ctx = C.fieldContext(rig);
    const r = { ctx: plain(ctx), ids, paths: plain(paths), probes: [], tables: {} };
    const pick = [...new Set([0, 1, 7, paths.length - 1].filter((i) => i < paths.length))];
    for (const i of paths.map((_, j) => j).filter((j) => C.coneTilts(rig.lens, paths[j])).slice(0, 2)) if (!pick.includes(i)) pick.push(i);
    r.pick = pick;
    r.tilts = pick.map((i) => C.coneTilts(rig.lens, paths[i]));
    r.ledgerEncounters = pick.map((i) => C.ledgerEncounters(encounterSequence(rig.lens, paths[i]), rig.lens));
    for (const i of pick) {
      for (const k of [5, 14]) {
        const tan = Math.tan(k * DEG);
        const probe = C.probeFieldGeometry(rig.lens, paths[i], ctx, tan);
        const tp = C.probeThroughput(rig.lens, paths[i], ctx, probe);
        const block = paths[i] ? null : C.ledgerBlock(rig.lens, ctx, tan);
        const ledgerTp = C.ledgerThroughput(rig.lens, paths[i], ctx, probe, block);
        r.probes.push({
          i, k, probe: plain(probe), throughput: plain(tp), block: plain(block), ledgerThroughput: plain(ledgerTp),
          fits: [ctx.irisRadius, 0.4].map((iris) => [fitOf(C.fitField(probe, iris, tp)), fitOf(C.fitField(probe, iris, null))]),
          rimLoss: [ctx.irisRadius, 0.5].map((iris) => [plain(C.rimLoss(probe, iris, ledgerTp, block)), plain(C.rimLoss(probe, iris, null, block))]),
        });
      }
    }
    // A table that traces on first use.
    const table = C.createFieldTable(rig.lens, paths, ctx);
    const fits = [];
    for (let k = 0; k <= 40; k += 4) for (const i of pick) fits.push([k, i, fitOf(table.fit(k, i, ctx.irisRadius))]);
    r.tables.reference = { fits, provisional: table.provisionalCount, lastBucket: table.lastBucket, directIndex: table.directIndex };
    const dirs = [];
    for (let a = 0; a < 60; a++) {
      const th = (a * 0.83) * DEG;
      const ph = a * 0.7;
      dirs.push([Math.sin(th) * Math.cos(ph), Math.sin(th) * Math.sin(ph), -Math.cos(th)]);
    }
    dirs.push([0, 0, 1], [0.1, 0, 0]);
    r.dirs = dirs;
    r.fieldOfDirection = dirs.map((d) => plain(C.fieldOfDirection(d)));
    const drawn = T.drawnPathIndices(rig);
    r.drawn = drawn;
    r.reach = dirs.map((d) => plain(C.fieldReach(table, d, { irisRadius: ctx.irisRadius, sensor: ctx.sensor, pathIndices: drawn })));
    r.reachMargin = dirs.map((d) => plain(C.fieldReach(table, d, { irisRadius: 0.5, marginMm: 2 })));
    r.window = dirs.slice(0, 20).map((d) => { const f = C.fieldOfDirection(d); return f ? C.fieldWindow(table, f, pick[1], ctx.irisRadius).map(fitOf) : null; });
    r.rimLossTable = pick.map((i) => [i, plain(table.rimLoss(14, i, ctx.irisRadius)), plain(table.rimLoss(3, i, 0.5))]);
    r.rimLossAt = dirs.slice(0, 12).map((d) => plain(C.rimLossAt(table, d, { irisRadius: ctx.irisRadius, pathIndices: pick })));
    r.tables.reference.provisionalAfter = table.provisionalCount;
    // A table filled by insert with probes traced outside, then a second throughput state, as the probe workers do.
    const filled = C.createFieldTable(rig.lens, paths, ctx, { sync: (i) => i === 0, throughputKey: 'a' });
    const log = [];
    log.push(['fit-before', fitOf(filled.fit(6, pick[2], ctx.irisRadius)), filled.provisionalCount]);
    const p3 = C.probeFieldGeometry(rig.lens, paths[pick[2]], ctx, Math.tan(3 * DEG));
    filled.insert(3, pick[2], p3, C.probeThroughput(rig.lens, paths[pick[2]], ctx, p3), 'a');
    filled.provisionalCount = 0;
    log.push(['stand-in', fitOf(filled.fit(6, pick[2], ctx.irisRadius)), filled.provisionalCount]);
    log.push(['missing', filled.missing(6, pick[2]), filled.missing(3, pick[2]), filled.missing(6, 0)]);
    log.push(['direct', fitOf(filled.fit(6, 0, ctx.irisRadius)), filled.provisionalCount]);
    const coatedRaw = JSON.parse(JSON.stringify(name === 'walled' ? walled : readJSON('lenses/dgauss.50mm.json')));
    for (const s of coatedRaw.lens.surfaces) if (s.type !== 'stop') s.coating = { type: 'preset', name: 'single-mgf2' };
    const coated = normalizeRig(coatedRaw);
    filled.setThroughput('b', coated.lens);
    log.push(['key', filled.throughputKey, filled.missing(3, pick[2])]);
    filled.provisionalCount = 0;
    log.push(['previous-throughput', fitOf(filled.fit(3, pick[2], ctx.irisRadius)), filled.provisionalCount]);
    filled.insert(3, pick[2], null, C.probeThroughput(coated.lens, paths[pick[2]], ctx, filled.geometryProbe(3, pick[2])), 'b');
    log.push(['inserted-b', fitOf(filled.fit(3, pick[2], ctx.irisRadius)), filled.provisionalCount, filled.missing(3, pick[2])]);
    log.push(['rim-unarrived', plain(filled.rimLoss(9, pick[3] ?? pick[1], ctx.irisRadius))]);
    filled.setThroughput('a', rig.lens);
    log.push(['back-to-a', filled.throughputKey, filled.missing(3, pick[2]), fitOf(filled.fit(3, pick[2], ctx.irisRadius))]);
    const none = C.createFieldTable(rig.lens, paths, ctx, { sync: () => false });
    log.push(['none', fitOf(none.fit(4, 0, ctx.irisRadius)), none.provisionalCount, none.missing(4, 0)]);
    log.push(['geometryProbe', plain(filled.geometryProbe(3, pick[2]) ? filled.geometryProbe(3, pick[2]).tan : null), filled.geometryProbe(5, pick[2])]);
    r.tables.filled = log;
    out.cutoff[name] = r;
  }

  // ---- Tracking ----
  const W = 360;
  const H = 240;
  const unitDir = (v) => { const l = Math.hypot(...v); return v.map((x) => x / l); };
  const dirXY = (x, y) => unitDir([Math.tan(x * DEG), Math.tan(y * DEG), -1]);
  function trackRig(track) {
    const rig = readJSON('lenses/dgauss.50mm.json');
    rig.sensor.cols = W;
    rig.sensor.rows = H;
    rig.sources.track = { ...defaultRig().sources.track, ...track };
    return rig;
  }
  function plate(rig, efl, blobs) {
    const r = normalizeRig(rig);
    const image = { width: W, height: H, data: new Float32Array(W * H * 3).fill(0.05) };
    for (const { dir, radiusPx, value } of blobs) {
      const x = (efl * dir[0]) / dir[2];
      const y = (efl * dir[1]) / dir[2];
      const col = (0.5 - x / r.sensor.width) * W;
      const row = (0.5 + y / r.sensor.height) * H;
      for (let py = 0; py < H; py++) for (let px = 0; px < W; px++) {
        if (Math.hypot(px + 0.5 - col, py + 0.5 - row) > radiusPx) continue;
        const p = (py * W + px) * 3;
        image.data[p] += value; image.data[p + 1] += value; image.data[p + 2] += value;
      }
    }
    return emittersFromLuminance(image, rig).map((e, n) => ({ ...e, label: `blob ${n}`, extra: { kept: n } }));
  }
  const cases = {
    pan: { track: { enabled: true }, blobs: (f) => [{ dir: dirXY(1 + 0.9 * f, 2), radiusPx: 4, value: 40 }, { dir: dirXY(5, -6 + 0.2 * f), radiusPx: 3, value: 25 }] },
    cross: { track: { enabled: true }, blobs: (f) => [{ dir: dirXY(-8 + 0.8 * f, 0), radiusPx: 4, value: 30 }, { dir: dirXY(8 - 0.8 * f, 0.3), radiusPx: 4, value: 30 }] },
    backward: { track: { enabled: true, backward: true }, blobs: (f) => [{ dir: dirXY(24 - 0.9 * f, 1), radiusPx: 4, value: 50 }] },
    damped: { track: { enabled: true, damping: 0.2, fadeStartFrames: 2, maxCarryFrames: 6 }, blobs: (f) => [{ dir: dirXY(10 + 0.9 * f, -3), radiusPx: 4, value: 40 }] },
  };
  const frames = 24;
  for (const [name, c] of Object.entries(cases)) {
    const rig = trackRig(c.track);
    const efl = paraxialTrace(normalizeRig(rig).lens, 550).efl;
    const raws = [];
    for (let f = 0; f < frames; f++) raws.push(plate(rig, efl, c.blobs(f)));
    const step = [];
    let prev = [];
    let prevOff = [];
    const offLists = [];
    for (let f = 0; f < frames; f++) {
      prev = T.trackEmitters(prev, raws[f], rig, 1);
      step.push({ list: plain(prev), nextTrackId: prev.nextTrackId, sharedVelocity: plain(prev.sharedVelocity) });
      prevOff = T.trackEmitters(prevOff, raws[f], rig, 1, { cutoff: false });
      offLists.push(plain(prevOff));
    }
    const applied = offLists.map((l) => plain(T.applyCutoff(l, rig)));
    const progress = [];
    const seq = T.trackSequence(raws.map((_, f) => 1001 + f), raws, rig, { onProgress: (k, n) => progress.push([k, n]) });
    out.track[name] = { rig, raws: plain(raws), step, off: offLists, applied, sequence: plain(seq), progress };
  }
  const vs = [[0.1, -0.2, -0.97], [0.3, 0.01, -0.95], [-0.5, 0.5, -0.7], [0, 0, -1]].map(unitDir);
  out.track.math = {
    rotate: vs.map((v) => T.rotate(v, [0.01, -0.03, 0.002])),
    angleBetween: vs.map((v) => vs.map((w) => T.angleBetween(v, w))),
    carryFade: [0, 1, 2, 3, 5, 8, 9, 12].map((n) => T.carryFade(n, { fadeStartFrames: 3, maxCarryFrames: 9 })),
    assign: Array.from(T.assign([[4, 1, 3], [2, 0, 5], [3, 2, 2]])),
    match: Array.from(T.matchDirections(vs, [vs[2], vs[0], [0.31, 0.0, -0.95]].map(unitDir), 0.05)),
    shared: plain(T.sharedMotion(vs.map((dir) => ({ dir })), [null, null, null, null], vs.map((v) => T.rotate(v, [0.002, 0.001, 0])), 0.05, 0.01, 1)),
    drawn: T.drawnPathIndices(readJSON('lenses/dgauss.50mm.json')),
  };
  return out;
}

// Walks two values side by side and returns the differences: {count, worst: {rel, at, a, b}, mismatches: [paths]}.
function compare(a, b, at, acc) {
  const num = (v) => (typeof v === 'string' && /^(NaN|-?Infinity)$/.test(v) ? Number(v) : v);
  a = num(a);
  b = num(b);
  if (typeof a === 'number' && typeof b === 'number') {
    acc.count++;
    if (Object.is(a, b) || (Number.isNaN(a) && Number.isNaN(b))) return;
    const rel = Math.abs(a - b) / Math.max(Math.abs(a), Math.abs(b));
    if (rel > acc.worst.rel) acc.worst = { rel, at, a, b };
    if (!(rel <= TOLERANCE)) acc.mismatches.push(`${at}: ${a} against ${b}`);
    return;
  }
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) acc.mismatches.push(`${at}: length ${a.length} against ${b.length}`);
    for (let i = 0; i < Math.min(a.length, b.length); i++) compare(a[i], b[i], `${at}[${i}]`, acc);
    return;
  }
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    for (const k of keys) {
      // sensor.focusPlane, which the inputs set to "paraxial", is a field the frozen documents lack.
      if (k === 'focusPlane' && at.endsWith('.sensor') && !(k in b)) continue;
      if (!(k in a) || !(k in b)) acc.mismatches.push(`${at}.${k}: present on one side only`);
      else compare(a[k], b[k], `${at}.${k}`, acc);
    }
    return;
  }
  if (a !== b) acc.mismatches.push(`${at}: ${JSON.stringify(a)} against ${JSON.stringify(b)}`);
}

test('the cutoff and tracking shims give the frozen JavaScript values', () => {
  const frozen = JSON.parse(readFileSync(join(ROOT, 'tests/fixtures/cutoff_track_js.json'), 'utf8'));
  const now = JSON.parse(JSON.stringify(compute()));
  for (const part of ['cutoff', 'track']) {
    const acc = { count: 0, worst: { rel: 0, at: '', a: 0, b: 0 }, mismatches: [] };
    compare(now[part], frozen[part], part, acc);
    console.log(`${part}: ${acc.count} numbers, largest relative difference ${acc.worst.rel.toExponential(2)}${acc.worst.at ? ` at ${acc.worst.at}` : ''}`);
    assert.deepEqual(acc.mismatches.slice(0, 20), [], `${acc.mismatches.length} differences in ${part}`);
  }
});
