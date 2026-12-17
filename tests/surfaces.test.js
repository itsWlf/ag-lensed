import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  intersectSurface, surfaceNormal, refract, reflect, traceRay, propagateToZ, asphereSag, surfaceSagZ,
  asphereTerms, asphereRhoScale, asphereOddTerms, asphereA2Term, mediumIndices, ASPHERE_MAX_COEFFICIENTS, ASPHERE_MAX_ODD_COEFFICIENTS,
} from '../core/trace.js';
import { normalizeRig, validateRig, defaultRig } from '../core/rig.js';
import { layoutSurfaces } from '../core/prescription.js';
import { paraxialTrace, focusZ } from '../core/sensor.js';
import { packSurfaces, packCoatings, SURFACE_BYTES, FIGURE_NOISE_RMS } from '../host/web/gpu/lensBuffers.js';
import { near } from './fixtures/helpers.js';

function asphere(radius, conic, coefficients = [0, 0, 0, 0], vertexZ = 0, semiDiameter = 40) {
  return { type: 'asphere', radius, conic, coefficients, vertexZ, semiDiameter };
}

function hitPoint(origin, dir, t) {
  return [origin[0] + t * dir[0], origin[1] + t * dir[1], origin[2] + t * dir[2]];
}

function unit(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return [v[0] / l, v[1] / l, v[2] / l];
}

test('asphere with k = -1 and no coefficients is a paraboloid: a parallel bundle reflects to one point', () => {
  // Radius -100 opens the paraboloid toward the scene, z = -r^2 / 200, with its focus at z = radius / 2.
  const s = asphere(-100, -1);
  const focusZPlane = -50;
  let worst = 0;
  for (let i = 0; i < 40; i++) {
    const h = 1 + i;
    const a = i * 2.399;
    const origin = [h * Math.cos(a), h * Math.sin(a), -500];
    const dir = [0, 0, 1];
    const t = intersectSurface(s, origin, dir, true);
    assert.ok(t > 0, `hit at height ${h}`);
    const p = hitPoint(origin, dir, t);
    const out = reflect(dir, surfaceNormal(s, p));
    const f = propagateToZ(p, out, focusZPlane);
    worst = Math.max(worst, Math.hypot(f[0], f[1]));
  }
  assert.ok(worst < 1e-9, `paraboloid focus spread ${worst}`);
});

test('asphere with k = -1 / n^2 is a Cartesian ellipsoid: a parallel bundle refracts to one point inside the glass', () => {
  const n = 1.5;
  const R = 30;
  const s = asphere(R, -1 / (n * n), [0, 0, 0, 0], 0, 20);
  const zFocus = (n * R) / (n - 1);
  let worst = 0;
  for (let i = 0; i < 20; i++) {
    const origin = [0.95 * i, 0.4 * i, -100];
    const dir = [0, 0, 1];
    const t = intersectSurface(s, origin, dir, true);
    const p = hitPoint(origin, dir, t);
    const out = refract(dir, surfaceNormal(s, p), 1, n);
    const f = propagateToZ(p, out, zFocus);
    worst = Math.max(worst, Math.hypot(f[0], f[1]));
  }
  assert.ok(worst < 1e-9, `ellipsoid focus spread ${worst}`);
});

test('asphere with k = 0 and zero coefficients matches the sphere within 1e-9', () => {
  let worstT = 0;
  let worstN = 0;
  let hits = 0;
  for (const R of [40, -40, 250, -18]) {
    const sphere = { type: 'sphere', radius: R, vertexZ: 7, semiDiameter: 15 };
    const asph = { ...asphere(R, 0, [0, 0, 0, 0], 7, 15) };
    for (let i = 0; i < 60; i++) {
      const forward = i % 3 !== 0;
      const a = i * 2.399;
      const h = 14 * Math.sqrt((i + 0.5) / 60);
      const tilt = 0.3 * Math.sin(i * 1.7);
      const dir = unit([tilt * Math.cos(a + 1), tilt * Math.sin(a + 1), forward ? 1 : -1]);
      const zStart = forward ? -200 : 60;
      const back = (zStart - 7) / dir[2];
      const origin = [h * Math.cos(a) + back * dir[0], h * Math.sin(a) + back * dir[1], zStart];
      const ts = intersectSurface(sphere, origin, dir, forward);
      const ta = intersectSurface(asph, origin, dir, forward);
      assert.equal(ta < 0, ts < 0, `same hit or miss, R ${R} ray ${i}`);
      if (ts < 0) continue;
      hits++;
      worstT = Math.max(worstT, Math.abs(ta - ts));
      const p = hitPoint(origin, dir, ts);
      const ns = surfaceNormal(sphere, p);
      const na = surfaceNormal(asph, p);
      worstN = Math.max(worstN, Math.hypot(ns[0] - na[0], ns[1] - na[1], ns[2] - na[2]));
    }
  }
  assert.ok(hits > 150);
  assert.ok(worstT < 1e-9, `t difference ${worstT}`);
  assert.ok(worstN < 1e-9, `normal difference ${worstN}`);
});

