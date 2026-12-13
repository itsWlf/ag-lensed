import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig, validateRig, defaultRig, AUTO_FOCUS_LAMBDA_NM } from '../core/rig.js';
import { buildPsfAtlas, applyPsf, kernelMoments, psfSymmetry, besselJ1, toHalfBits, fromHalfBits, psfAtlasKey, FOCUS_INFINITY_MM } from '../core/psf.js';
import { paraxialSegment, lensSqueeze } from '../core/sensor.js';
import { mediumIndices } from '../core/trace.js';
import { irisEdgeRadius, irisScaleOf } from '../core/starburst.js';
import { readJSON } from './fixtures/helpers.js';

// Moments of channel c of node (i, j).
const moments = (a, i, j, c = 1) => kernelMoments(a.kernels, ((j * a.fieldCols + i) * 3 + c) * a.size * a.size, a.size);

// Moments of channel c of node (i, j) along the unit pixel direction (ec, er) and the direction across it.
function rotatedMoments(a, i, j, ec, er, c = 1) {
  const o = ((j * a.fieldCols + i) * 3 + c) * a.size * a.size;
  const R = a.radius;
  let s = 0;
  let mu = 0;
  let mv = 0;
  for (let r = 0; r < a.size; r++) {
    for (let q = 0; q < a.size; q++) {
      const w = a.kernels[o + r * a.size + q];
      s += w;
      mu += w * ((q - R) * ec + (r - R) * er);
      mv += w * (-(q - R) * er + (r - R) * ec);
    }
  }
  mu /= s;
  mv /= s;
  let vu = 0;
  let vv = 0;
  let su = 0;
  let sv = 0;
  for (let r = 0; r < a.size; r++) {
    for (let q = 0; q < a.size; q++) {
      const w = a.kernels[o + r * a.size + q] / s;
      const u = (q - R) * ec + (r - R) * er - mu;
      const v = -(q - R) * er + (r - R) * ec - mv;
      vu += w * u * u;
      vv += w * v * v;
      su += w * u * u * u;
      sv += w * v * v * v;
    }
  }
  return { meanU: mu, meanV: mv, varU: vu, varV: vv, skewU: su, skewV: sv };
}

function rigWith(path, patch) {
  const raw = readJSON(path);
  patch(raw);
  return normalizeRig(raw);
}

test('lensBlur defaults validate and invalid values are rejected with the field named', () => {
  const n = normalizeRig(defaultRig());
  assert.deepEqual(n.lensBlur, { enabled: false, mix: 1, fieldSamples: [9, 7], pupilSamples: 64, maxRadiusPx: 16, diffraction: true, edge: 'repeat' });
  const cases = [
    [{ mix: 2 }, /lensBlur\.mix/],
    [{ fieldSamples: [1, 7] }, /lensBlur\.fieldSamples/],
    [{ fieldSamples: [9] }, /lensBlur\.fieldSamples/],
    [{ pupilSamples: 4 }, /lensBlur\.pupilSamples/],
    [{ maxRadiusPx: 23 }, /lensBlur\.maxRadiusPx/],
    [{ diffraction: 'yes' }, /lensBlur\.diffraction/],
    [{ enabled: 1 }, /lensBlur\.enabled/],
    [{ edge: 'clamp' }, /lensBlur\.edge/],
  ];
  for (const [lb, re] of cases) {
    const r = defaultRig();
    r.lensBlur = { ...r.lensBlur, ...lb };
    const v = validateRig(r);
    assert.equal(v.ok, false);
    assert.ok(v.errors.some((e) => re.test(e)), `${JSON.stringify(lb)}: ${v.errors.join('; ')}`);
  }
});

test('besselJ1 matches tabulated values and float16 rounding round trips', () => {
  // Abramowitz and Stegun table 9.1.
  for (const [x, j] of [[1, 0.4400505857], [2, 0.5767248078], [5, -0.3275791376], [10, 0.0434727462]]) {
    assert.ok(Math.abs(besselJ1(x) - j) < 1e-7, `J1(${x})`);
  }
  for (const v of [1, 0.5, 1 / 3, 6.1e-5, 1e-6, 0, 65504]) {
    const back = fromHalfBits(toHalfBits(v));
    assert.ok(Math.abs(back - v) <= Math.abs(v) * 2 ** -11 + 2 ** -25, `${v} -> ${back}`);
  }
  assert.equal(toHalfBits(1), 0x3c00);
  assert.equal(toHalfBits(-2), 0xc000);
});

