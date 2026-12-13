import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  glareProfile, glareGeometry, glareNormalization, glareDensity, glareKernel, glareKernelAt, encircledEnergy, glareSources, emitterEnergy, glareCenter,
} from '../core/glare.js';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { readJSON, near } from './fixtures/helpers.js';
import { chiefRayImage } from '../core/starburst.js';

const dgauss = () => normalizeRig(readJSON('lenses/dgauss.50mm.json'));

function layerSize(rig, scale) {
  return [Math.round(rig.sensor.cols * scale), Math.round(rig.sensor.rows * scale)];
}

// Radius inside which the kernel holds half its energy, by bisection.
function halfEnergyRadius(kernel) {
  let lo = 0;
  let hi = kernel.extentMm;
  for (let i = 0; i < 40; i++) {
    const mid = 0.5 * (lo + hi);
    if (encircledEnergy(kernel, mid) < 0.5 * kernel.fraction) lo = mid;
    else hi = mid;
  }
  return 0.5 * (lo + hi);
}

test('rig defaults fill glare for an old rig and validation rejects bad values', () => {
  const old = defaultRig();
  delete old.glare;
  const r = normalizeRig(old);
  assert.deepEqual(r.glare, { enabled: true, gain: 1, fraction: 0.002, exponent: 2.5, thetaZero: 0.05, veil: 0.00025 });
  const partial = defaultRig();
  partial.glare = { gain: 2 };
  assert.equal(normalizeRig(partial).glare.gain, 2);
  assert.equal(normalizeRig(partial).glare.exponent, 2.5);
  for (const bad of [{ fraction: -0.1 }, { fraction: 2 }, { exponent: 0 }, { thetaZero: 0 }, { veil: -1 }, { enabled: 'yes' }]) {
    const rig = defaultRig();
    Object.assign(rig.glare, bad);
    assert.equal(validateRig(rig).ok, false, JSON.stringify(bad));
  }
});

test('the profile is the power law 1 / (theta^2 + theta0^2)^(n / 2)', () => {
  near(glareProfile(0, 2.5, 0.01), Math.pow(0.01, -2.5), 1e-6 * Math.pow(0.01, -2.5));
  // Far outside the core the profile falls as theta^-n.
  const ratio = glareProfile(0.2, 3, 1e-4) / glareProfile(0.1, 3, 1e-4);
  near(ratio, 1 / 8, 1e-4);
});

test('the normalized density integrates to glare.fraction over the support', () => {
  const rig = dgauss();
  const geo = glareGeometry(rig, rig.sensor.cols, rig.sensor.rows);
  const norm = glareNormalization(geo);
  // Plain midpoint rule on a fine linear grid, independent of the logarithmic quadrature in core/glare.js.
  const steps = 400000;
  const dr = geo.radiusMm / steps;
  let sum = 0;
  for (let i = 0; i < steps; i++) {
    const r = (i + 0.5) * dr;
    sum += 2 * Math.PI * r * glareDensity(r, geo, norm) * dr;
  }
  near(sum, rig.glare.fraction, 0.01 * rig.glare.fraction, 'density integral');
});

test('the kernel texture integrates to glare.fraction within 1 percent', () => {
  const rig = dgauss();
  for (const scale of [0.25, 1]) {
    const [cols, rows] = layerSize(rig, scale);
    const k = glareKernel(rig, cols, rows);
    near(encircledEnergy(k, k.extentMm), rig.glare.fraction, 0.01 * rig.glare.fraction, `radial integral at ghostScale ${scale}`);
  }
});

test('point samples at layer pixel centers sum to glare.fraction within 1 percent', () => {
  const rig = dgauss();
  const [cols, rows] = layerSize(rig, 0.25);
  const k = glareKernel(rig, cols, rows);
  const pw = rig.sensor.width / cols;
  const ph = rig.sensor.height / rows;
  const n = Math.ceil(k.extentMm / Math.min(pw, ph)) + 1;
  for (const [ox, oy] of [[0, 0], [0.5, 0.5], [0.27, 0.71]]) {
    let sum = 0;
    for (let j = -n; j <= n; j++) {
      for (let i = -n; i <= n; i++) sum += glareKernelAt(k, Math.hypot((i - ox) * pw, (j - oy) * ph));
    }
    near(sum * pw * ph, rig.glare.fraction, 0.01 * rig.glare.fraction, `pixel sum at offset ${ox}, ${oy}`);
  }
});

test('doubling the exponent narrows the halo', () => {
  const rig = dgauss();
  const [cols, rows] = layerSize(rig, 0.25);
  const wide = glareKernel(rig, cols, rows);
  const steep = structuredClone(rig);
  steep.glare.exponent = 2 * rig.glare.exponent;
  const narrow = glareKernel(steep, cols, rows);
  assert.ok(halfEnergyRadius(narrow) < 0.7 * halfEnergyRadius(wide), 'half energy radius');
  // The tail at a quarter of the frame width holds much less energy.
  const r = 0.25 * rig.sensor.width;
  assert.ok(glareKernelAt(narrow, r) < 0.1 * glareKernelAt(wide, r), 'tail value');
});

