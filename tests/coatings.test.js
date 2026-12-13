// Multilayer coatings: the characteristic matrix method against closed forms and an independent complex implementation, presets against their targets, and validation.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fresnel, stackReflectanceSP, traceRay } from '../core/trace.js';
import {
  MAX_COATING_LAYERS, MATERIALS, COATING_PRESETS, COATING_PRESET_NAMES, materialIndex, quarterWaveNm, resolveCoating, coatingErrors,
} from '../core/coatings.js';
import { indexAt } from '../core/glass.js';
import { cmf } from '../core/color.js';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';

const DEG = Math.PI / 180;

// Reflectance of a stack from n1 into n2 at incidence angle theta (radians), through fresnel.
function R(coating, n1, n2, theta, lambdaNm, fromOuter = true) {
  return fresnel(n1, n2, Math.cos(theta), coating, lambdaNm, fromOuter).R;
}

// Complex numbers as [re, im].
const cAdd = (a, b) => [a[0] + b[0], a[1] + b[1]];
const cSub = (a, b) => [a[0] - b[0], a[1] - b[1]];
const cMul = (a, b) => [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]];
const cDiv = (a, b) => {
  const d = b[0] * b[0] + b[1] * b[1];
  return [(a[0] * b[0] + a[1] * b[1]) / d, (a[1] * b[0] - a[0] * b[1]) / d];
};
const cAbs2 = (a) => a[0] * a[0] + a[1] * a[1];
const cSqrt = (x) => (x >= 0 ? [Math.sqrt(x), 0] : [0, Math.sqrt(-x)]);
const cCos = (z) => [Math.cos(z[0]) * Math.cosh(z[1]), -Math.sin(z[0]) * Math.sinh(z[1])];
const cSin = (z) => [Math.sin(z[0]) * Math.cosh(z[1]), Math.cos(z[0]) * Math.sinh(z[1])];
const I = [0, 1];

// Independent reference: the textbook characteristic matrix in complex arithmetic with admittances n cos(theta) (s) and n / cos(theta) (p), after Macleod, Thin-Film Optical Filters, chapter 2.
// Returns {Rs, Rp, Ts, Tp} with T = 4 eta0 Re(etaS) / |eta0 B + C|^2, computed separately from R.
function referenceTMM(n1, n2, theta, layers, lambdaNm) {
  const s2 = (n1 * Math.sin(theta)) ** 2;
  const out = {};
  for (const pol of ['s', 'p']) {
    const eta = (n, cos) => (pol === 's' ? cMul([n, 0], cos) : cDiv([n, 0], cos));
    let m = [[[1, 0], [0, 0]], [[0, 0], [1, 0]]];
    for (const layer of layers) {
      const n = layer.material ? materialIndex(layer.material, lambdaNm) : layer.n;
      const cos = cSqrt(1 - s2 / (n * n));
      const delta = cMul([(2 * Math.PI * n * layer.thicknessNm) / lambdaNm, 0], cos);
      const e = eta(n, cos);
      const ml = [[cCos(delta), cDiv(cMul(I, cSin(delta)), e)], [cMul(cMul(I, e), cSin(delta)), cCos(delta)]];
      m = [
        [cAdd(cMul(m[0][0], ml[0][0]), cMul(m[0][1], ml[1][0])), cAdd(cMul(m[0][0], ml[0][1]), cMul(m[0][1], ml[1][1]))],
        [cAdd(cMul(m[1][0], ml[0][0]), cMul(m[1][1], ml[1][0])), cAdd(cMul(m[1][0], ml[0][1]), cMul(m[1][1], ml[1][1]))],
      ];
    }
    const e0 = eta(n1, [Math.cos(theta), 0]);
    const es = eta(n2, cSqrt(1 - s2 / (n2 * n2)));
    const B = cAdd(m[0][0], cMul(m[0][1], es));
    const C = cAdd(m[1][0], cMul(m[1][1], es));
    const den = cAdd(cMul(e0, B), C);
    const r = cDiv(cSub(cMul(e0, B), C), den);
    out[`R${pol}`] = cAbs2(r);
    out[`T${pol}`] = (4 * e0[0] * es[0]) / cAbs2(den);
  }
  return out;
}

test('a quarter wave layer at normal incidence gives R = ((n0 ns - n1^2) / (n0 ns + n1^2))^2', () => {
  for (const [n0, n1, ns, lambda] of [[1, 1.38, 1.52, 550], [1, 1.6, 1.9, 480], [1.5, 1.38, 1, 620]]) {
    const coating = { type: 'stack', layers: [{ n: n1, thicknessNm: lambda / (4 * n1) }] };
    const want = ((n0 * ns - n1 * n1) / (n0 * ns + n1 * n1)) ** 2;
    assert.ok(Math.abs(R(coating, n0, ns, 0, lambda) - want) < 1e-12, `n0 ${n0} n1 ${n1} ns ${ns}`);
  }
});