test('a perfect lens gives a delta PSF on axis', () => {
  // A single ellipsoid from air into glass with conic -1 / n^2 images an axial point at infinity without aberration inside the glass (Descartes; Born and Wolf, Principles of Optics, section 4.2.3).
  const n = 1.5;
  const rig = normalizeRig({
    lens: { surfaces: [
      { type: 'stop', radius: 0, thickness: 1, glass: 'air', semiDiameter: 6 },
      { type: 'asphere', radius: 20, conic: -1 / (n * n), thickness: 0, glass: { n, v: 1e9 }, semiDiameter: 8 },
    ] },
    iris: { blades: 0, fNumber: 2.5, rotation: 0, roundness: 1 },
    sensor: { width: 4, height: 3, cols: 64, rows: 48, focusDistanceMm: 1e16 },
    lensBlur: { pupilSamples: 48, diffraction: false },
  });
  const a = buildPsfAtlas(rig);
  const area = a.size * a.size;
  const o = (3 * a.fieldCols + 4) * 3 * area;
  for (let c = 0; c < 3; c++) {
    assert.ok(a.kernels[o + c * area + a.radius * a.size + a.radius] > 0.999, `channel ${c} center weight`);
    assert.ok(moments(a, 4, 3, c).rms < 0.01);
  }
  // Off axis the same surface has coma, so the corner is not a delta.
  assert.ok(moments(a, 8, 6).rms > 0.1);
});

test('a stopped down lens gives kernels centered on the STMap chief ray, so distortion is not counted twice', () => {
  // One wavelength at 550 nm, so the green channel holds only the 550 nm spot, binned relative to the 550 nm chief ray the STMap uses.
  const a = buildPsfAtlas(rigWith('lenses/dgauss.50mm.json', (r) => {
    r.iris.fNumber = 64;
    r.render = { wavelengths: 1 };
    r.lensBlur = { pupilSamples: 32, diffraction: false };
  }));
  for (const node of a.nodes) {
    const m = moments(a, node.i, node.j);
    assert.ok(Math.hypot(m.meanCol, m.meanRow) < 0.1, `node ${node.i}, ${node.j} centroid ${m.meanCol}, ${m.meanRow}`);
    assert.ok(node.rmsPx[1] < 0.3, `node ${node.i}, ${node.j} rms ${node.rmsPx[1]}`);
  }
});

test('every kernel sums to 1 and the CPU pass conserves energy away from the frame edge', () => {
  const a = buildPsfAtlas(rigWith('lenses/dgauss.50mm.json', (r) => {
    r.sensor.cols = 96;
    r.sensor.rows = 64;
    r.lensBlur = { pupilSamples: 32, diffraction: true };
  }));
  const area = a.size * a.size;
  const nodeCount = a.fieldCols * a.fieldRows;
  for (let n = 0; n < nodeCount; n++) {
    for (let c = 0; c < 3; c++) {
      let s = 0;
      let h = 0;
      for (let t = 0; t < area; t++) s += a.kernels[(n * 3 + c) * area + t];
      for (let t = 0; t < a.tapCount; t++) h += a.weights[(t * nodeCount + n) * 4 + c];
      assert.ok(Math.abs(s - 1) < 1e-12, `node ${n} channel ${c} sum ${s}`);
      assert.ok(Math.abs(h - 1) < 1e-3, `node ${n} channel ${c} float16 sum ${h}`);
    }
  }
  const { cols, rows } = a;
  const data = new Float32Array(cols * rows * 3);
  let seed = 7;
  const rand = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
  const m = a.radius + 1;
  for (let r = m; r < rows - m; r++) for (let c = m; c < cols - m; c++) for (let k = 0; k < 3; k++) data[(r * cols + c) * 3 + k] = rand() < 0.1 ? 10 * rand() : rand();
  const out = applyPsf({ width: cols, height: rows, data }, a);
  for (let k = 0; k < 3; k++) {
    let si = 0;
    let so = 0;
    for (let i = k; i < data.length; i += 3) {
      si += data[i];
      so += out.data[i];
    }
    assert.ok(Math.abs(so / si - 1) < 1e-3, `channel ${k}: ${so / si}`);
  }
  // mix 0 returns the source.
  const same = applyPsf({ width: cols, height: rows, data }, a, 0);
  assert.deepEqual(same.data, data);
});