test('asphere with polynomial terms: the hit lies on the sag and the normal is the analytic gradient', () => {
  const s = asphere(35, -0.7, [2e-5, -3e-8, 1e-10, -2e-13], 3, 14);
  for (let i = 0; i < 30; i++) {
    const a = i * 2.399;
    const h = 13 * Math.sqrt((i + 0.5) / 30);
    const dir = unit([0.1 * Math.cos(i), 0.1 * Math.sin(i), 1]);
    const origin = [h * Math.cos(a) - 50 * dir[0], h * Math.sin(a) - 50 * dir[1], -50];
    const t = intersectSurface(s, origin, dir, true);
    assert.ok(t > 0);
    const p = hitPoint(origin, dir, t);
    near(p[2], surfaceSagZ(s, p[0], p[1]), 1e-11, `on sag ${i}`);
    // Central differences of the sag give the gradient (dz/dx, dz/dy); the normal is (dz/dx, dz/dy, -1) normalized.
    const e = 1e-5;
    const gx = (surfaceSagZ(s, p[0] + e, p[1]) - surfaceSagZ(s, p[0] - e, p[1])) / (2 * e);
    const gy = (surfaceSagZ(s, p[0], p[1] + e) - surfaceSagZ(s, p[0], p[1] - e)) / (2 * e);
    const expected = unit([gx, gy, -1]);
    const nrm = surfaceNormal(s, p);
    for (let c = 0; c < 3; c++) near(nrm[c], expected[c], 1e-8, `normal ${i} ${c}`);
  }
  // Outside the conic the sag is undefined.
  assert.equal(asphereSag({ radius: 10, conic: 0, coefficients: [0, 0, 0, 0] }, 101), null);
});

test('a cylinder with its axis along y leaves the y direction unchanged on refraction', () => {
  const cyl = { type: 'cylinder', radius: 30, axis: 0, vertexZ: 0, semiDiameter: 20 };
  const flat = { type: 'flat', radius: 0, vertexZ: 0, semiDiameter: 20 };
  for (let i = 0; i < 25; i++) {
    const dir = unit([0.15 * Math.sin(i), 0.2 * Math.cos(1.3 * i), 1]);
    const origin = [10 * Math.sin(2.1 * i) - 40 * dir[0] / dir[2], 12 * Math.cos(0.7 * i) - 40 * dir[1] / dir[2], -40];
    const t = intersectSurface(cyl, origin, dir, true);
    const p = hitPoint(origin, dir, t);
    const nrm = surfaceNormal(cyl, p);
    assert.ok(nrm[1] === 0);
    const out = refract(dir, nrm, 1, 1.6);
    // The y direction cosine times the index is conserved, as at a flat surface.
    near(1.6 * out[1], dir[1], 1e-14, `n dy ${i}`);
  }
  // In the y z plane the cylinder is a flat surface.
  const dir = unit([0, 0.3, 1]);
  const origin = [0, -5, -20];
  const pc = hitPoint(origin, dir, intersectSurface(cyl, origin, dir, true));
  const pf = hitPoint(origin, dir, intersectSurface(flat, origin, dir, true));
  for (let c = 0; c < 3; c++) near(pc[c], pf[c], 1e-12, `hit ${c}`);
  const oc = refract(dir, surfaceNormal(cyl, pc), 1, 1.6);
  const of = refract(dir, surfaceNormal(flat, pf), 1, 1.6);
  for (let c = 0; c < 3; c++) near(oc[c], of[c], 1e-15, `dir ${c}`);

  // Through a plano cylindrical element in air, every ray leaves with its y direction cosine unchanged, and rays in the x z plane are bent.
  const lens = { surfaces: layoutSurfaces([
    { type: 'stop', radius: 0, thickness: 2, glass: 'air', semiDiameter: 15 },
    { type: 'cylinder', radius: 40, axis: 0, thickness: 5, glass: { n: 1.6, v: 40 }, semiDiameter: 15 },
    { type: 'flat', radius: 0, thickness: 30, glass: 'air', semiDiameter: 15 },
  ]) };
  for (let i = 0; i < 20; i++) {
    const d = unit([0.05 * Math.cos(i), 0.08 * Math.sin(1.9 * i), 1]);
    const o = [8 * Math.sin(i) - 10 * d[0], 8 * Math.cos(1.3 * i) - 10 * d[1], -10];
    const r = traceRay(lens, o, d, 550, null);
    assert.ok(r.alive);
    near(r.dir[1], d[1], 1e-14, `element dy ${i}`);
  }
  const bent = traceRay(lens, [5, 0, -10], [0, 0, 1], 550, null);
  assert.ok(bent.dir[0] < -0.01);
  const straight = traceRay(lens, [0, 5, -10], [0, 0, 1], 550, null);
  near(straight.dir[1], 0, 1e-15, 'y z plane ray');
  near(straight.dir[2], 1, 1e-15, 'y z plane ray z');
});

test('a cylinder with its axis along x has its power in y', () => {
  const cyl = { type: 'cylinder', radius: 30, axis: Math.PI / 2, vertexZ: 0, semiDiameter: 20 };
  const origin = [7, 4, -10];
  const t = intersectSurface(cyl, origin, [0, 0, 1], true);
  const p = hitPoint(origin, [0, 0, 1], t);
  near(p[2], 30 - Math.sqrt(900 - 16), 1e-12, 'sag in y');
  const nrm = surfaceNormal(cyl, p);
  near(nrm[0], 0, 1e-15, 'no x component');
  near(surfaceSagZ(cyl, 7, 0), 0, 1e-15, 'flat along x');
});

