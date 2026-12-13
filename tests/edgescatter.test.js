// Diffuse edge and wall scatter (lens.edgeFinish, core/edgescatter.js): docs/schema/edgefinish.md.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { edgeScatterSplats, groundReflectance, finishReflectance, lambertDirection, splatDensity, SPLAT_CUT_SIGMA, edgeScatterActive, frameFraction, kthNeighborDistances, sampleSigmas, erf } from '../core/edgescatter.js';
import { normalizeRig, validateRig, barrelGain } from '../core/rig.js';
import { isWallGhostId, wallGhostId } from '../core/ghosts.js';
import { panelRows, sumLayerNames, cachedStages } from '../host/web/gpu/artifacts/registry.js';
import { readJSON } from './fixtures/helpers.js';

const source = (deg, radiance = 300) => {
  const a = (deg * Math.PI) / 180;
  return { dir: [Math.sin(a), 0, -Math.cos(a)], radiance: [radiance, radiance, radiance], angularRadius: 0.0035 };
};

test('edge finishes: ground is the diffuse internal reflectance of the medium, inked and anodized are fixed', () => {
  assert.ok(Math.abs(groundReflectance(1.5) - 0.596) < 0.002);
  assert.equal(groundReflectance(1), 0);
  assert.ok(groundReflectance(1.8) > groundReflectance(1.5));
  assert.equal(finishReflectance('inked', 1.5), 0.1);
  assert.equal(finishReflectance('anodized', 1), 0.05);
  assert.equal(finishReflectance('none', 1.5), 0);
});

test('edge scatter: the cosine weighted directions that meet a disk on the normal carry its configuration factor a^2 / (a^2 + h^2)', () => {
  for (const [a, h] of [[1, 1], [3, 1], [1000, 1]]) {
    const m = 4096;
    let hits = 0;
    for (let k = 0; k < m; k++) {
      const d = lambertDirection([0, 0, 1], k, m, 0.3);
      const t = h / d[2];
      if (Math.hypot(t * d[0], t * d[1]) <= a) hits++;
    }
    const want = (a * a) / (a * a + h * h);
    assert.ok(Math.abs(hits / m - want) < 0.01 * want, `${a} ${h}: ${hits / m} against ${want}`);
  }
  // About a radial normal, half the directions travel toward +z.
  let ahead = 0;
  for (let k = 0; k < 4096; k++) if (lambertDirection([-1, 0, 0], k, 4096, 0.1)[2] > 0) ahead++;
  assert.ok(Math.abs(ahead / 4096 - 0.5) < 0.01);
});

test('edge scatter: a splat integrates to its rgb', () => {
  const sigma = 0.07;
  const step = sigma / 12;
  let sum = 0;
  for (let x = -SPLAT_CUT_SIGMA * sigma; x <= SPLAT_CUT_SIGMA * sigma; x += step) {
    for (let y = -SPLAT_CUT_SIGMA * sigma; y <= SPLAT_CUT_SIGMA * sigma; y += step) sum += splatDensity(x, y, sigma) * step * step;
  }
  assert.ok(Math.abs(sum - 1) < 0.005, String(sum));
});

test('edge scatter: the k-th nearest neighbor distances match a brute force search, in any order of the points', () => {
  let seed = 7;
  const rand = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
  const points = Array.from({ length: 700 }, (_, i) => (i < 600 ? { x: 10 * rand() - 5, y: 4 * rand() } : { x: 30 + rand(), y: -20 + 0.01 * rand() }));
  for (const k of [1, 3, 8]) {
    const d = kthNeighborDistances(points, k);
    points.forEach((p, i) => {
      const all = points.filter((_, j) => j !== i).map((q) => Math.hypot(q.x - p.x, q.y - p.y)).sort((a, b) => a - b);
      assert.ok(Math.abs(d[i] - all[k - 1]) < 1e-12, `${k} ${i}: ${d[i]} against ${all[k - 1]}`);
    });
    const reversed = kthNeighborDistances([...points].reverse(), k).reverse();
    reversed.forEach((v, i) => assert.equal(v, d[i]));
  }
});