test('edge black darkens the frame border of a flat image and edge repeat keeps it', () => {
  const a = buildPsfAtlas(rigWith('lenses/dgauss.50mm.json', (r) => {
    r.sensor.cols = 384;
    r.sensor.rows = 256;
    r.lensBlur = { pupilSamples: 32, diffraction: false };
  }));
  assert.equal(a.edge, 'repeat');
  assert.ok(a.radius >= 3, `radius ${a.radius}`);
  const { cols, rows } = a;
  const data = new Float32Array(cols * rows * 3).fill(1);
  const black = applyPsf({ width: cols, height: rows, data }, a, 1, 'black');
  const repeat = applyPsf({ width: cols, height: rows, data }, a);
  const at = (img, c, r) => img.data[(r * cols + c) * 3 + 1];
  const mid = at(repeat, cols >> 1, rows >> 1);
  for (const [c, r] of [[0, 0], [cols - 1, 0], [0, rows >> 1], [cols >> 1, rows - 1], [cols - 1, rows - 1]]) {
    assert.ok(Math.abs(at(repeat, c, r) / mid - 1) < 0.02, `repeat at ${c}, ${r}: ${at(repeat, c, r)} against ${mid}`);
    assert.ok(at(black, c, r) < 0.9 * mid, `black at ${c}, ${r}: ${at(black, c, r)} against ${mid}`);
  }
  // Away from the border the two edges agree.
  assert.equal(at(black, cols >> 1, rows >> 1), mid);
});

test('mirrored nodes match traced nodes', () => {
  const rig = rigWith('lenses/dgauss.50mm.json', (r) => {
    r.sensor.cols = 192;
    r.sensor.rows = 128;
    r.lensBlur = { pupilSamples: 32, diffraction: false, fieldSamples: [5, 4] };
  });
  assert.deepEqual(psfSymmetry(rig), { mirrorX: true, mirrorY: true });
  const a = buildPsfAtlas(rig);
  const b = buildPsfAtlas(rig, { symmetry: false });
  assert.equal(a.tracedNodes, 6);
  assert.equal(b.tracedNodes, 20);
  for (const n of a.nodes) {
    assert.ok(Math.abs(n.rmsPx[1] - b.nodes[n.j * 5 + n.i].rmsPx[1]) < 0.02 * (1 + n.rmsPx[1]), `node ${n.i}, ${n.j}`);
  }
  // A nine blade iris is not mirror symmetric across x = 0.
  const mp = normalizeRig(readJSON('lenses/masterprime-2004.50mm.json'));
  assert.deepEqual(psfSymmetry(mp), { mirrorX: false, mirrorY: true });
});

test('the Master Prime 50 blurs less at f/8 than at f/1.3, and diffraction widens it again at f/22', () => {
  const at = (f, diffraction) => buildPsfAtlas(rigWith('lenses/masterprime-2004.50mm.json', (r) => {
    r.iris.fNumber = f;
    r.lensBlur = { pupilSamples: 32, diffraction, fieldSamples: [3, 3] };
  }));
  const wide = at(1.3, false);
  const stopped = at(8, false);
  const f22 = at(22, false);
  const stopped8d = at(8, true);
  const f22d = at(22, true);
  for (const [i, j] of [[1, 1], [2, 2]]) {
    for (let c = 0; c < 3; c++) {
      assert.ok(moments(stopped, i, j, c).rms < moments(wide, i, j, c).rms, `node ${i}, ${j} channel ${c}`);
      assert.ok(moments(f22, i, j, c).rms <= moments(stopped, i, j, c).rms + 1e-9, `geometric f/22 node ${i}, ${j} channel ${c}`);
    }
  }
  assert.ok(moments(f22d, 1, 1).rms > moments(stopped8d, 1, 1).rms, 'diffraction at f/22 exceeds f/8 on axis');
  assert.ok(moments(stopped8d, 1, 1).rms > moments(stopped, 1, 1).rms, 'diffraction widens the f/8 kernel');
});