// Reverse Galilean cylinder telescope in front of a spherical singlet: a plano concave cylinder of focal length fA then a plano convex cylinder of focal length fB.
// Element A is flat then curved, so its rear principal plane is at its curved vertex; element B is curved then flat, so its front principal plane is at its curved vertex.
// The air gap between the two curved vertices is fA + fB, which makes the pair afocal in x with angular magnification m = -fA / fB.
// An afocal attachment scales the focal length of the lens behind it by m, so eflX / eflY = m.
function anamorphicLens(fA, fB, n = 1.5) {
  const glass = { n, v: 60 };
  const rA = (1 - n) * fA;
  const rB = (n - 1) * fB;
  return { surfaces: layoutSurfaces([
    { type: 'flat', radius: 0, thickness: 2, glass, semiDiameter: 12 },
    { type: 'cylinder', radius: rA, axis: 0, thickness: fA + fB, glass: 'air', semiDiameter: 12 },
    { type: 'cylinder', radius: rB, axis: 0, thickness: 4, glass, semiDiameter: 12 },
    { type: 'flat', radius: 0, thickness: 5, glass: 'air', semiDiameter: 12 },
    { type: 'stop', radius: 0, thickness: 3, glass: 'air', semiDiameter: 6 },
    { type: 'sphere', radius: 51.68, thickness: 5, glass: 'N-BK7', semiDiameter: 12 },
    { type: 'sphere', radius: -51.68, thickness: 40, glass: 'air', semiDiameter: 12 },
  ]) };
}

test('an anamorphic cylinder pair gives eflX / eflY equal to the expected squeeze within 1 percent', () => {
  for (const [fA, fB] of [[-50, 100], [-40, 60]]) {
    const m = -fA / fB;
    const lens = anamorphicLens(fA, fB);
    const px = paraxialTrace(lens, 550);
    assert.equal(px.eflY, px.efl);
    near(px.eflX / px.eflY, m, 0.01 * m, `squeeze ${m}`);
    // The real trace of a near axis ray agrees with the paraxial focal lengths in both sections.
    const h = 0.01;
    const rx = traceRay(lens, [h, 0, -10], [0, 0, 1], 550, null);
    const ry = traceRay(lens, [0, h, -10], [0, 0, 1], 550, null);
    near((-h * rx.dir[2]) / rx.dir[0], px.eflX, 1e-3 * px.eflX, 'traced eflX');
    near((-h * ry.dir[2]) / ry.dir[1], px.eflY, 1e-3 * px.eflY, 'traced eflY');
    // focusZ uses the y section.
    near(focusZ(lens, Infinity, 550), px.backFocusZ, 1e-9, 'focus');
  }
  // Without cylinders both sections agree.
  const plain = normalizeRig(defaultRig()).lens;
  const p = paraxialTrace(plain, 550);
  assert.equal(p.eflX, p.eflY);
});

test('rigs with asphere and cylinder surfaces validate, normalize with defaults, and round trip', () => {
  const rig = defaultRig();
  rig.lens.surfaces[1] = { type: 'asphere', radius: 51.68, conic: -0.5, coefficients: [1e-6], thickness: 5, glass: 'N-BK7', semiDiameter: 12 };
  rig.lens.surfaces.splice(0, 0, { type: 'cylinder', radius: -80, thickness: 3, glass: 'N-BK7', semiDiameter: 12 },
    { type: 'flat', thickness: 2, glass: 'air', semiDiameter: 12 });
  assert.deepEqual(validateRig(rig), { ok: true, errors: [], warnings: [] });
  const n = normalizeRig(rig);
  assert.deepEqual(n.lens.surfaces[0].axis, 0);
  assert.deepEqual(n.lens.surfaces[3].coefficients, [1e-6, 0, 0, 0]);
  assert.equal(n.lens.surfaces[3].conic, -0.5);
  assert.deepEqual(normalizeRig(n), n);
  assert.deepEqual(JSON.parse(JSON.stringify(n)), n);
  assert.ok(n.sensor.z > n.lens.surfaces[4].vertexZ);

  const bad = [
    [(r) => { r.lens.surfaces[0].radius = 0; }, /surfaces\[0\]\.radius/],
    [(r) => { r.lens.surfaces[0].radius = 5; }, /surfaces\[0\]\.semiDiameter/],
    [(r) => { r.lens.surfaces[0].axis = 'x'; }, /surfaces\[0\]\.axis/],
    [(r) => { r.lens.surfaces[3].coefficients = new Array(11).fill(0); }, /surfaces\[3\]\.coefficients/],
    [(r) => { r.lens.surfaces[3].coefficients = [0, 'x']; }, /surfaces\[3\]\.coefficients/],
    [(r) => { r.lens.surfaces[3].conic = NaN; }, /surfaces\[3\]\.conic/],
    [(r) => { r.lens.surfaces[3].radius = 20; r.lens.surfaces[3].conic = 2; }, /surfaces\[3\]\.semiDiameter/],
  ];
  for (const [mutate, pattern] of bad) {
    const r = structuredClone(rig);
    mutate(r);
    const v = validateRig(r);
    assert.equal(v.ok, false);
    assert.ok(v.errors.some((e) => pattern.test(e)), `${pattern} in ${v.errors}`);
  }
});