test('fraction scales the kernel and the support follows the sensor diagonal', () => {
  const rig = dgauss();
  const k1 = glareKernel(rig, 480, 320);
  const twice = structuredClone(rig);
  twice.glare.fraction = 2 * rig.glare.fraction;
  const k2 = glareKernel(twice, 480, 320);
  near(glareKernelAt(k2, 3) / glareKernelAt(k1, 3), 2, 1e-6);
  near(k1.radiusMm, Math.hypot(rig.sensor.width, rig.sensor.height), 1e-9);
  assert.equal(glareKernelAt(k1, k1.extentMm + 1), 0);
});

test('halos and the veil count every emitter, in or out of frame, scaled by gain', () => {
  const rig = dgauss();
  const efl = Math.abs(paraxialTrace(rig.lens, 550).efl);
  // One emitter on axis and one well outside the frame on the right.
  const out = Math.atan(rig.sensor.width / efl);
  const emitters = [
    { dir: [0, 0, -1], radiance: [10000, 10000, 10000], angularRadius: 0.002, inFrame: true },
    { dir: [Math.sin(out), 0, -Math.cos(out)], radiance: [5000, 4000, 3000], angularRadius: 0.002, inFrame: false },
  ];
  const src = glareSources(rig, emitters);
  assert.equal(src.halos.length, 2);
  // The out of frame emitter's halo is centered beyond the left frame edge, since the image is inverted.
  assert.ok(src.halos[1].x < -0.5 * rig.sensor.width, `halo x ${src.halos[1].x}`);
  const e0 = emitterEnergy(rig, emitters[0], efl);
  const e1 = emitterEnergy(rig, emitters[1], efl);
  const area = rig.sensor.width * rig.sensor.height;
  for (let c = 0; c < 3; c++) near(src.veil[c], (rig.glare.veil * (e0[c] + e1[c])) / area, 1e-9 * src.veil[c]);
  const loud = structuredClone(rig);
  loud.glare.gain = 3;
  const src3 = glareSources(loud, emitters);
  near(src3.veil[0] / src.veil[0], 3, 1e-9);
  near(src3.halos[0].color[1] / src.halos[0].color[1], 3, 1e-9);
});

test('glare halos of an anamorphic lens sit on the chief ray image, with the x z focal length in the pinhole fallback', () => {
  // The ARRI Zeiss Master Anamorphic 100mm lookalike: the ray aimed at the y z entrance pupil is vignetted at 4.39 degrees, so chiefRayImage must find the x start itself.
  const rig = normalizeRig(readJSON('lenses/lookalike/arri-zeiss-master-anamorphic/arri-zeiss-master-anamorphic.100mm.json'));
  const p = paraxialTrace(rig.lens, 550);
  for (const [ax, ay] of [[-4.39, -0.66], [-8, 3]]) {
    const tx = Math.tan((ax * Math.PI) / 180);
    const ty = Math.tan((ay * Math.PI) / 180);
    const l = Math.hypot(tx, ty, 1);
    const e = { dir: [tx / l, ty / l, -1 / l], distanceMm: 1e9, radiance: [1, 1, 1], angularRadius: 0.001 };
    const hit = chiefRayImage(rig, e);
    assert.ok(hit, `chief ray at ${ax}, ${ay}`);
    assert.ok(Math.abs(Math.abs(hit.x) / Math.abs(p.eflX * tx) - 1) < 0.02, `x ${hit.x} vs eflX tan ${p.eflX * tx}`);
    assert.ok(Math.abs(Math.abs(hit.y) / Math.abs(p.eflY * ty) - 1) < 0.02, `y ${hit.y} vs eflY tan ${p.eflY * ty}`);
    const [x, y] = glareCenter(rig, e, Math.abs(p.efl), Math.abs(p.eflX));
    near(x, hit.x, 1e-9, 'glare x');
    near(y, hit.y, 1e-9, 'glare y');
  }
  // An emitter behind the lens plane has no chief ray, so the fallback pinhole is used with eflX for x.
  const rig2 = normalizeRig(readJSON('lenses/lookalike/arri-zeiss-master-anamorphic/arri-zeiss-master-anamorphic.100mm.json'));
  rig2.sensor.z = -1e6;
  const e2 = { dir: [0.1, 0.05, -1] };
  const [fx, fy] = glareCenter(rig2, e2, 100, 50);
  near(fx, -5, 1e-6, 'fallback x');
  near(fy, -5, 1e-6, 'fallback y');
});