test('the edge and corner PSFs of a fast double Gauss show coma along the radius and astigmatism', () => {
  const a = buildPsfAtlas(rigWith('lenses/dgauss.50mm.json', (r) => {
    r.lensBlur = { pupilSamples: 64, diffraction: false };
  }));
  // Right edge on the horizontal midline: the meridional plane is the row through the center, so the kernel is symmetric across it.
  const edge = moments(a, 8, 3);
  assert.ok(Math.abs(edge.skewRow) < 1e-6 && Math.abs(edge.meanRow) < 1e-9, 'symmetric across the meridional plane');
  assert.ok(Math.abs(edge.skewCol) > 0.5, `coma along the radius, skew ${edge.skewCol}`);
  assert.ok(Math.abs(edge.meanCol) > 0.3, `comatic shift along the radius, ${edge.meanCol}`);
  assert.ok(edge.varRow / edge.varCol > 2 || edge.varCol / edge.varRow > 2, `astigmatism, variances ${edge.varCol}, ${edge.varRow}`);
  // On axis the kernel is round.
  const center = moments(a, 4, 3);
  assert.ok(Math.abs(center.varCol / center.varRow - 1) < 0.02);
  // Corner of a square sensor with a round iris: the meridional plane is the diagonal, so the kernel is symmetric under swapping columns and rows, and coma lies along the diagonal.
  const sq = buildPsfAtlas(rigWith('lenses/dgauss.50mm.json', (r) => {
    r.iris.blades = 0;
    r.sensor = { ...r.sensor, width: 30, height: 30, cols: 960, rows: 960 };
    r.lensBlur = { pupilSamples: 64, diffraction: false, fieldSamples: [3, 3] };
  }));
  const area = sq.size * sq.size;
  const o = (8 * 3 + 1) * area;
  let asym = 0;
  let peak = 0;
  for (let r = 0; r < sq.size; r++) {
    for (let q = 0; q < sq.size; q++) {
      asym = Math.max(asym, Math.abs(sq.kernels[o + r * sq.size + q] - sq.kernels[o + q * sq.size + r]));
      peak = Math.max(peak, sq.kernels[o + r * sq.size + q]);
    }
  }
  assert.ok(asym < 0.02 * peak, `corner asymmetry across the diagonal ${asym} of peak ${peak}`);
  const corner = rotatedMoments(sq, 2, 2, Math.SQRT1_2, Math.SQRT1_2);
  // Standardized third moment (skewness) along and across the diagonal.
  const gammaU = corner.skewU / corner.varU ** 1.5;
  const gammaV = corner.skewV / corner.varV ** 1.5;
  assert.ok(Math.abs(gammaU) > 0.2 && Math.abs(gammaU) > 20 * Math.abs(gammaV), `corner skewness along ${gammaU}, across ${gammaV}`);
  assert.ok(corner.varU / corner.varV > 1.5 || corner.varV / corner.varU > 1.5, `corner astigmatism ${corner.varU}, ${corner.varV}`);
});

// The rig of a lens file focused at `focusMm` by its sensor plane or its moving groups, then held there with the object point moved to `pointMm` in front of the first vertex.
function defocusedRig(path, focusMm, pointMm, patch) {
  const focused = rigWith(path, (r) => {
    patch(r);
    r.sensor.z = 'auto';
    r.sensor.focusDistanceMm = focusMm;
  });
  const held = structuredClone(focused);
  delete held.lens.focus;
  held.sensor.focusDistanceMm = pointMm;
  return normalizeRig(held);
}