test('packSurfaces lays out the asphere and cylinder fields that trace.wgsl reads', () => {
  const lens = { surfaces: layoutSurfaces([
    { type: 'asphere', radius: 20, conic: -0.5, coefficients: [1, 2, 3, 4], oddCoefficients: [5, 0, 6], a2: 0.01, thickness: 1, glass: 'air', semiDiameter: 5, coating: { type: 'none' }, figure: { ringsNm: 30, ringsPeriodMm: 0.5, irregularityNm: 40, irregularityMm: 2, seed: 9 } },
    { type: 'cylinder', radius: -30, axis: Math.PI / 2, thickness: 1, glass: 'air', semiDiameter: 5, coating: { type: 'none' } },
    { type: 'stop', radius: 0, thickness: 1, glass: 'air', semiDiameter: 5, coating: { type: 'none' } },
  ]) };
  const buf = packSurfaces(lens);
  assert.equal(SURFACE_BYTES, 160);
  assert.equal(buf.byteLength, 3 * 160);
  const u = new Uint32Array(buf);
  const f = new Float32Array(buf);
  assert.deepEqual([u[0], u[40], u[80]], [3, 4, 2]);
  assert.equal(f[1], 20);
  near(f[8], -0.5, 0, 'conic');
  near(f[11], Math.fround(1 / 25), 0, 'rho scale');
  // Normalized terms B(2j + 4) = A(2j + 4) semiDiameter^(2j + 4).
  assert.deepEqual([...f.slice(12, 24)], [625, 2 * 5 ** 6, 3 * 5 ** 8, 4 * 5 ** 10, 0, 0, 0, 0, 0, 0, 0, 0].map(Math.fround));
  // Normalized odd terms C(2j + 3) = A(2j + 3) semiDiameter^(2j + 3) in words 24 to 33, and B2 = A2 semiDiameter^2 in word 34.
  assert.deepEqual([...f.slice(24, 35)], [5 * 5 ** 3, 0, 6 * 5 ** 7, 0, 0, 0, 0, 0, 0, 0, 0.25].map(Math.fround));
  // The figure error: its seed in word 35, the ripple amplitude in mm, the ripple wavenumber, the irregularity amplitude over FIGURE_NOISE_RMS in mm, and the inverse cell length in words 36 to 39.
  assert.equal(u[35], 9);
  assert.deepEqual([...f.slice(36, 40)], [30e-6, (2 * Math.PI) / 0.5, 40e-6 / FIGURE_NOISE_RMS, 0.5].map(Math.fround));
  assert.equal(f[40 + 1], -30);
  near(f[40 + 9], Math.fround(Math.cos(Math.PI / 2)), 0, 'axis cos');
  near(f[40 + 10], 1, 0, 'axis sin');
  // A cylinder carries no odd or A2 terms.
  assert.deepEqual([...f.slice(40 + 24, 40 + 40)], new Array(16).fill(0));
});

// High order test surface: paraboloid base, semi diameter 60 mm, and every term from A4 to A22, given as its sag contribution at the rim in millimeters.
const RIM_MM = [0.8, -0.3, 0.12, -0.05, 0.03, -0.02, 0.015, -0.01, 0.008, -0.004];
function highOrderSurface(semiDiameter = 60, rim = RIM_MM) {
  const coefficients = rim.map((b, j) => b / semiDiameter ** (2 * j + 4));
  return { type: 'asphere', radius: 150, conic: -1, coefficients, vertexZ: 0, semiDiameter };
}

// Sag and its derivative with respect to rho as a direct power series sum of A(2j + 4) r^(2j + 4) in float64, without Horner or normalization.
function directSag(s, r) {
  const c = 1 / s.radius;
  const rho = r * r;
  const root = Math.sqrt(1 - (1 + s.conic) * c * c * rho);
  let sag = (c * rho) / (1 + root);
  let slope = c / (2 * root);
  s.coefficients.forEach((a, j) => {
    sag += a * Math.pow(r, 2 * j + 4);
    slope += (j + 2) * a * Math.pow(r, 2 * j + 2);
  });
  return { sag, slope };
}

test('asphere through A22: sag and normal match a direct float64 power series out to the rim of a 60 mm semi diameter', () => {
  assert.equal(ASPHERE_MAX_COEFFICIENTS, 10);
  const s = highOrderSurface();
  // The A20 coefficient in millimeter units is about 1e-38, near the bottom of the float32 normal range; A22 is below it.
  assert.ok(Math.abs(s.coefficients[8]) < 1e-37 && Math.abs(s.coefficients[9]) < 1.2e-38);
  for (let i = 0; i <= 60; i++) {
    const r = i;
    const g = asphereSag(s, r * r);
    const d = directSag(s, r);
    near(g.sag, d.sag, 1e-12 * Math.max(1, Math.abs(d.sag)), `sag at r ${r}`);
    near(g.slope, d.slope, 1e-12 * Math.max(1e-3, Math.abs(d.slope)), `slope at r ${r}`);
    // Normal against the gradient of the direct series, at a point off both axes.
    const p = [r * 0.6, r * 0.8, d.sag];
    const n = surfaceNormal(s, p);
    const want = unit([2 * d.slope * p[0], 2 * d.slope * p[1], -1]);
    for (let a = 0; a < 3; a++) near(n[a], want[a], 1e-12, `normal ${a} at r ${r}`);
  }
  // At the rim the polynomial adds the sum of the rim contributions to the paraboloid sag r^2 / (2 radius).
  near(asphereSag(s, 3600).sag, 3600 / 300 + RIM_MM.reduce((a, b) => a + b, 0), 1e-12, 'rim sag');
  // Normalized terms are the rim contributions.
  const b = asphereTerms(s);
  RIM_MM.forEach((v, j) => near(b[j], v, 1e-14, `B${2 * j + 4}`));
  assert.equal(asphereRhoScale(s), 1 / 3600);
});