test('edge scatter: a footprint covers the k nearest samples of its own wavelength, and the frame takes the part of it inside', () => {
  // A square lattice of spacing 0.1 mm in two wavelengths: the 4th nearest neighbor of an inner point is at 0.1 mm, so the variance is 0.1^2 times 2 / 2.
  const samples = [];
  for (let j = 0; j < 40; j++) for (let i = 0; i < 40; i++) samples.push({ x: 0.1 * i, y: 0.1 * j, wi: (i + j) % 2 });
  const sig = sampleSigmas(samples, 4, 0);
  const middle = sig[20 * 40 + 20];
  assert.ok(Math.abs(middle * middle - 0.1 * 0.1) < 1e-12);
  assert.ok(Math.abs(sampleSigmas(samples, 4, 0.0004)[20 * 40 + 20] ** 2 - 0.0104) < 1e-12);
  assert.equal(sampleSigmas(samples.slice(0, 1), 4, 0.0004)[0], 0.02);
  // A sample's ray differential footprint is its least: a lone sample takes it, and a wide one wins over the nearest neighbor estimate.
  assert.ok(Math.abs(sampleSigmas([{ x: 0, y: 0, wi: 0, variance: 4 }], 4, 0.0004)[0] ** 2 - 4.0004) < 1e-12);
  const wide = samples.map((p, i) => (i === 20 * 40 + 20 ? { ...p, variance: 1 } : p));
  assert.ok(Math.abs(sampleSigmas(wide, 4, 0)[20 * 40 + 20] ** 2 - 1) < 1e-12);
  assert.ok(Math.abs(sampleSigmas(wide, 4, 0)[20 * 40 + 21] ** 2 - 0.01) < 1e-12);
  assert.ok(Math.abs(erf(0.5) - 0.5204998778) < 2e-7);
  assert.equal(frameFraction(0, 0, 0.1, 18, 12), 1);
  assert.ok(Math.abs(frameFraction(18, 0, 0.1, 18, 12) - 0.5) < 1e-6);
  assert.ok(Math.abs(frameFraction(18, 12, 0.1, 18, 12) - 0.25) < 1e-6);
  assert.equal(frameFraction(19, 0, 0.1, 18, 12), 0);
});

test('edge scatter: off by default, and every accounting stage holds no more than the one before', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  assert.equal(edgeScatterActive(normalizeRig(raw)), false);
  assert.equal(edgeScatterSplats(raw, [source(15)]).splats.length, 0);
  raw.lens.edgeFinish = 'anodized';
  const { splats, accounting: a } = edgeScatterSplats(raw, [source(15)]);
  assert.ok(splats.length > 0);
  for (let c = 0; c < 3; c++) {
    assert.ok(a.ledger[c] > 0);
    assert.ok(Math.abs(a.redistributed[c] - 0.05 * a.ledger[c]) < 1e-9 * a.ledger[c]);
    assert.ok(a.sampled[c] <= a.redistributed[c] * (1 + 1e-9));
    assert.ok(a.landed[c] <= a.sampled[c] * (1 + 1e-9));
    assert.ok(a.inFrame[c] <= a.landed[c] * (1 + 1e-9));
  }
  // The in frame flux is the part of every footprint inside the frame.
  const rig = normalizeRig(raw);
  const total = [0, 0, 0];
  for (const s of splats) for (let c = 0; c < 3; c++) total[c] += s.rgb[c] * frameFraction(s.x, s.y, s.sigma, rig.sensor.width / 2, rig.sensor.height / 2);
  for (let c = 0; c < 3; c++) assert.ok(Math.abs(total[c] - a.inFrame[c]) < 1e-9 * a.inFrame[c]);
  // The scatter scales with the finish reflectance and with the source radiance.
  raw.lens.edgeFinish = 'inked';
  const inked = edgeScatterSplats(raw, [source(15)]).accounting;
  assert.ok(Math.abs(inked.inFrame[1] / a.inFrame[1] - 2) < 1e-6);
  const dim = edgeScatterSplats(raw, [source(15, 30)]).accounting;
  assert.ok(Math.abs(dim.inFrame[1] / inked.inFrame[1] - 0.1) < 1e-6);
});

test('edge scatter: validation of the finishes and the sample settings', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  const bad = (patch) => validateRig({ ...raw, ...patch }).errors.join('; ');
  assert.match(bad({ lens: { ...raw.lens, edgeFinish: 'chrome' } }), /lens.edgeFinish/);
  const surfaces = raw.lens.surfaces.map((s, k) => (k === 2 ? { ...s, edgeFinish: 'x' } : s));
  assert.match(bad({ lens: { ...raw.lens, surfaces } }), /edgeFinish/);
  assert.match(bad({ edgeScatter: { pupilSamples: 1, maxSamples: 0, splatPixels: 0 } }), /edgeScatter/);
  assert.match(bad({ lens: { ...raw.lens, walls: [{ radiusMm: 27, zStartMm: 33, zEndMm: 60, finish: 'gold' }] } }), /finish/);
  assert.equal(validateRig({ ...raw, lens: { ...raw.lens, edgeFinish: 'ground' } }).ok, true);
});