// The standard deviation in pixels, across and down, of the geometric blur of an axial point `pointMm` in front of the first vertex, from paraxial rays.
// In each section the ray through the stop edge is traced to the sensor plane (paraxialSegment), and the spot is the iris outline (irisEdgeRadius) scaled by that ray's height there over its height at the stop.
// A uniform spot of the iris outline has the second moment Ixx along x and along y for a regular polygon; the bilinear deposit adds the tent's 1/6 px^2.
function paraxialBlurPx(rig, pointMm) {
  const s = rig.lens.surfaces;
  const n = mediumIndices(rig.lens, AUTO_FOCUS_LAMBDA_NM);
  const k = s.findIndex((x) => x.type === 'stop');
  const last = s.length - 1;
  const nu0 = pointMm >= FOCUS_INFINITY_MM ? 0 : n[0] / pointMm;
  const scale = (section) => {
    const toStop = paraxialSegment(s, n, 0, k, 1, nu0, section);
    const atStop = toStop.y + (s[k - 1].thickness * toStop.nu) / n[k];
    const out = paraxialSegment(s, n, 0, s.length, 1, nu0, section);
    const atSensor = out.y + ((rig.sensor.z - s[last].vertexZ) * out.nu) / n[s.length];
    return Math.abs((atSensor / atStop) * s[k].semiDiameter);
  };
  const scaleIris = irisScaleOf(rig);
  const steps = 3600;
  let area = 0;
  let ixx = 0;
  for (let i = 0; i < steps; i++) {
    const t = (2 * Math.PI * (i + 0.5)) / steps;
    const r = irisEdgeRadius(rig.iris, scaleIris, t);
    area += (r * r) / 2;
    ixx += ((r ** 4) / 4) * Math.cos(t) ** 2;
  }
  ixx /= area;
  const across = scale('x') / (rig.sensor.width / rig.sensor.cols);
  const down = scale('y') / (rig.sensor.height / rig.sensor.rows);
  return [Math.sqrt(across * across * ixx + 1 / 6), Math.sqrt(down * down * ixx + 1 / 6)];
}

test('an anamorphic lens blurs a point off the focus distance into an upright oval, by the ratio of its sections, and a spherical lens into a circle', () => {
  // Focused at 600 mm, points at 300 mm (in front) and at infinity (behind), at f/5.6 where the defocus dominates the aberrations.
  const focusMm = 600;
  const margin = 0.1;
  const cases = [
    ['lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json', 900],
    ['lenses/dgauss.50mm.json', 900],
  ];
  for (const [path, cols] of cases) {
    for (const pointMm of [300, FOCUS_INFINITY_MM]) {
      const rig = defocusedRig(path, focusMm, pointMm, (r) => {
        r.iris.fNumber = 5.6;
        r.sensor.rows = Math.round((cols * r.sensor.height) / r.sensor.width);
        r.sensor.cols = cols;
        r.lensBlur = { pupilSamples: 48, diffraction: false, fieldSamples: [3, 3], maxRadiusPx: 22 };
      });
      const [across, down] = paraxialBlurPx(rig, pointMm);
      const a = buildPsfAtlas(rig);
      assert.ok(a.radius < rig.lensBlur.maxRadiusPx, `${path} at ${pointMm} mm: kernel radius ${a.radius} reaches the limit`);
      const c = moments(a, 1, 1);
      const derived = down / across;
      const measured = Math.sqrt(c.varRow / c.varCol);
      assert.ok(Math.abs(measured / derived - 1) < margin, `${path} at ${pointMm} mm: height over width ${measured}, paraxial ${derived} (${across}, ${down} px)`);
      assert.ok(Math.abs(Math.sqrt(c.varCol) / across - 1) < margin && Math.abs(Math.sqrt(c.varRow) / down - 1) < margin, `${path} at ${pointMm} mm: sizes ${Math.sqrt(c.varCol)}, ${Math.sqrt(c.varRow)} px, paraxial ${across}, ${down} px`);
      // The y z section has the longer focal length and the larger entrance pupil, so the oval is taller than wide by more than the squeeze; a spherical lens gives a circle.
      const squeeze = lensSqueeze(rig.lens);
      if (squeeze > 1) assert.ok(measured > squeeze, `${path} at ${pointMm} mm: height over width ${measured}, squeeze ${squeeze}`);
      else assert.ok(Math.abs(measured - 1) < 0.01, `${path} at ${pointMm} mm: height over width ${measured}`);
    }
  }
});

test('the atlas key ignores enabled, mix, and edge and follows the iris', () => {
  const r = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  const k = psfAtlasKey(r);
  assert.equal(psfAtlasKey({ ...r, lensBlur: { ...r.lensBlur, enabled: true, mix: 0.5, edge: 'black' } }), k);
  assert.notEqual(psfAtlasKey({ ...r, iris: { ...r.iris, fNumber: 4 } }), k);
});