test('asphere through A22 in float32 with normalized terms: sag error at the rim of a 60 mm semi diameter is below 1e-5 mm', () => {
  // Emulates the float32 Horner evaluation of asphereSag in kernels/trace.wgsl with Math.fround after every operation.
  // WGSL lets an implementation flush subnormal float32 values to zero (W3C WGSL specification, floating point evaluation), so values below the smallest normal float32 become 0 here.
  const s = highOrderSurface();
  const f = (x) => (Math.abs(Math.fround(x)) < 2 ** -126 ? 0 : Math.fround(x));
  const b = [...asphereTerms(s)].map(f);
  const scale = f(asphereRhoScale(s));
  const a = s.coefficients.map(f);
  let worst = 0;
  let worstRaw = 0;
  for (let i = 0; i <= 600; i++) {
    const r = f(0.1 * i);
    const rho = f(r * r);
    const t = f(rho * scale);
    let p = b[9];
    for (let j = 8; j >= 0; j--) p = f(b[j] + f(t * p));
    const poly = f(f(t * t) * p);
    // The same series from the millimeter coefficients A, as the kernel evaluated it before normalization.
    let q = a[9];
    for (let j = 8; j >= 0; j--) q = f(a[j] + f(rho * q));
    const raw = f(f(rho * rho) * q);
    const exact = directSag({ ...s, radius: 1e300, conic: 0 }, r).sag;
    worst = Math.max(worst, Math.abs(poly - exact));
    worstRaw = Math.max(worstRaw, Math.abs(raw - exact));
  }
  assert.ok(worst < 1e-5, `normalized float32 sag error ${worst}`);
  // A22 is subnormal in float32 in millimeter units, so the unnormalized series loses the A22 rim contribution of 0.004 mm.
  assert.ok(worstRaw > 3e-3, `unnormalized float32 sag error ${worstRaw}`);
});

test('Newton intersection converges on a strong high order asphere across the aperture, from both sides', () => {
  // Rim contributions up to 2 mm per term make the surface depart from its paraboloid base by several millimeters.
  const s = { ...highOrderSurface(25, [2, -1.5, 1.2, -1, 0.8, -0.6, 0.5, -0.4, 0.3, -0.2]), radius: 60, vertexZ: 10 };
  let hits = 0;
  for (let i = 0; i <= 50; i++) {
    const h = -25 + i;
    for (const [tilt, forward] of [[0, true], [0.15, true], [-0.2, true], [0.1, false]]) {
      const zStart = forward ? -30 : 60;
      const dir = unit([tilt * (forward ? 1 : -1), 0.5 * tilt, forward ? 1 : -1]);
      // Aim the ray at height h on the vertex plane.
      const sv = (s.vertexZ - zStart) / dir[2];
      const origin = [h - sv * dir[0], 0.3 * h - sv * dir[1], zStart];
      const t = intersectSurface(s, origin, dir, forward);
      if (t < 0) {
        // A miss is allowed only where the aim point lies outside the semi diameter.
        assert.ok(Math.hypot(h, 0.3 * h) > s.semiDiameter - 1, `no hit at h ${h}, tilt ${tilt}, forward ${forward}`);
        continue;
      }
      const p = hitPoint(origin, dir, t);
      if (Math.hypot(p[0], p[1]) > s.semiDiameter) continue;
      const g = asphereSag(s, p[0] * p[0] + p[1] * p[1]);
      near(p[2], s.vertexZ + g.sag, 1e-10, `hit on the sag at h ${h}, tilt ${tilt}`);
      hits++;
    }
  }
  assert.ok(hits > 150, `hits ${hits}`);
});

test('rigs with asphere terms through A22 validate, normalize, and round trip through JSON; an eleventh term is rejected', () => {
  const rig = defaultRig();
  const co = [1e-6, -2e-9, 3e-12, -4e-15, 5e-18, -6e-21, 7e-24, -8e-27, 9e-30, -1e-32];
  rig.lens.surfaces[1] = { type: 'asphere', radius: 51.68, conic: -0.5, coefficients: co, thickness: 5, glass: 'N-BK7', semiDiameter: 12 };
  assert.deepEqual(validateRig(rig), { ok: true, errors: [], warnings: [] });
  const n = normalizeRig(rig);
  assert.deepEqual(n.lens.surfaces[1].coefficients, co);
  assert.deepEqual(normalizeRig(JSON.parse(JSON.stringify(n))), n);
  // A rig written with four coefficients keeps four.
  const old = defaultRig();
  old.lens.surfaces[1] = { type: 'asphere', radius: 51.68, conic: -0.5, coefficients: [1e-6, 0, 0, 0], thickness: 5, glass: 'N-BK7', semiDiameter: 12 };
  assert.deepEqual(normalizeRig(old).lens.surfaces[1].coefficients, [1e-6, 0, 0, 0]);
  const bad = structuredClone(rig);
  bad.lens.surfaces[1].coefficients = [...co, 1e-35];
  const v = validateRig(bad);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => /surfaces\[1\]\.coefficients: must be up to 10/.test(e)), v.errors.join('; '));
});