test('edge scatter: a sample that lands alone among samples that miss spreads over its own patch, not a dot', () => {
  // The Canon K35 rehoused by TLS 55 lookalike with ground rims and a lamp 94 mm in front of the lens: the scattered light of its rims almost never reaches the sensor, and a sample that does is drawn over the patch its directions cover.
  const rig = readJSON('lenses/lookalike/canon-k35-rehoused-by-tls/canon-k35-rehoused-by-tls.55mm.json');
  rig.lens.edgeFinish = 'ground';
  const dir = [-0.3, 0.12, -1];
  const l = Math.hypot(...dir);
  const { splats } = edgeScatterSplats(rig, [{ dir: dir.map((x) => x / l), distanceMm: 94, radiance: [20000, 15000, 9000], angularRadius: 0.0096 }]);
  const floor = 4 * 36 / 1920;
  assert.ok(splats.length > 0, 'no sample reached the sensor');
  for (const s of splats) assert.ok(s.sigma > 3 * floor, `sigma ${s.sigma} mm against the ${floor} mm floor`);
});

test('the barrel and edge scatter layers: gains default to 1, validation, and the registry rows', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  const n = normalizeRig({ ...raw, lens: { ...raw.lens, barrel: { enabled: true } } });
  assert.equal(n.lens.barrel.gain, 1);
  assert.equal(n.edgeScatter.gain, 1);
  assert.equal(barrelGain(n.lens), 1);
  assert.equal(barrelGain(normalizeRig({ ...raw, lens: { ...raw.lens, barrel: { enabled: true, gain: 3 } } }).lens), 3);
  // A wall list with no lens.barrel draws at gain 1.
  assert.equal(barrelGain(normalizeRig({ ...raw, lens: { ...raw.lens, walls: [{ radiusMm: 27, zStartMm: 33, zEndMm: 60 }] } }).lens), 1);
  const bad = (patch) => validateRig({ ...raw, ...patch }).errors.join('; ');
  assert.match(bad({ lens: { ...raw.lens, barrel: { enabled: true, gain: -1 } } }), /lens.barrel.gain/);
  assert.match(bad({ edgeScatter: { gain: -1 } }), /edgeScatter.gain/);
  assert.ok(isWallGhostId(wallGhostId(2)) && isWallGhostId(wallGhostId(2, -1)) && !isWallGhostId('2-4') && !isWallGhostId('s-3') && !isWallGhostId('f-2'));
  const rows = panelRows().map((r) => r.key);
  assert.deepEqual(rows.slice(rows.indexOf('ghosts'), rows.indexOf('ghosts') + 2), ['ghosts', 'barrel']);
  assert.deepEqual(rows.slice(rows.indexOf('contamination'), rows.indexOf('contamination') + 2), ['contamination', 'edgeScatter']);
  for (const k of ['barrel', 'edgeScatter']) assert.ok(sumLayerNames().includes(k), k);
  assert.ok(cachedStages('post').includes('edgeScatter'));
  // The barrel layer is kept in the cached ghosts layer, so it is no cache stage of its own.
  assert.ok(!cachedStages().includes('barrel'));
});

test('edgeScatter.gain scales every splat and leaves the accounting alone', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  raw.lens.edgeFinish = 'ground';
  const a = normalizeRig(raw);
  const b = normalizeRig({ ...raw, edgeScatter: { gain: 2 } });
  assert.equal(b.edgeScatter.gain, 2);
  // The core splats carry no gain; the hosts multiply it in when they upload them (lensed-pack stages/edge_scatter.rs).
  const sa = edgeScatterSplats(a, [source(12)]);
  const sb = edgeScatterSplats(b, [source(12)]);
  assert.ok(sa.splats.length > 0);
  assert.deepEqual(sb.splats, sa.splats);
});

test('edgeScatter.enabled switches edge scatter off whatever the finishes say', () => {
  const rig = readJSON('lenses/dgauss.50mm.json');
  rig.lens.edgeFinish = 'ground';
  assert.equal(edgeScatterActive(normalizeRig(rig)), true);
  rig.edgeScatter = { ...(rig.edgeScatter || {}), enabled: false };
  assert.equal(edgeScatterActive(normalizeRig(rig)), false);
  assert.equal(normalizeRig(rig).lens.edgeFinish, 'ground');
});