test('a half wave layer is absent at its design wavelength at normal incidence', () => {
  const bare = fresnel(1, 1.52, 1, { type: 'none' }, 550).R;
  for (const n of [1.38, 1.68, 2.15]) {
    const half = { type: 'stack', layers: [{ n, thicknessNm: 550 / (2 * n) }] };
    assert.ok(Math.abs(R(half, 1, 1.52, 0, 550) - bare) < 1e-12, `n ${n}`);
  }
  // A half wave added under a quarter wave leaves R at the design wavelength unchanged.
  const q = { n: 1.38, thicknessNm: 550 / (4 * 1.38) };
  const h = { n: 2.1, thicknessNm: 550 / (2 * 2.1) };
  assert.ok(Math.abs(R({ type: 'stack', layers: [q, h] }, 1, 1.52, 0, 550) - R({ type: 'stack', layers: [q] }, 1, 1.52, 0, 550)) < 1e-12);
});

test('an empty stack is the uncoated Fresnel reflectance at every angle', () => {
  const empty = { type: 'stack', layers: [] };
  for (let a = 0; a < 89; a += 7) {
    assert.ok(Math.abs(R(empty, 1, 1.6, a * DEG, 500) - R({ type: 'none' }, 1, 1.6, a * DEG, 500)) < 1e-12, `${a} deg`);
  }
});

test('the stack reflectance matches an independent complex implementation, which conserves energy, including evanescent layers', () => {
  const cases = [
    { n1: 1, n2: 1.52, layers: COATING_PRESETS['broadband-modern'].layers },
    { n1: 1, n2: 1.75, layers: COATING_PRESETS['multicoat-1970s'].layers },
    { n1: 1.8, n2: 1, layers: COATING_PRESETS['qhq-broadband'].layers.slice().reverse() },
    // Both outer media above the low index layer, so it is evanescent past 50 degrees.
    { n1: 1.8, n2: 1.85, layers: [{ n: 1.38, thicknessNm: 80 }, { n: 2.1, thicknessNm: 60 }, { n: 1.38, thicknessNm: 40 }] },
  ];
  let maxDiff = 0;
  let maxEnergy = 0;
  for (const c of cases) {
    const coating = { type: 'stack', layers: c.layers };
    for (let a = 0; a <= 80; a += 4) {
      const theta = a * DEG;
      if ((c.n1 / c.n2) * Math.sin(theta) >= 1) continue;
      for (const lambda of [400, 470, 550, 630, 700]) {
        const ref = referenceTMM(c.n1, c.n2, theta, c.layers, lambda);
        const ci = Math.cos(theta);
        const sin2I = 1 - ci * ci;
        const ct = Math.sqrt(1 - (c.n1 / c.n2) ** 2 * sin2I);
        const [rs, rp] = stackReflectanceSP(c.n1, c.n2, ci, ct, sin2I, coating, lambda);
        maxDiff = Math.max(maxDiff, Math.abs(rs - ref.Rs), Math.abs(rp - ref.Rp));
        maxEnergy = Math.max(maxEnergy, Math.abs(ref.Rs + ref.Ts - 1), Math.abs(ref.Rp + ref.Tp - 1));
        const f = fresnel(c.n1, c.n2, ci, coating, lambda);
        assert.ok(f.R >= 0 && f.R <= 1 && Math.abs(f.R + f.T - 1) < 1e-15);
      }
    }
  }
  assert.ok(maxDiff < 1e-12, `largest difference ${maxDiff}`);
  assert.ok(maxEnergy < 1e-12, `largest |R + T - 1| of the reference ${maxEnergy}`);
});

test('at Brewster incidence Rp is 0 for bare glass and for a layer matched to the substrate, and Rs is the Fresnel value', () => {
  const n2 = 1.6;
  const theta = Math.atan(n2);
  const ci = Math.cos(theta);
  const sin2I = 1 - ci * ci;
  const ct = Math.sqrt(1 - sin2I / (n2 * n2));
  const rs = (ci - n2 * ct) / (ci + n2 * ct);
  for (const layers of [[], [{ n: n2, thicknessNm: 123 }]]) {
    const [Rs, Rp] = stackReflectanceSP(1, n2, ci, ct, sin2I, { type: 'stack', layers }, 550);
    assert.ok(Rp < 1e-28, `Rp ${Rp}`);
    assert.ok(Math.abs(Rs - rs * rs) < 1e-14, `Rs ${Rs}`);
  }
  // A real coating does not keep Rp at 0 there.
  const [, Rp] = stackReflectanceSP(1, n2, ci, ct, sin2I, resolveCoating({ type: 'preset', name: 'single-mgf2' }), 550);
  assert.ok(Rp > 1e-4);
});