// Sag of an asphere with A2, odd, and even terms as a direct power series in h = sqrt(x^2 + y^2), without Horner or normalization: the conic plus A2 h^2 plus every A(2j + 4) h^(2j + 4) and A(2j + 3) h^(2j + 3).
function directSagH(s, h) {
  const c = s.radius === 0 ? 0 : 1 / s.radius;
  const k = s.conic || 0;
  let sag = (c * h * h) / (1 + Math.sqrt(1 - (1 + k) * c * c * h * h)) + (s.a2 || 0) * h * h;
  (s.coefficients || []).forEach((a, j) => { sag += a * h ** (2 * j + 4); });
  (s.oddCoefficients || []).forEach((a, j) => { sag += a * h ** (2 * j + 3); });
  return sag;
}

// An asphere with every odd term from A3 to A21, an A2 term, and even terms, the odd terms given as sag contributions at the rim of the semi diameter.
const ODD_RIM_MM = [0.04, -0.02, 0.012, -0.006, 0.004, -0.003, 0.002, -0.0015, 0.001, -0.0005];
function oddTermSurface(radius = 40, semiDiameter = 12) {
  return {
    type: 'asphere', radius, conic: -0.6, vertexZ: 0, semiDiameter,
    coefficients: [2e-6, -3e-9, 1e-12, 0],
    oddCoefficients: ODD_RIM_MM.map((b, j) => b / semiDiameter ** (2 * j + 3)),
    a2: 1.5e-3,
  };
}

test('asphere with odd terms and A2: sag matches the direct series and the slope matches a finite difference of it', () => {
  assert.equal(ASPHERE_MAX_ODD_COEFFICIENTS, 10);
  for (const s of [oddTermSurface(), oddTermSurface(0), { ...oddTermSurface(-25), conic: 0.4 }]) {
    for (let i = 0; i <= 48; i++) {
      const h = 0.25 * i;
      const g = asphereSag(s, h * h);
      near(g.sag, directSagH(s, h), 1e-12 * Math.max(1, Math.abs(g.sag)), `sag at h ${h}, radius ${s.radius}`);
      // d sag / d rho = (d sag / d h) / (2 h), from a central difference in h.
      if (h > 0) {
        const e = 1e-5;
        const fd = (directSagH(s, h + e) - directSagH(s, h - e)) / (2 * e) / (2 * h);
        near(g.slope, fd, 1e-7 * Math.max(1e-3, Math.abs(fd)), `slope at h ${h}, radius ${s.radius}`);
      }
    }
    // On the axis the odd terms add nothing to the slope, and the A2 term adds A2.
    const c = s.radius === 0 ? 0 : 1 / s.radius;
    near(asphereSag(s, 0).slope, c / 2 + s.a2, 1e-15, 'slope on the axis');
  }
  // Normalized terms: C(2j + 3) is the rim contribution of A(2j + 3), and B2 that of A2.
  const s = oddTermSurface();
  const odd = asphereOddTerms(s);
  ODD_RIM_MM.forEach((v, j) => near(odd[j], v, 1e-15, `C${2 * j + 3}`));
  near(asphereA2Term(s), 1.5e-3 * 144, 1e-15, 'B2');
  // A surface with empty odd terms and a zero A2 gives the values of the surface without the fields, bit for bit.
  const plain = { type: 'asphere', radius: 40, conic: -0.6, coefficients: [2e-6, -3e-9, 1e-12, 0], semiDiameter: 12 };
  for (const rho of [0, 1, 37.5, 144]) assert.deepEqual(asphereSag({ ...plain, oddCoefficients: [], a2: 0 }, rho), asphereSag(plain, rho));
});

