// Checks the biconic surface of core/trace.js: its sphere, conic, and cylinder limits, Newton convergence, paraxial sections, validation, and GPU packing.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { intersectSurface, surfaceNormal, surfaceSagZ, biconicSag, traceRay } from '../core/trace.js';
import { normalizeRig, validateRig, defaultRig } from '../core/rig.js';
import { layoutSurfaces } from '../core/prescription.js';
import { paraxialTrace } from '../core/sensor.js';
import { packSurfaces } from '../host/web/gpu/lensBuffers.js';
import { near } from './fixtures/helpers.js';

function unit(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return [v[0] / l, v[1] / l, v[2] / l];
}

function biconic(radiusX, radiusY, extra = {}) {
  return { type: 'biconic', radius: 0, radiusX, radiusY, conicX: 0, conicY: 0, axis: 0, vertexZ: 3, semiDiameter: 12, ...extra };
}

// A fan of rays from in front of the vertex plane, tilted up to about 17 degrees, landing over most of the semi diameter.
function rayFan(count, reach) {
  const rays = [];
  for (let i = 0; i < count; i++) {
    const a = i * 2.399;
    const h = reach * Math.sqrt((i + 0.5) / count);
    const d = unit([0.3 * Math.sin(1.7 * i), 0.3 * Math.cos(2.3 * i), 1]);
    rays.push({ origin: [h * Math.cos(a) - 20 * d[0], h * Math.sin(a) - 20 * d[1], -17], dir: d });
  }
  return rays;
}

// Compares the hit point and normal of two surface descriptions over a ray fan.
function sameSurface(a, b, tol, label) {
  for (const [i, { origin, dir }] of rayFan(200, 10).entries()) {
    const ta = intersectSurface(a, origin, dir, true);
    const tb = intersectSurface(b, origin, dir, true);
    assert.ok(tb >= 0, `${label}: reference hit ${i}`);
    near(ta, tb, tol, `${label}: t ${i}`);
    const p = [origin[0] + tb * dir[0], origin[1] + tb * dir[1], origin[2] + tb * dir[2]];
    const na = surfaceNormal(a, p);
    const nb = surfaceNormal(b, p);
    for (let c = 0; c < 3; c++) near(na[c], nb[c], tol, `${label}: normal ${i}.${c}`);
  }
}

test('a biconic with equal radii is the sphere of that radius', () => {
  for (const r of [25, -40, 300]) {
    const sphere = { type: 'sphere', radius: r, vertexZ: 3, semiDiameter: 12 };
    sameSurface(biconic(r, r), sphere, 1e-10, `R ${r}`);
    for (let i = 0; i <= 10; i++) near(surfaceSagZ(biconic(r, r), 0.7 * i, -0.5 * i), surfaceSagZ(sphere, 0.7 * i, -0.5 * i), 1e-12, `sag ${i}`);
  }
  // Equal radii and equal conics give the conic of revolution of the asphere, at any frame rotation.
  const asphere = { type: 'asphere', radius: 30, conic: -0.6, coefficients: [], vertexZ: 3, semiDiameter: 12 };
  sameSurface(biconic(30, 30, { conicX: -0.6, conicY: -0.6, axis: 0.7 }), asphere, 1e-10, 'conic');
});

test('a biconic flat in one section is the cylinder of the other radius, at any axis', () => {
  for (const axis of [0, Math.PI / 2, 0.35]) {
    for (const r of [30, -22]) {
      const cylinder = { type: 'cylinder', radius: r, axis, vertexZ: 3, semiDiameter: 12 };
      sameSurface(biconic(r, 0, { axis }), cylinder, 1e-10, `cylinder R ${r} axis ${axis}`);
    }
  }
  // radiusY alone puts the power along the frame's y direction, the cylinder of axis + pi / 2.
  sameSurface(biconic(0, 30, { axis: 0.2 }), { type: 'cylinder', radius: 30, axis: 0.2 + Math.PI / 2, vertexZ: 3, semiDiameter: 12 }, 1e-10, 'y power');
});

test('Newton iteration on a strongly toric biconic converges to a point on the surface with the gradient normal', () => {
  const surfaces = [
    biconic(18, -45, { conicX: -0.8, conicY: 0.5, semiDiameter: 12 }),
    biconic(-15, 60, { axis: 0.6, conicX: 0.3 }),
    biconic(14, 1e5, { axis: -1.1 }),
  ];
  for (const [k, s] of surfaces.entries()) {
    let hits = 0;
    for (const [i, { origin, dir }] of rayFan(300, 11).entries()) {
      const t = intersectSurface(s, origin, dir, true);
      if (t < 0) continue;
      hits++;
      const p = [origin[0] + t * dir[0], origin[1] + t * dir[1], origin[2] + t * dir[2]];
      const g = biconicSag(s, p[0], p[1]);
      near(p[2] - s.vertexZ, g.sag, 1e-10, `surface ${k} ray ${i} on the sag`);
      // The gradient matches central differences of the sag.
      const e = 1e-6;
      const gx = (biconicSag(s, p[0] + e, p[1]).sag - biconicSag(s, p[0] - e, p[1]).sag) / (2 * e);
      const gy = (biconicSag(s, p[0], p[1] + e).sag - biconicSag(s, p[0], p[1] - e).sag) / (2 * e);
      near(g.gx, gx, 1e-6, `surface ${k} ray ${i} gx`);
      near(g.gy, gy, 1e-6, `surface ${k} ray ${i} gy`);
      const n = surfaceNormal(s, p);
      const l = Math.hypot(gx, gy, 1);
      near(n[2], -1 / l, 1e-6, `surface ${k} ray ${i} normal`);
    }
    assert.ok(hits >= 290, `surface ${k}: ${hits} of 300 rays hit`);
  }
});