test('reflectance is the same from both sides of a lossless stack', () => {
  const coating = resolveCoating({ type: 'preset', name: 'multicoat-1970s' });
  for (let a = 0; a < 40; a += 5) {
    const t1 = a * DEG;
    const t2 = Math.asin(Math.sin(t1) / 1.6);
    const front = R(coating, 1, 1.6, t1, 520, true);
    const back = R(coating, 1.6, 1, t2, 520, false);
    assert.ok(Math.abs(front - back) < 1e-12, `${a} deg: ${front} ${back}`);
  }
});

test('the quarter wave model of Hullin 2011 agrees with the exact single layer stack within 0.002 in reflectance', () => {
  const qw = { type: 'quarterwave', n: 1.38, lambda: 550 };
  const stack = { type: 'stack', layers: [{ n: 1.38, thicknessNm: quarterWaveNm(1.38, 550) }] };
  let max = 0;
  for (let a = 0; a <= 60; a += 5) {
    for (const lambda of [400, 450, 500, 550, 600, 650, 700]) {
      max = Math.max(max, Math.abs(R(qw, 1, 1.52, a * DEG, lambda) - R(stack, 1, 1.52, a * DEG, lambda)));
    }
  }
  assert.ok(max < 0.002, `largest difference ${max}`);
});

test('material fits reproduce their sources', () => {
  // Malitson fused silica at the d line and Dodge MgF2 ordinary ray at the sodium D line.
  assert.ok(Math.abs(materialIndex('SiO2', 587.6) - 1.4585) < 1e-4);
  assert.ok(Math.abs(materialIndex('MgF2', 589.3) - 1.3777) < 1e-4);
  // Tabulated values of the cited refractiveindex.info entries.
  assert.ok(Math.abs(materialIndex('Ta2O5', 552) - 2.156609) < 1e-4);
  assert.ok(Math.abs(materialIndex('Al2O3', 520) - 1.68496) < 3e-4);
  assert.ok(Math.abs(materialIndex('TiO2', 546.180667) - 2.438679) < 3e-3);
  assert.ok(Math.abs(materialIndex('ZrO2', 523.98) - 2.1610) < 1e-4);
  assert.ok(Math.abs(materialIndex('HfO2', 550) - (1.875 + 6.28e-3 / 0.55 ** 2 + 5.8e-4 / 0.55 ** 4)) < 1e-12);
  for (const name of Object.keys(MATERIALS)) {
    for (let l = 380; l <= 750; l += 10) assert.ok(materialIndex(name, l) > 1, name);
  }
});

// Normal incidence reflectance of a preset on its substrate at a wavelength.
function presetR(name, lambda) {
  const p = COATING_PRESETS[name];
  return R(resolveCoating({ type: 'preset', name }), 1, indexAt(p.substrate, lambda), 0, lambda);
}

for (const name of COATING_PRESET_NAMES) {
  test(`preset ${name} meets its documented target and fits the layer limit`, () => {
    const p = COATING_PRESETS[name];
    assert.ok(p.layers.length <= MAX_COATING_LAYERS);
    assert.deepEqual(coatingErrors(resolveCoating({ type: 'preset', name })), []);
    assert.ok(p.source && p.notes && p.era && p.label);
    const t = p.target;
    if (t.at !== undefined) {
      const r = presetR(name, t.at);
      assert.ok(r >= t.R[0] && r <= t.R[1], `R(${t.at}) = ${r}`);
    } else {
      const values = [];
      for (let l = t.band[0]; l <= t.band[1]; l += 2) values.push(presetR(name, l));
      if (t.maxR !== undefined) assert.ok(Math.max(...values) <= t.maxR, `max ${Math.max(...values)}`);
      if (t.meanR !== undefined) {
        const mean = values.reduce((a, b) => a + b, 0) / values.length;
        assert.ok(mean <= t.meanR, `mean ${mean}`);
      }
    }
  });
}

