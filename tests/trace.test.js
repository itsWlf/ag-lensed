import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fresnel, fresnelSP, mediumIndices, refract, reflect, intersectSurface, encounterSequence, traceRay, propagateToZ, sensorReflectance, irCutReflectance } from '../core/trace.js';
import { normalizeRig, defaultRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { readJSON, near } from './fixtures/helpers.js';

const QW = { type: 'quarterwave', n: 1.38, lambda: 550 };

test('Fresnel at normal incidence equals ((n1 - n2) / (n1 + n2))^2', () => {
  for (const [n1, n2] of [[1, 1.5], [1.5, 1], [1, 1.8], [1.6, 1.7]]) {
    const { R, T } = fresnel(n1, n2, 1, { type: 'none' }, 550);
    near(R, ((n1 - n2) / (n1 + n2)) ** 2, 1e-15, `R ${n1} ${n2}`);
    near(R + T, 1, 1e-15, 'R + T');
  }
});

test('R + T = 1 everywhere, coated and uncoated, including past the critical angle', () => {
  for (const coating of [{ type: 'none' }, QW, undefined]) {
    for (const [n1, n2] of [[1, 1.5], [1.5, 1], [1, 1.9], [1.9, 1], [1.5, 1.7]]) {
      for (let i = 0; i <= 90; i++) {
        const cosI = Math.cos((i * Math.PI) / 180);
        for (const lambda of [400, 550, 700]) {
          const { R, T } = fresnel(n1, n2, cosI, coating, lambda);
          assert.ok(R >= 0 && R <= 1 && T >= 0 && T <= 1);
          near(R + T, 1, 1e-15, 'R + T');
        }
      }
    }
  }
});

test('Fresnel is total past the critical angle and goes to 1 at grazing incidence', () => {
  const crit = Math.asin(1 / 1.5);
  assert.equal(fresnel(1.5, 1, Math.cos(crit + 0.01), { type: 'none' }, 550).R, 1);
  near(fresnel(1, 1.5, 0, { type: 'none' }, 550).R, 1, 1e-12, 'grazing');
});

test('quarter wave coating cuts normal reflectance and matches the ideal quarter wave layer at its design wavelength', () => {
  const n2 = 1.5168;
  const bare = fresnel(1, n2, 1, { type: 'none' }, 550).R;
  const coated = fresnel(1, n2, 1, QW, 550).R;
  assert.ok(coated < bare / 2);
  // Exact single layer at a quarter wave: R = ((n0 n2 - n1^2) / (n0 n2 + n1^2))^2 (Hecht, Optics, section 9.9).
  const ideal = ((n2 - 1.38 * 1.38) / (n2 + 1.38 * 1.38)) ** 2;
  near(coated, ideal, 2e-4, 'coated R');
  // Off the design wavelength the coating reflects more.
  assert.ok(fresnel(1, n2, 1, QW, 420).R > coated);
  assert.ok(fresnel(1, n2, 1, QW, 700).R > coated);
  // A layer of index sqrt(n2) nearly cancels reflection.
  const matched = { type: 'quarterwave', n: Math.sqrt(n2), lambda: 550 };
  assert.ok(fresnel(1, n2, 1, matched, 550).R < 1e-5);
  // The two beam model is close to, but not exactly, symmetric in the direction of travel.
  near(fresnel(n2, 1, 1, QW, 550).R, coated, 0.05 * coated, 'reversed');
});

test('refraction reproduces Snell at a sample of angles and returns null past the critical angle', () => {
  const normal = [0, 0, -1];
  for (const [n1, n2] of [[1, 1.5], [1.5, 1], [1.2, 1.8]]) {
    for (let deg = 0; deg < 89; deg += 7) {
      const th = (deg * Math.PI) / 180;
      const dir = [Math.sin(th), 0, Math.cos(th)];
      const out = refract(dir, normal, n1, n2);
      const s = (n1 / n2) * Math.sin(th);
      if (s >= 1) {
        assert.equal(out, null, `${n1} ${n2} ${deg}`);
        continue;
      }
      near(Math.hypot(...out), 1, 1e-12, 'unit');
      near(n1 * Math.sin(th), n2 * out[0], 1e-12, `Snell ${n1} ${n2} ${deg}`);
      assert.ok(out[2] > 0);
    }
  }
  // The normal may face either way.
  const a = refract([0.3, 0, Math.sqrt(1 - 0.09)], [0, 0, -1], 1, 1.5);
  const b = refract([0.3, 0, Math.sqrt(1 - 0.09)], [0, 0, 1], 1, 1.5);
  for (let c = 0; c < 3; c++) near(a[c], b[c], 1e-15, 'orientation');
});

test('reflect mirrors the normal component', () => {
  assert.deepEqual(reflect([0.6, 0, 0.8], [0, 0, -1]), [0.6, 0, -0.8]);
});

test('hemisphere root: a concave first surface hit from far away returns the cap at the vertex', () => {
  // Radius -20 puts the center at z = -20, so the sphere spans z = -40 to 0 and the nearest root is the far side at z = -40.
  const surface = { type: 'sphere', radius: -20, vertexZ: 0, semiDiameter: 10 };
  const t = intersectSurface(surface, [0, 0, -1000], [0, 0, 1], true);
  near(t, 1000, 1e-9, 'axial t');
  const tOff = intersectSurface(surface, [5, 0, -1e6], [0, 0, 1], true);
  near(-1e6 + tOff, -20 + Math.sqrt(400 - 25), 1e-6, 'off axis z');
  // Convex surface from far away, and a backward ray after a reflection.
  const convex = { type: 'sphere', radius: 30, vertexZ: 5, semiDiameter: 10 };
  near(intersectSurface(convex, [0, 0, -500], [0, 0, 1], true), 505, 1e-9, 'convex');
  near(intersectSurface(convex, [0, 0, 50], [0, 0, -1], false), 45, 1e-9, 'backward');
  // A miss returns -1.
  assert.equal(intersectSurface(surface, [50, 0, -10], [0, 0, 1], true), -1);
});

test('flat and stop surfaces intersect their plane', () => {
  const stop = { type: 'stop', radius: 0, vertexZ: 7, semiDiameter: 4 };
  near(intersectSurface(stop, [0, 0, 0], [0, 0.6, 0.8], true), 7 / 0.8, 1e-12, 'stop');
  assert.equal(intersectSurface(stop, [0, 0, 10], [0, 0, 1], true), -1);
});

test('encounterSequence for the direct path and a ghost', () => {
  const lens = { surfaces: [{ type: 'sphere' }, { type: 'sphere' }, { type: 'stop' }, { type: 'sphere' }, { type: 'sphere' }] };
  assert.deepEqual(encounterSequence(lens, null).map((e) => e.surface), [0, 1, 2, 3, 4]);
  const seq = encounterSequence(lens, { reflectAt: [3, 1] });
  assert.deepEqual(seq.map((e) => e.surface), [0, 1, 2, 3, 2, 1, 2, 3, 4]);
  assert.deepEqual(seq.map((e) => e.reflect), [false, false, false, true, false, true, false, false, false]);
  assert.deepEqual(seq.map((e) => e.forward), [true, true, true, true, false, false, true, true, true]);
  assert.throws(() => encounterSequence(lens, { reflectAt: [2, 0] }), /stop/);
  assert.throws(() => encounterSequence(lens, { reflectAt: [1, 3] }));
});

// The double Gauss with the sensor on the paraxial image of its focus distance (sensor.focusPlane "paraxial").
const rig = normalizeRig({ ...readJSON('lenses/dgauss.50mm.json'), sensor: { ...readJSON('lenses/dgauss.50mm.json').sensor, focusPlane: 'paraxial' } });
const lens = rig.lens;

test('an axial ray stays on the axis and transmits most of its energy', () => {
  const r = traceRay(lens, [0, 0, -10], [0, 0, 1], 550, null);
  assert.ok(r.alive);
  near(r.pos[0], 0, 1e-12, 'x');
  near(r.dir[2], 1, 1e-12, 'dir z');
  assert.deepEqual(r.stopUV, [0, 0]);
  assert.ok(r.throughput > 0.9 && r.throughput < 1);
});

test('parallel rays from infinity focus near the auto focused sensor plane', () => {
  const z = rig.sensor.z;
  const px = paraxialTrace(lens, 550);
  const h = 0.05 * px.entrancePupilRadius;
  const r = traceRay(lens, [h, 0, -10], [0, 0, 1], 550, null);
  near(propagateToZ(r.pos, r.dir, z)[0], 0, 1e-4, 'paraxial ray at focus');
  // A ray at 70 percent of the pupil lands within 0.05 mm of the axis, the residual being spherical aberration.
  const r2 = traceRay(lens, [0.7 * px.entrancePupilRadius, 0, -10], [0, 0, 1], 550, null);
  assert.ok(r2.alive);
  assert.ok(Math.abs(propagateToZ(r2.pos, r2.dir, z)[0]) < 0.05);
});

test('rays outside a semi diameter are vignetted with zero throughput', () => {
  const r = traceRay(lens, [13, 0, -10], [0, 0, 1], 550, null);
  assert.equal(r.alive, false);
  assert.equal(r.throughput, 0);
});

test('stopUV is the stop hit divided by the stop semi diameter', () => {
  const px = paraxialTrace(lens, 550);
  const r = traceRay(lens, [0.5 * px.entrancePupilRadius, 0, -10], [0, 0, 1], 550, null);
  near(r.stopUV[0], 0.5, 0.01, 'stop u');
  near(r.stopUV[1], 0, 1e-12, 'stop v');
});

test('a ghost path carries two reflections worth of energy and ends traveling toward the sensor', () => {
  const direct = traceRay(lens, [1, 0, -10], [0, 0, 1], 550, null);
  const ghost = traceRay(lens, [1, 0, -10], [0, 0, 1], 550, { reflectAt: [4, 1] });
  assert.ok(ghost.alive);
  assert.ok(ghost.dir[2] > 0);
  assert.ok(ghost.throughput > 0 && ghost.throughput < 1e-3 * direct.throughput);
});

test('dispersion: the focus moves with wavelength', () => {
  const zBlue = paraxialTrace(lens, 450).backFocusZ;
  const zRed = paraxialTrace(lens, 650).backFocusZ;
  assert.ok(Math.abs(zBlue - zRed) > 1e-3);
});

test('sensorReflectance is flat without an IR cut filter and adds the filter edge with one', () => {
  const plane = { z: 50, reflectance: 0.04, irCut: { enabled: false, edgeNm: 650, widthNm: 10, reflectance: 0.9 } };
  for (const lambda of [400, 550, 700]) assert.equal(sensorReflectance(plane, lambda), 0.04);
  plane.irCut.enabled = true;
  near(irCutReflectance(plane, 650), 0.45, 1e-12);
  // 10 and 90 percent of the maximum lie 2.197 widths either side of the edge.
  near(irCutReflectance(plane, 650 - 10 * Math.log(9)), 0.09, 1e-9);
  near(irCutReflectance(plane, 650 + 10 * Math.log(9)), 0.81, 1e-9);
  near(sensorReflectance(plane, 650), 0.45 + 0.55 * 0.55 * 0.04, 1e-12);
  assert.ok(sensorReflectance(plane, 450) < 0.0401 && sensorReflectance(plane, 450) > 0.0399);
  assert.ok(sensorReflectance(plane, 700) > 0.89);
});

test('a sensor reflection ghost carries the IR cut filter spectrum', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  const flat = normalizeRig(raw);
  raw.sensor = { ...raw.sensor, irCut: { enabled: true, edgeNm: 650, widthNm: 10, reflectance: 0.9 } };
  const ir = normalizeRig(raw);
  assert.deepEqual(ir.lens.sensorPlane.irCut, raw.sensor.irCut);
  const path = { reflectAt: [flat.lens.surfaces.length, flat.lens.surfaces.length - 1] };
  const origin = [0.5, 0.3, -20];
  const dir = [0, 0, 1];
  for (const lambda of [450, 650, 700]) {
    const a = traceRay(flat.lens, origin, dir, lambda, path);
    const b = traceRay(ir.lens, origin, dir, lambda, path);
    assert.ok(a.alive && b.alive);
    const want = sensorReflectance(ir.lens.sensorPlane, lambda) / 0.04;
    near(b.throughput / a.throughput, want, 1e-9 * want, `ratio at ${lambda}`);
  }
});