test('asphere on a plano base (radius 0): validates, traces, and its A2 term sets the paraxial curvature', () => {
  const rig = defaultRig();
  rig.lens.surfaces[1] = { type: 'asphere', radius: 0, conic: 0, coefficients: [1e-5], a2: -4e-3, oddCoefficients: [2e-5], thickness: 5, glass: 'N-BK7', semiDiameter: 12 };
  assert.deepEqual(validateRig(rig), { ok: true, errors: [], warnings: [] });
  const n = normalizeRig(rig);
  const s = n.lens.surfaces[1];
  assert.equal(s.radius, 0);
  assert.deepEqual(s.oddCoefficients, [2e-5]);
  assert.equal(s.a2, -4e-3);
  const withSurface = (surface) => normalizeRig({ ...rig, lens: { ...rig.lens, surfaces: rig.lens.surfaces.map((x, k) => (k === 1 ? surface : x)) } }).lens;
  // The paraxial curvature is 2 A2, the same as a sphere of radius 1 / (2 A2).
  const efl = paraxialTrace(n.lens, 550).efl;
  const sphere = withSurface({ type: 'sphere', radius: 1 / (2 * -4e-3), thickness: 5, glass: 'N-BK7', semiDiameter: 12 });
  near(efl, paraxialTrace(sphere, 550).efl, 1e-9, 'efl against the vertex sphere');
  // A near axis ray agrees with the paraxial focal length.
  const h = 0.01;
  const r = traceRay(n.lens, [0, h, -10], [0, 0, 1], 550, null);
  assert.ok(r.alive);
  near((-h * r.dir[2]) / r.dir[1], efl, 1e-4 * efl, 'traced efl');
  // Rays hit the plano base asphere on its sag across the aperture.
  for (let i = 0; i < 20; i++) {
    const hh = 11.5 * Math.sqrt((i + 0.5) / 20);
    const a = i * 2.399;
    const dir = unit([0.08 * Math.cos(i), 0.08 * Math.sin(i), 1]);
    const origin = [hh * Math.cos(a), hh * Math.sin(a), s.vertexZ - 30];
    const t = intersectSurface(s, origin, dir, true);
    assert.ok(t > 0, `hit ${i}`);
    const p = hitPoint(origin, dir, t);
    near(p[2], s.vertexZ + directSagH(s, Math.hypot(p[0], p[1])), 1e-11, `on the sag ${i}`);
  }
  // Without A2 a plano base asphere has no paraxial power.
  const noA2 = withSurface({ ...rig.lens.surfaces[1], a2: undefined });
  const flat = withSurface({ type: 'flat', thickness: 5, glass: 'N-BK7', semiDiameter: 12 });
  near(paraxialTrace(noA2, 550).efl, paraxialTrace(flat, 550).efl, 1e-9, 'efl without A2');
});

test('rigs with odd terms and A2 validate and normalize, and normalization adds neither field where it is absent', () => {
  const rig = defaultRig();
  rig.lens.surfaces[1] = { type: 'asphere', radius: 51.68, conic: -0.5, coefficients: [1e-6], thickness: 5, glass: 'N-BK7', semiDiameter: 12 };
  // The odd terms bend the marginal rays in front of the last surface, so the sensor takes the paraxial image.
  rig.sensor.focusPlane = 'paraxial';
  const n = normalizeRig(rig);
  assert.ok(!('oddCoefficients' in n.lens.surfaces[1]) && !('a2' in n.lens.surfaces[1]));
  const odd = structuredClone(rig);
  odd.lens.surfaces[1].oddCoefficients = new Array(10).fill(1e-9);
  odd.lens.surfaces[1].a2 = 1e-4;
  assert.deepEqual(validateRig(odd), { ok: true, errors: [], warnings: [] });
  const no = normalizeRig(odd);
  assert.deepEqual(no.lens.surfaces[1].oddCoefficients, new Array(10).fill(1e-9));
  assert.equal(no.lens.surfaces[1].a2, 1e-4);
  assert.deepEqual(normalizeRig(JSON.parse(JSON.stringify(no))), no);
  const bad = [
    [(r) => { r.lens.surfaces[1].oddCoefficients = new Array(11).fill(0); }, /surfaces\[1\]\.oddCoefficients: must be up to 10/],
    [(r) => { r.lens.surfaces[1].oddCoefficients = [0, 'x']; }, /surfaces\[1\]\.oddCoefficients/],
    [(r) => { r.lens.surfaces[1].oddCoefficients = 3; }, /surfaces\[1\]\.oddCoefficients/],
    [(r) => { r.lens.surfaces[1].a2 = 'x'; }, /surfaces\[1\]\.a2: must be a finite number/],
    [(r) => { r.lens.surfaces[1].a2 = null; }, /surfaces\[1\]\.a2/],
  ];
  for (const [mutate, pattern] of bad) {
    const r = structuredClone(odd);
    mutate(r);
    const v = validateRig(r);
    assert.equal(v.ok, false);
    assert.ok(v.errors.some((e) => pattern.test(e)), `${pattern} in ${v.errors}`);
  }
});

// Meridional trace in the y z plane through rotationally symmetric surfaces, independent of core/trace.js: the hit is found by bisection on the direct sag series, and the normal from a central difference of it.
function meridionalTrace(surfaces, media, y, z, dy, dz) {
  for (let k = 0; k < surfaces.length; k++) {
    const s = surfaces[k];
    const sag = (h) => {
      if (s.type === 'asphere') return directSagH(s, Math.abs(h));
      if (s.type === 'sphere') return s.radius - Math.sign(s.radius) * Math.sqrt(s.radius * s.radius - h * h);
      return 0;
    };
    const f = (t) => z + t * dz - (s.vertexZ + sag(y + t * dy));
    // Bracket the root around the vertex plane hit, then bisect.
    const t0 = (s.vertexZ - z) / dz;
    let lo = t0 - 4;
    let hi = t0 + 4;
    assert.ok(f(lo) * f(hi) < 0, `bracket at surface ${k}`);
    for (let i = 0; i < 200; i++) {
      const mid = (lo + hi) / 2;
      if (f(lo) * f(mid) <= 0) hi = mid;
      else lo = mid;
    }
    const t = (lo + hi) / 2;
    y += t * dy;
    z += t * dz;
    const e = 1e-6;
    const slope = (sag(y + e) - sag(y - e)) / (2 * e);
    // The normal toward -z is (slope, -1) normalized; the refraction is the vector form of Snell's law.
    const l = Math.hypot(slope, 1);
    const ny = slope / l;
    const nz = -1 / l;
    const mu = media[k] / media[k + 1];
    const cosI = -(dy * ny + dz * nz);
    const cosT = Math.sqrt(1 - mu * mu * (1 - cosI * cosI));
    const fac = mu * cosI - cosT;
    [dy, dz] = [mu * dy + fac * ny, mu * dz + fac * nz];
  }
  return { y, z, dy, dz };
}