// CIE 1931 xy of a ghost that reflects twice off surfaces with the same preset, for a flat spectrum: the spectrum R(lambda)^2.
function ghostXY(name) {
  let X = 0;
  let Y = 0;
  let Z = 0;
  for (let l = 400; l <= 700; l += 5) {
    const r = presetR(name, l);
    const w = cmf(l);
    X += w[0] * r * r;
    Y += w[1] * r * r;
    Z += w[2] * r * r;
  }
  return [X / (X + Y + Z), Y / (X + Y + Z)];
}

// Hue angle in degrees of a chromaticity around the equal energy white point (1/3, 1/3), and its distance from it.
function hue([x, y]) {
  return { angle: Math.atan2(y - 1 / 3, x - 1 / 3) / DEG, saturation: Math.hypot(x - 1 / 3, y - 1 / 3) };
}

test('vintage amber presets give amber ghosts and vintage magenta presets give magenta ghosts in CIE xy', () => {
  // A single layer tints weakly, so the saturation floor is 0.02 in xy.
  // Spectral locus hue angles around the white point: 600 nm is about 8 degrees and 575 nm about 52 degrees, so amber lies between 0 and 55 degrees.
  for (const name of ['vintage-amber-single', 'vintage-amber-double']) {
    const h = hue(ghostXY(name));
    assert.ok(h.angle > 0 && h.angle < 55 && h.saturation > 0.02, `${name}: ${JSON.stringify(h)}`);
  }
  // The purple line from 400 nm to 700 nm runs from about -125 to 0 degrees; magenta is its middle.
  for (const name of ['vintage-magenta-single', 'vintage-magenta-double']) {
    const h = hue(ghostXY(name));
    assert.ok(h.angle > -100 && h.angle < -40 && h.saturation > 0.02, `${name}: ${JSON.stringify(h)}`);
  }
  const [x, y] = ghostXY('vintage-amber-double');
  assert.ok(x > 0.45 && y > 0.33, `amber double xy ${x} ${y}`);
});

test('COATING_MAX_LAYERS in kernels/trace.wgsl equals MAX_COATING_LAYERS', () => {
  const wgsl = readFileSync(new URL('../kernels/trace.wgsl', import.meta.url), 'utf8');
  const m = /const COATING_MAX_LAYERS: u32 = (\d+)u;/.exec(wgsl);
  assert.ok(m);
  assert.equal(Number(m[1]), MAX_COATING_LAYERS);
});

test('a preset coating resolves during normalization and the normalized rig round trips', () => {
  const rig = defaultRig();
  rig.lens.surfaces[1].coating = { type: 'preset', name: 'multicoat-1970s' };
  rig.lens.surfaces[2].coating = { type: 'stack', layers: [{ material: 'MgF2', thicknessNm: 99.6 }, { n: 1.7, thicknessNm: 80 }] };
  const n = normalizeRig(rig);
  const c = n.lens.surfaces[1].coating;
  assert.equal(c.type, 'stack');
  assert.equal(c.preset, 'multicoat-1970s');
  assert.deepEqual(c.layers, COATING_PRESETS['multicoat-1970s'].layers);
  assert.deepEqual(normalizeRig(JSON.parse(JSON.stringify(n))).lens.surfaces, n.lens.surfaces);
  const r = traceRay(n.lens, [1, 0.5, -10], [0, 0, 1], 550);
  assert.ok(r.alive && r.throughput > 0.98 && r.throughput < 1);
});

test('coating validation names the field', () => {
  const bad = [
    [{ type: 'preset', name: 'nope' }, /coating: name/],
    [{ type: 'stack', layers: Array.from({ length: MAX_COATING_LAYERS + 1 }, () => ({ n: 1.4, thicknessNm: 10 })) }, /at most 16 layers/],
    [{ type: 'stack', layers: [{ material: 'Unobtainium', thicknessNm: 10 }] }, /layers\[0\]\.material/],
    [{ type: 'stack', layers: [{ material: 'MgF2', n: 1.38, thicknessNm: 10 }] }, /exactly one of material or n/],
    [{ type: 'stack', layers: [{ n: 0.9, thicknessNm: 10 }] }, /layers\[0\]\.n/],
    [{ type: 'stack', layers: [{ n: 1.4, thicknessNm: -1 }] }, /thicknessNm/],
    [{ type: 'mystery' }, /type: must be/],
  ];
  for (const [coating, pattern] of bad) {
    const rig = defaultRig();
    rig.lens.surfaces[1].coating = coating;
    const v = validateRig(rig);
    assert.equal(v.ok, false);
    assert.ok(v.errors.some((e) => e.startsWith('lens.surfaces[1].coating') && pattern.test(e)), v.errors.join('; '));
  }
});