// Thick lens focal length of a singlet in air: 1 / f = (n - 1) (c1 - c2 + (n - 1) d c1 c2 / n) (Smith, Modern Optical Engineering, chapter 2).
function thickLensEfl(n, r1, r2, d) {
  const c1 = r1 ? 1 / r1 : 0;
  const c2 = r2 ? 1 / r2 : 0;
  return 1 / ((n - 1) * (c1 - c2 + ((n - 1) * d * c1 * c2) / n));
}

test('a biconic singlet has the thick lens focal length in each section, paraxially and by real near axis rays', () => {
  const n = 1.62;
  const d = 6;
  const glass = { n, v: 1e9 };
  for (const [r1x, r1y, r2x, r2y] of [[40, 90, -120, -70], [35, 0, 0, -50], [60, 60, -60, -60]]) {
    const lens = { surfaces: layoutSurfaces([
      { type: 'stop', radius: 0, thickness: 2, glass: 'air', semiDiameter: 8 },
      { type: 'biconic', radius: 0, radiusX: r1x, radiusY: r1y, conicX: 0, conicY: 0, axis: 0, thickness: d, glass, semiDiameter: 12 },
      { type: 'biconic', radius: 0, radiusX: r2x, radiusY: r2y, conicX: 0, conicY: 0, axis: 0, thickness: 50, glass: 'air', semiDiameter: 12 },
    ]) };
    const p = paraxialTrace(lens, 587.56);
    near(p.eflX, thickLensEfl(n, r1x, r2x, d), 1e-9 * Math.abs(p.eflX), `eflX ${r1x} ${r2x}`);
    near(p.eflY, thickLensEfl(n, r1y, r2y, d), 1e-9 * Math.abs(p.eflY), `eflY ${r1y} ${r2y}`);
    const h = 0.005;
    const rx = traceRay(lens, [h, 0, -10], [0, 0, 1], 587.56, null);
    const ry = traceRay(lens, [0, h, -10], [0, 0, 1], 587.56, null);
    near((-h * rx.dir[2]) / rx.dir[0], p.eflX, 1e-4 * Math.abs(p.eflX), 'traced eflX');
    near((-h * ry.dir[2]) / ry.dir[1], p.eflY, 1e-4 * Math.abs(p.eflY), 'traced eflY');
  }
  // A frame turned by 90 degrees swaps the sections.
  const turned = { surfaces: layoutSurfaces([
    { type: 'stop', radius: 0, thickness: 2, glass: 'air', semiDiameter: 8 },
    { type: 'biconic', radius: 0, radiusX: 40, radiusY: 90, conicX: 0, conicY: 0, axis: Math.PI / 2, thickness: d, glass, semiDiameter: 12 },
    { type: 'flat', radius: 0, thickness: 50, glass: 'air', semiDiameter: 12 },
  ]) };
  const pt = paraxialTrace(turned, 587.56);
  near(pt.eflY, thickLensEfl(n, 40, 0, d), 1e-9 * pt.eflY, 'turned eflY');
  near(pt.eflX, thickLensEfl(n, 90, 0, d), 1e-9 * pt.eflX, 'turned eflX');
});

test('biconic rigs validate, normalize with defaults, and reject bad fields', () => {
  const rig = defaultRig();
  rig.lens.surfaces[1] = { type: 'biconic', radiusX: 60, radiusY: 45, thickness: 5, glass: 'N-BK7', semiDiameter: 12 };
  assert.deepEqual(validateRig(rig), { ok: true, errors: [], warnings: [] });
  const n = normalizeRig(rig);
  const s = n.lens.surfaces[1];
  assert.deepEqual([s.radius, s.conicX, s.conicY, s.axis], [0, 0, 0, 0]);
  assert.deepEqual(normalizeRig(n), n);
  const bad = [
    [(r) => { r.lens.surfaces[1].radius = 10; }, /surfaces\[1\]\.radius/],
    [(r) => { r.lens.surfaces[1].radiusX = 0; r.lens.surfaces[1].radiusY = 0; }, /nonzero radiusX or radiusY/],
    [(r) => { delete r.lens.surfaces[1].radiusY; }, /surfaces\[1\]\.radiusY/],
    [(r) => { r.lens.surfaces[1].conicX = 'x'; }, /surfaces\[1\]\.conicX/],
    [(r) => { r.lens.surfaces[1].radiusY = 11; }, /surfaces\[1\]\.semiDiameter/],
    [(r) => { r.lens.surfaces[1].axis = null; }, /surfaces\[1\]\.axis/],
  ];
  for (const [mutate, pattern] of bad) {
    const r = structuredClone(rig);
    mutate(r);
    const v = validateRig(r);
    assert.equal(v.ok, false);
    assert.ok(v.errors.some((e) => pattern.test(e)), `${pattern} in ${v.errors}`);
  }
});

test('packSurfaces lays out the biconic fields that trace.wgsl reads', () => {
  const lens = { surfaces: layoutSurfaces([
    { type: 'biconic', radius: 0, radiusX: 25, radiusY: -40, conicX: -0.5, conicY: 0.25, axis: 0.3, thickness: 1, glass: 'air', semiDiameter: 5, coating: { type: 'none' } },
  ]) };
  const u = new Uint32Array(packSurfaces(lens));
  const f = new Float32Array(u.buffer);
  assert.equal(u[0], 5);
  assert.deepEqual([f[1], f[8], f[12], f[13]], [25, -0.5, -40, 0.25]);
  assert.deepEqual([f[9], f[10]], [Math.fround(Math.cos(0.3)), Math.fround(Math.sin(0.3))]);
});
