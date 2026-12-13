// Field table probes computed elsewhere (as the probe workers do) agree with probes traced on first use, provisional fits fall back to the nearest bucket and the previous throughput, and draft settings take their defaults.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { normalizeRig } from '../core/rig.js';
import {
  createFieldTable, fieldContext, rigPaths, probeField, probeFieldGeometry, probeThroughput, rimLoss, rimLossAt, fitField, ledgerBlock, ledgerThroughput, FIELD_STEP_DEG,
} from '../core/cutoff.js';
import { traceRay, encounterSequence, mediumIndices } from '../core/trace.js';
import { draftSettings, DRAFT_DEFAULTS } from '../host/web/gpu/draft.js';

const raw = JSON.parse(readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8'));
const rig = normalizeRig(raw);
const { paths } = rigPaths(rig);
const ctx = fieldContext(rig);
const iris = ctx.irisRadius;
const tanOf = (k) => Math.tan((k * FIELD_STEP_DEG * Math.PI) / 180);

function sameFit(a, b, label) {
  if (a === null || b === null) {
    assert.equal(a, b, label);
    return;
  }
  for (const key of ['rLo', 'rHi', 'tHi', 'area', 'flux', 'landMin', 'landMax']) assert.equal(a[key], b[key], `${label} ${key}`);
}

// A copy of the rig whose coated surfaces all carry the single layer MgF2 preset.
function recoated() {
  const r = JSON.parse(JSON.stringify(raw));
  for (const s of r.lens.surfaces) if (s.type !== 'stop') s.coating = { type: 'preset', name: 'single-mgf2' };
  return normalizeRig(r);
}

test('traceRay with geometryOnly keeps position, direction, and stop UV and drops only the Fresnel factors', () => {
  const origin = [3, 1.5, ctx.startZ];
  const dir = [0.05, 0.01, 1];
  for (const path of paths.slice(0, 12)) {
    const full = traceRay(rig.lens, origin, dir, 550, path);
    const geo = traceRay(rig.lens, origin, dir, 550, path, { geometryOnly: true });
    assert.equal(geo.alive, full.alive);
    if (!full.alive) continue;
    assert.deepEqual(geo.pos, full.pos);
    assert.deepEqual(geo.dir, full.dir);
    assert.deepEqual(geo.stopUV, full.stopUV);
    assert.equal(geo.throughput, 1);
  }
});

test('a table filled by insert gives the same fits as a table that traces on first use', () => {
  const reference = createFieldTable(rig.lens, paths, ctx);
  const filled = createFieldTable(rig.lens, paths, ctx, { sync: () => false, throughputKey: 'a' });
  for (const k of [0, 7, 15]) {
    for (let i = 0; i < paths.length; i++) {
      const probe = probeFieldGeometry(rig.lens, paths[i], ctx, tanOf(k));
      filled.insert(k, i, probe, probeThroughput(rig.lens, paths[i], ctx, probe), 'a');
      assert.equal(filled.missing(k, i), null);
    }
  }
  filled.provisionalCount = 0;
  for (const k of [0, 7, 15]) for (let i = 0; i < paths.length; i++) sameFit(filled.fit(k, i, iris), reference.fit(k, i, iris), `bucket ${k} path ${i}`);
  assert.equal(filled.provisionalCount, 0);
});

test('probeField returns the geometry probe with the throughput of its fine samples', () => {
  const probe = probeField(rig.lens, paths[3], ctx, tanOf(4));
  const geo = probeFieldGeometry(rig.lens, paths[3], ctx, tanOf(4));
  assert.deepEqual(Array.from(probe.fine.alive), Array.from(geo.fine.alive));
  assert.deepEqual(Array.from(probe.fine.throughput), Array.from(probeThroughput(rig.lens, paths[3], ctx, geo)));
});

test('a missing bucket is answered from the nearest probed bucket and counted as provisional', () => {
  const table = createFieldTable(rig.lens, paths, ctx, { sync: (i) => i === 0, throughputKey: 'a' });
  const probe = probeFieldGeometry(rig.lens, paths[5], ctx, tanOf(3));
  table.insert(3, 5, probe, probeThroughput(rig.lens, paths[5], ctx, probe), 'a');
  table.provisionalCount = 0;
  sameFit(table.fit(6, 5, iris), table.fit(3, 5, iris), 'stand in');
  assert.equal(table.provisionalCount, 1);
  assert.equal(table.fit(6, 9, iris), null, 'a path with no probe anywhere is not placed');
  table.provisionalCount = 0;
  assert.ok(table.fit(6, 0, iris), 'the direct path is traced on first use');
  assert.equal(table.provisionalCount, 0);
});

test('a coating change keeps the geometry, uses the previous throughput until the new one arrives, and then matches a fresh table', () => {
  const coated = recoated();
  const table = createFieldTable(rig.lens, paths, ctx, { sync: () => false, throughputKey: 'a' });
  const k = 5;
  for (let i = 0; i < paths.length; i++) {
    const probe = probeFieldGeometry(rig.lens, paths[i], ctx, tanOf(k));
    table.insert(k, i, probe, probeThroughput(rig.lens, paths[i], ctx, probe), 'a');
  }
  const before = paths.map((_, i) => table.fit(k, i, iris));
  table.setThroughput('b', coated.lens);
  table.provisionalCount = 0;
  for (let i = 0; i < paths.length; i++) {
    assert.equal(table.missing(k, i), 'throughput');
    sameFit(table.fit(k, i, iris), before[i], `provisional path ${i}`);
  }
  assert.ok(table.provisionalCount > 0);
  for (let i = 0; i < paths.length; i++) table.insert(k, i, null, probeThroughput(coated.lens, paths[i], ctx, table.geometryProbe(k, i)), 'b');
  const fresh = createFieldTable(coated.lens, paths, ctx);
  let changed = 0;
  for (let i = 0; i < paths.length; i++) {
    const a = table.fit(k, i, iris);
    const b = fresh.fit(k, i, iris);
    sameFit(a, b, `recoated path ${i}`);
    if (a && before[i] && a.flux !== before[i].flux) changed++;
  }
  assert.ok(changed > 0, 'the coating changes the throughput of some ghost');
  table.setThroughput('a', rig.lens);
  for (let i = 0; i < paths.length; i++) assert.equal(table.missing(k, i), null, 'the first throughput state is kept');
});

// The draft rig itself is made by lensed_pack::draft (engine/lensed-pack/src/draft.rs, with its tests) in both engines.
test('draft settings take the default for a missing or invalid field', () => {
  assert.deepEqual(draftSettings({ mode: 'bad', gridSize: 1, resolution: 2, ghostScale: 0 }), { ...DRAFT_DEFAULTS });
  assert.deepEqual(draftSettings(null), { ...DRAFT_DEFAULTS });
});

// Rim loss ledger of the direct path by brute force: a 400 by 200 grid over the probed window, geometry only, counted as rimLoss counts it.
function bruteLedger(lens, tan, irisRadius, block) {
  const seq = encounterSequence(lens, null);
  const opts = { media: mediumIndices(lens, ctx.lambdaNm), sequence: seq, geometryOnly: true };
  const c = block;
  const nr = 400;
  const nt = 200;
  const dr = (c.r1 - c.r0) / nr;
  const dt = (c.t1 - c.t0) / nt;
  const back = ctx.startZ - ctx.entranceZ;
  const out = new Float64Array(seq.length);
  let blocked = 0;
  for (let j = 0; j < nt; j++) {
    for (let i = 0; i < nr; i++) {
      const res = traceRay(lens, [c.r0 + (i + 0.5) * dr + back * tan, c.t0 + (j + 0.5) * dt, ctx.startZ], [tan, 0, 1], ctx.lambdaNm, null, opts);
      if (res.stopUV && Math.hypot(res.stopUV[0], res.stopUV[1]) > irisRadius) blocked += 2 * dr * dt;
      else if (res.rim >= 1) out[res.rim] += 2 * dr * dt;
    }
  }
  return { encounters: out, iris: blocked };
}

test('the direct path rim loss ledger agrees with a dense brute force trace, wide open and at f/4', () => {
  for (const fNumber of [null, 4]) {
    const r = fNumber ? normalizeRig({ ...raw, iris: { ...raw.iris, fNumber } }) : rig;
    const c = fieldContext(r);
    const axis = fitField(probeFieldGeometry(r.lens, null, c, 0), c.irisRadius, null);
    for (const deg of [10, 20]) {
      const tan = Math.tan((deg * Math.PI) / 180);
      const probe = probeFieldGeometry(r.lens, null, c, tan);
      const block = ledgerBlock(r.lens, c, tan);
      const got = rimLoss(probe, c.irisRadius, null, block);
      const want = bruteLedger(r.lens, tan, c.irisRadius, block);
      // Each rim agrees within 0.6 percent of the pupil flux plus 10 percent of its own value, and the iris within 2 percent.
      got.encounters.forEach((v, e) => {
        const w = want.encounters[e];
        const label = `f/${fNumber || r.iris.fNumber} ${deg} deg encounter ${e}`;
        assert.ok(Math.abs(v - w) <= 0.006 * axis.area + 0.1 * w, `${label}: ${v / axis.area} against ${w / axis.area}`);
      });
      assert.ok(Math.abs(got.iris - want.iris) <= 0.02 * Math.max(want.iris, axis.area), `f/${fNumber} ${deg} deg iris ${got.iris} against ${want.iris}`);
    }
  }
});

test('the rim loss ledger weights by throughput, leaves the probe throughput alone, and is the same from inserted probes', () => {
  const tan = tanOf(14);
  for (const path of paths.slice(0, 8)) {
    const probe = probeFieldGeometry(rig.lens, path, ctx, tan);
    const block = path ? null : ledgerBlock(rig.lens, ctx, tan);
    const tp = ledgerThroughput(rig.lens, path, ctx, probe, block);
    const nf = path && !probe.empty ? probe.fine.alive.length : 0;
    assert.equal(tp.length, 2 * (nf + (block || probe.coarse).rim.length));
    const geo = rimLoss(probe, iris, null, block);
    const lit = rimLoss(probe, iris, tp, block);
    lit.encounters.forEach((v, e) => assert.ok(v <= geo.encounters[e] + 1e-12, `encounter ${e}: weighted ${v} above geometric ${geo.encounters[e]}`));
    if (!probe.empty) assert.equal(probeThroughput(rig.lens, path, ctx, probe).length, probe.fine.alive.length, 'the probe throughput covers the fine samples only');
  }
  const traced = createFieldTable(rig.lens, paths, ctx);
  const filled = createFieldTable(rig.lens, paths, ctx, { sync: (i) => i === 0 });
  for (let i = 1; i < paths.length; i += 9) {
    assert.equal(filled.rimLoss(14, i, iris), null, 'a ghost whose probe has not arrived has no ledger');
    const probe = probeFieldGeometry(rig.lens, paths[i], ctx, tan);
    filled.insert(14, i, probe, probeThroughput(rig.lens, paths[i], ctx, probe), '');
    assert.deepEqual(filled.rimLoss(14, i, iris), traced.rimLoss(14, i, iris), `path ${i}`);
  }
  const dir = [Math.sin(0.25), 0, -Math.cos(0.25)];
  const at = rimLossAt(traced, dir, { irisRadius: iris, pathIndices: [0] });
  assert.ok(at.complete && at.direct.some((v) => v > 0.01), 'the direct path loses light at the rims at 14 degrees');
  assert.ok(at.ghosts.every((v) => v === 0), 'no ghost was listed');
});