test('a path keeps the s and p polarizations apart and averages them at the end', () => {
  // A plane parallel plate of N-BK7 in air, with the ray reflecting at its back face and again at its front face, at 60 degrees of incidence.
  const rig = normalizeRig({
    ...defaultRig(),
    lens: {
      surfaces: [
        { type: 'flat', radius: 0, thickness: 5, glass: 'N-BK7', semiDiameter: 60, coating: { type: 'none' } },
        { type: 'flat', radius: 0, thickness: 5, glass: 'air', semiDiameter: 60, coating: { type: 'none' } },
        { type: 'stop', radius: 0, thickness: 5, glass: 'air', semiDiameter: 60 },
      ],
    },
    sensor: { ...defaultRig().sensor, z: 40 },
  });
  const lens = rig.lens;
  const n = mediumIndices(lens, 550);
  const theta = (60 * Math.PI) / 180;
  const dir = [Math.sin(theta), 0, Math.cos(theta)];
  const r = traceRay(lens, [-20 * Math.tan(theta), 0, -20], dir, 550, { reflectAt: [1, 0] });
  assert.ok(r.alive);
  // Inside the glass the angle follows Snell's law, and the plate's faces see the same angles from either side.
  const cosOut = Math.cos(theta);
  const cosIn = Math.sqrt(1 - (Math.sin(theta) / n[1]) ** 2);
  const [rsFront, rpFront] = fresnelSP(1, n[1], cosOut, { type: 'none' }, 550);
  const [rsBack, rpBack] = fresnelSP(n[1], 1, cosIn, { type: 'none' }, 550);
  near(rsFront, rsBack, 1e-12, 'the same interface from both sides reflects alike, s');
  near(rpFront, rpBack, 1e-12, 'the same interface from both sides reflects alike, p');
  // Path: transmit in at the front, reflect at the back, reflect at the front, transmit out at the back.
  const ts = (1 - rsFront) * rsBack * rsFront * (1 - rsBack);
  const tp = (1 - rpFront) * rpBack * rpFront * (1 - rpBack);
  near(r.throughput, 0.5 * (ts + tp), 1e-12, 'mean of the polarization products');
  // The product of per encounter means is below the mean of the products, and at 60 degrees on glass by a wide margin.
  const mean = fresnel(1, n[1], cosOut, { type: 'none' }, 550).R;
  const ofMeans = (1 - mean) ** 2 * mean ** 2;
  assert.ok(r.throughput > 1.3 * ofMeans, `${r.throughput} vs product of means ${ofMeans}`);
  // fresnel is the mean of fresnelSP for one encounter.
  near(mean, 0.5 * (rsFront + rpFront), 1e-15, 'fresnel is the mean of fresnelSP');
});