test('a ray through a lens with odd term, A2, and plano base aspheres matches an independent meridional trace', () => {
  const front = oddTermSurface(40, 12);
  delete front.vertexZ;
  const lens = normalizeRig({ ...defaultRig(), lens: { surfaces: [
    { ...front, thickness: 5, glass: 'N-BK7' },
    { type: 'asphere', radius: -90, conic: 0, coefficients: [-1e-6], oddCoefficients: [3e-5, -2e-7], thickness: 3, glass: 'air', semiDiameter: 12 },
    { type: 'stop', radius: 0, thickness: 3, glass: 'air', semiDiameter: 8 },
    { type: 'asphere', radius: 0, conic: 0, coefficients: [5e-6], a2: 6e-3, oddCoefficients: [-1e-5], thickness: 4, glass: 'N-SK16', semiDiameter: 10 },
    { type: 'sphere', radius: -60, thickness: 30, glass: 'air', semiDiameter: 10 },
  ] } }).lens;
  const lambda = 587.56;
  const media = mediumIndices(lens, lambda);
  for (const [y0, slope] of [[0.5, 0], [3, 0], [6, 0], [7.5, 0], [4, 0.05], [-5, -0.08], [2, 0.12]]) {
    const len = Math.hypot(slope, 1);
    const dir = [0, slope / len, 1 / len];
    const r = traceRay(lens, [0, y0, -20], dir, lambda, null, { geometryOnly: true });
    assert.ok(r.alive, `ray ${y0} ${slope}`);
    const m = meridionalTrace(lens.surfaces, media, y0, -20, dir[1], dir[2]);
    near(r.pos[1], m.y, 1e-8, `y at the last surface, ray ${y0} ${slope}`);
    near(r.pos[2], m.z, 1e-8, `z at the last surface, ray ${y0} ${slope}`);
    near(r.dir[1], m.dy, 1e-8, `dy, ray ${y0} ${slope}`);
    near(r.dir[2], m.dz, 1e-8, `dz, ray ${y0} ${slope}`);
    assert.equal(r.pos[0], 0);
  }
});

test('packSurfaces and packCoatings lay out a table coating as one equivalent layer per wave, as engine/lensed-pack/tests/table_coating.rs', () => {
  const table = { type: 'table', wavelengthsNm: [400, 550, 700], reflectance: [0.02, 0.004, 0.03] };
  const lens = { surfaces: layoutSurfaces([
    { type: 'sphere', radius: 40, thickness: 5, glass: 'N-BK7', semiDiameter: 12, coating: { type: 'preset', name: 'v-coat' } },
    { type: 'sphere', radius: -30, thickness: 2, glass: 'N-SF5', semiDiameter: 12, coating: table },
    { type: 'sphere', radius: -90, thickness: 40, glass: 'air', semiDiameter: 12, coating: table },
  ]) };
  const u = new Uint32Array(packSurfaces(lens));
  assert.deepEqual([u[5], u[40 + 5], u[80 + 5]], [2, 3, 3]);
  assert.deepEqual([u[22], u[40 + 22], u[80 + 22]], [0, 1, 2]);
  const lambdas = [450, 550, 650];
  const waves = lambdas.length;
  const f = packCoatings(lens, lambdas);
  const stackSize = 2 + 2 * (1 + waves);
  const tableSize = waves * (1 + 3 + waves);
  assert.equal(f.length, 3 + stackSize + 2 * tableSize);
  assert.deepEqual([...f.slice(0, 3)], [3, 3 + stackSize, 3 + stackSize + tableSize]);
  const interp = (l) => (l <= 550 ? 0.02 + ((l - 400) / 150) * (0.004 - 0.02) : 0.004 + ((l - 550) / 150) * (0.03 - 0.004));
  for (const [c, surface, flag] of [[1, 1, 1], [2, 2, 0]]) {
    const o = f[c];
    lambdas.forEach((lambda, w) => {
      const sub = f[o + w];
      assert.equal(sub, o + waves + w * (3 + waves));
      const media = mediumIndices(lens, lambda);
      const ns = flag ? media[surface + 1] : media[surface];
      const rho = Math.sqrt(interp(lambda));
      const n = Math.sqrt((ns * (1 + rho)) / (1 - rho));
      assert.deepEqual([f[sub], f[sub + 1]], [1, flag]);
      near(f[sub + 2], Math.fround(lambda / (4 * n)), 1e-5, 'thickness');
      for (let slot = 0; slot < waves; slot++) near(f[sub + 3 + slot], Math.fround(n), 2.5e-7, 'index');
    });
  }
});
