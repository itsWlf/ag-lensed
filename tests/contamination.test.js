import { test } from 'node:test';
import assert from 'node:assert/strict';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import {
  mulberry32, cc1246Count, cc1246Size, dustSizes, besselJ1, contaminationModel, transmissionAt, scatterFractions, dustHaloKernel, dustHaloAt,
  contaminationSources, scatterDensity, scatterExtent, streakReach, elementGeometry, SCATTER_SCRATCH, SCATTER_GAUSSIAN, SCATTER_KCORR, streakProfile, sourceSigma,
  lnGamma, kcorrShape, spreadOf, dustHaloRows, ARC_MAX_PIECES as ARC_PIECES_MAX,
  footprintCenter, sourceFractions, clearRadiusUv, smudgeAcross, ARC_PIECE_TURN, ARC_MAX_PIECES, WIPE_BINS, contaminationActive, specularShare, glareShare,
  MAX_DROPS, dropCone, coneAt, keptDisks, diskGlowAt, diskParticles, DISK_FIELD_NODES, DISK_PUPIL_NODES, diskRay, discShare, circleShare, diskWavelengths, DISK_CHANNELS, diskStop, irisDiffraction, sagAt, paneParticles, innerStart, innerTable,
  pcgHash, speckleNode, speckleAt, speckleTerm, SPECKLE_BAND_SAMPLES, fillDiskTable,
} from '../core/contamination.js';
import { starburstTexture, irisEdgeRadius } from '../core/starburst.js';
import { mediumIndices, intersectSurface, surfaceNormal, refract } from '../core/trace.js';
import { paraxialTrace } from '../core/sensor.js';
import { AUTO_FOCUS_LAMBDA_NM } from '../core/rig.js';
import { wavelengthSamples } from '../core/color.js';
import { readJSON, near } from './fixtures/helpers.js';

// Returns a normalized rig with the given contamination components of the front element enabled and patched.
const mediumIndicesOf = (rig) => mediumIndices(rig.lens, AUTO_FOCUS_LAMBDA_NM);
const paraxialTraceOf = (rig) => paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM);
const intersectSurfaceOf = (s, pos, d) => intersectSurface(s, pos, d, true);
const surfaceNormalOf = surfaceNormal;
const refractOf = refract;
const irisEdgeOf = (rig, scale, phi) => irisEdgeRadius(rig.iris, scale, phi);

function dirtyRig(patch, base = defaultRig()) {
  const r = structuredClone(base);
  for (const [k, v] of Object.entries(patch)) Object.assign(r.contamination.front[k], { enabled: true }, v);
  return normalizeRig(r);
}

// Power series of J1, for checking the polynomial approximation.
function besselSeries(x) {
  let term = x / 2;
  let sum = term;
  for (let k = 1; k < 60; k++) {
    term *= -(x * x) / (4 * k * (k + 1));
    sum += term;
  }
  return sum;
}

test('contamination defaults validate and are off', () => {
  const r = normalizeRig(defaultRig());
  for (const e of ['front', 'rear']) for (const k of ['dust', 'scratches', 'smudge', 'haze']) assert.equal(r.contamination[e][k].enabled, false);
  assert.equal(r.sensor.dust.enabled, false);
  const bad = defaultRig();
  bad.contamination.front.dust.level = 0.5;
  assert.equal(validateRig(bad).ok, false);
  const bad2 = defaultRig();
  bad2.contamination.rear.scratches.strength = 2;
  assert.equal(validateRig(bad2).ok, false);
  const bad3 = defaultRig();
  bad3.sensor.dust.display = 'blend';
  assert.equal(validateRig(bad3).ok, false);
});

test('besselJ1 matches its power series within 1e-7', () => {
  for (let x = 0; x <= 12; x += 0.25) near(besselJ1(x), besselSeries(x), 1e-7, `J1(${x})`);
});

test('IEST-STD-CC1246E law: one particle per 0.1 m^2 at the level size, and sizes drawn by the law', () => {
  near(cc1246Count(500, 500), 1, 1e-12);
  near(cc1246Size(500, cc1246Count(500, 37)), 37, 1e-9);
  const sizes = dustSizes(500, 20, 5e3, mulberry32(3));
  const expected = cc1246Count(500, 20) * 0.05;
  near(sizes.length, expected, 1.0001);
  const above = sizes.filter((s) => s >= 40).length / sizes.length;
  near(above, cc1246Count(500, 40) / cc1246Count(500, 20), 0.01, 'fraction of particles of 40 um or larger');
});

test('the dust screen is deterministic by seed and changes with the seed', () => {
  const a = contaminationModel(dirtyRig({ dust: { seed: 5 } }));
  const b = contaminationModel(dirtyRig({ dust: { seed: 5 } }));
  const c = contaminationModel(dirtyRig({ dust: { seed: 6 } }));
  assert.ok(a.discCount > 100);
  assert.deepEqual(Array.from(a.discs), Array.from(b.discs));
  assert.notDeepEqual(Array.from(a.discs.subarray(0, 8)), Array.from(c.discs.subarray(0, 8)));
});

test('the dust screen transmits one minus its obscured fraction over the iris', () => {
  const rig = dirtyRig({ dust: { level: 700, minSizeUm: 30 } });
  const model = contaminationModel(rig);
  const f = scatterFractions(rig, model, [550]);
  assert.ok(f.dust[0] > 1e-3, `obscured fraction ${f.dust[0]}`);
  // Mean intensity transmission over the open iris, from texel centers of a fine grid.
  const scale = model.geometry.irisScale;
  const n = 1024;
  const texel = (2 * scale) / n;
  let sum = 0;
  let count = 0;
  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      const u = -scale + (x + 0.5) * texel;
      const v = -scale + (y + 0.5) * texel;
      if (Math.hypot(u, v) > 0.95 * scale) continue;
      sum += transmissionAt(model, u, v, texel);
      count++;
    }
  }
  const lost = 1 - sum / count;
  near(lost, f.dust[0], 0.15 * f.dust[0], 'lost transmission against the obscured fraction');
});

test('dust diffraction carries the obscured fraction of the energy (Babinet)', () => {
  const rig = dirtyRig({ dust: { level: 600, minSizeUm: 25 } }, { ...defaultRig(), starburst: { enabled: false, gain: 1, size: 1, falloff: 2 } });
  const lambdas = wavelengthSamples(3);
  const model = contaminationModel(rig);
  const f = scatterFractions(rig, model, lambdas);
  const k = dustHaloKernel(rig, model, lambdas, 960, 640, f);
  // Integrate the green channel over the plane on the kernel's own logarithmic radii.
  let e = 0;
  const steps = 20000;
  for (let i = 0; i < steps; i++) {
    const u0 = (i * k.uMax) / steps;
    const u1 = ((i + 1) * k.uMax) / steps;
    const r0 = k.scaleMm * Math.expm1(u0);
    const r1 = k.scaleMm * Math.expm1(u1);
    const r = 0.5 * (r0 + r1);
    e += 2 * Math.PI * r * (r1 - r0) * dustHaloAt(k, 0, r)[1];
  }
  near(e, f.dust[0], 0.05 * f.dust[0], 'diffracted energy against the obscured fraction');
});

test('a scratch draws its streak perpendicular to it, and the starburst texture keeps the clean pattern at its specular share', () => {
  const angle = 30;
  const base = defaultRig();
  base.iris.blades = 0;
  base.iris.fNumber = 8;
  const clean = normalizeRig(base);
  const rig = dirtyRig({ scratches: { count: 1, angle, angleSpread: 0, arcRadiusMm: 0, widthUm: 150, lengthMm: 40, strength: 1, seed: 3 } }, base);
  const lambdas = [550];
  const a = starburstTexture(clean, lambdas, 256);
  const b = starburstTexture(rig, lambdas, 256);
  // The scratch enters the starburst screen as its uniform mean amplitude, so the texture is the clean one times the specular share (Goodman, Statistical Optics, section 8.2).
  const model = contaminationModel(rig);
  const specular = specularShare(model, scatterFractions(rig, model, lambdas).shares);
  assert.ok(specular < 1);
  let peak = 0;
  for (const v of a.data) peak = Math.max(peak, v);
  for (let i = 0; i < a.data.length; i += 997) near(b.data[i], specular * a.data[i], 1e-9 * peak + 1e-6 * a.data[i]);
  // The drawn streak outside the texture has its long axis perpendicular to the scratch too.
  const src = contaminationSources(rig, contaminationModel(rig), [{ dir: [0, 0, -1], radiance: [1, 1, 1], angularRadius: 0.001 }], lambdas);
  const streak = src.scatter.find((s) => s.kind === SCATTER_SCRATCH);
  assert.ok(streak);
  near((Math.atan2(streak.axis[1], streak.axis[0]) * 180) / Math.PI, angle + 90, 1e-9);
  const along = scatterDensity(streak, 1.0, 0, 550, 0.005);
  const across = scatterDensity(streak, 0, 1.0, 550, 0.005);
  assert.ok(along > 1e3 * across, `along ${along}, across ${across}`);
});

test('a smudge scatters across its wipe direction and haze follows the total integrated scatter', () => {
  const rig = dirtyRig({ smudge: { wipeAngle: 20, wipeRadiusMm: 0, tailExponent: 0, ridgeCount: 0, radiusMm: 30, seed: 1 }, haze: { rmsNm: 20, correlationUm: 3, index: 1.5 } });
  const lambdas = [550];
  const model = contaminationModel(rig);
  const f = scatterFractions(rig, model, lambdas);
  const p = (2 * Math.PI * 0.5 * 20) / 550;
  near(f.haze[0].F[0], 1 - Math.exp(-p * p), 1e-9, 'haze TIS');
  assert.ok(f.smudge[0].F[0] > 0 && f.smudge[0].F[0] < 1);
  const src = contaminationSources(rig, model, [{ dir: [0, 0, -1], radiance: [1, 1, 1], angularRadius: 0.001 }], lambdas, f);
  assert.equal(src.glareScatter, 2);
  const smudge = src.scatter[0];
  assert.equal(smudge.kind, SCATTER_GAUSSIAN);
  near((Math.atan2(smudge.axis[1], smudge.axis[0]) * 180) / Math.PI, 110, 1e-9);
  assert.ok(smudge.widthA > 10 * smudge.widthB);
  // The scatter of the front element lands at efl tan(theta): sigma = efl lambda / (sqrt(2) pi l).
  const efl = elementGeometry(rig).efl;
  near(smudge.widthA * 550, (efl * 550e-6) / (Math.SQRT2 * Math.PI * 8e-3), 1e-9);
});

test('the Master Prime starburst with dust keeps the clean pattern energy minus the lost light', () => {
  const raw = readJSON('lenses/masterprime-2004.50mm.json');
  const clean = normalizeRig(raw);
  const r = structuredClone(raw);
  r.contamination = { front: { dust: { enabled: true, level: 700, minSizeUm: 30 } } };
  const rig = normalizeRig(r);
  const lambdas = [450];
  const sum = (t) => t.data.reduce((s, v, i) => (i % 3 === 1 ? s + v : s), 0);
  const a = sum(starburstTexture(clean, lambdas, 128));
  const b = sum(starburstTexture(rig, lambdas, 128));
  assert.ok(b < a && b > 0.9 * a, `clean ${a}, dusty ${b}`);
});


// A source at field angle theta has its front footprint centered at tan(theta) (zEP - zF) over the entrance pupil radius, in stop UV.
test("a source's front footprint moves with its field angle", () => {
  const rig = dirtyRig({ scratches: {} }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  const geo = elementGeometry(rig);
  const para = geo.front;
  assert.ok(Math.abs(para.shiftPerTanMm) > 1, `shift per tan ${para.shiftPerTanMm}`);
  for (const deg of [0, 7, 15]) {
    const t = Math.tan((deg * Math.PI) / 180);
    const l = Math.hypot(t, 0.3 * t, 1);
    const c = footprintCenter(geo, { dir: [t / l, (0.3 * t) / l, -1 / l] }, 0, null);
    near(c[0], (t * para.shiftPerTanMm) / para.pupilRadiusMm, 1e-12);
    near(c[1], (0.3 * t * para.shiftPerTanMm) / para.pupilRadiusMm, 1e-12);
  }
  assert.equal(footprintCenter(geo, { dir: [0, 0, 1] }, 0, null), null, 'a source behind the lens has no footprint');
  assert.equal(footprintCenter(geo, { dir: [0, 0, -1] }, 1, null), null, 'no rear footprint without an image point');
  assert.ok(clearRadiusUv(geo.front) >= 1);
});

// One scratch and one smudge put off the axis: a source whose footprint covers them scatters from them, the axial source does not.
test('scratches and smudges scatter only for sources whose footprint covers them', () => {
  const rig = dirtyRig({ scratches: { count: 1, arcRadiusMm: 0 }, smudge: { wipeRadiusMm: 0, ridgeCount: 0 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  rig.iris.fNumber = 11;
  const model = contaminationModel(rig);
  const geo = model.geometry;
  // The scratch runs across v at u = 0.6, and the smudge sits at u = -0.6, both outside the axial footprint at f/11.
  model.segs.set([0.6, -0.1, 0.6, 0.1, model.segs[4], model.segs[5], 0, 0.2]);
  Object.assign(model.smudges[0], { cx: -0.6, cy: 0, radius: 0.1 });
  const lambdas = [550];
  const fractions = scatterFractions(rig, model, lambdas);
  const at = (u) => sourceFractions(rig, model, lambdas, [[u, 0], null], fractions);
  const axial = at(0);
  assert.equal(axial.scratches[0].F[0], 0);
  assert.equal(axial.smudge[0].F[0], 0);
  assert.ok(at(0.6).scratches[0].F[0] > 0, 'a footprint over the scratch lights it');
  assert.equal(at(0.6).smudge[0].F[0], 0);
  assert.ok(at(-0.6).smudge[0].F[0] > 0, 'a footprint over the smudge lights it');
  assert.equal(at(-0.6).scratches[0].F[0], 0);
  // Through contaminationSources: the axial source draws neither pattern; a source whose footprint reaches u = 0.6 draws the scratch streak.
  const tanFor = (u) => (u * geo.front.pupilRadiusMm) / geo.front.shiftPerTanMm;
  const source = (u) => {
    const t = tanFor(u);
    const l = Math.hypot(t, 1);
    return { dir: [t / l, 0, -1 / l], radiance: [1, 1, 1], angularRadius: 0.001 };
  };
  const front = (src) => src.scatter.filter((s) => s.kind === SCATTER_SCRATCH);
  assert.equal(front(contaminationSources(rig, model, [source(0)], lambdas, fractions)).length, 0);
  const lit = contaminationSources(rig, model, [source(0.6)], lambdas, fractions);
  assert.equal(front(lit).length, 1);
  assert.ok(lit.fractions[front(lit)[0].component] > 0);
});


// A curved scratch is a chain of straight pieces along a circle of the drawn radius, each turning at most ARC_PIECE_TURN, joined end to end.
test('a curved scratch is a chain of short straight pieces along an arc', () => {
  const rig = dirtyRig({ scratches: { count: 1, lengthMm: 12, arcRadiusMm: 20, angleSpread: 0, angle: 0 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  const model = contaminationModel(rig);
  const n = model.segCount;
  assert.ok(n > 1 && n <= ARC_MAX_PIECES, `${n} pieces`);
  const seg = (i) => Array.from(model.segs.slice(i * 8, i * 8 + 8));
  let length = 0;
  for (let i = 0; i < n; i++) {
    const s = seg(i);
    length += s[7];
    if (i > 0) {
      const prev = seg(i - 1);
      near(s[0], prev[2], 1e-6);
      near(s[1], prev[3], 1e-6);
      let turn = Math.abs(model.segAngle[i] - model.segAngle[i - 1]);
      if (turn > Math.PI) turn = 2 * Math.PI - turn;
      assert.ok(turn <= ARC_PIECE_TURN + 1e-9 && turn > 0, `turn ${turn}`);
    }
  }
  // The chords add up to the arc length within the chord error of pieces this short.
  const R = model.geometry.front.pupilRadiusMm;
  near(length * R, 12, 0.05);
  // Straight scratches stay single segments.
  const straight = contaminationModel(dirtyRig({ scratches: { count: 3, arcRadiusMm: 0 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json'))));
  assert.equal(straight.segCount, 3);
});

// A curved wipe's streaks run along circles about the wipe center: across them is the radius direction, and at the smudge center the streaks follow the wipe angle.
test("a curved wipe splits a source's smudge scatter by the local streak direction", () => {
  const rig = dirtyRig({ smudge: { wipeRadiusMm: 6, wipeAngle: 0, radiusMm: 12 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  const model = contaminationModel(rig);
  const sm = model.smudges[0];
  near(smudgeAcross(sm, sm.cx, sm.cy), Math.PI / 2, 1e-9);
  const straight = { ...sm, wipeRadius: 0, wipe: 0.3 };
  near(smudgeAcross(straight, 5, -2), 0.3 + Math.PI / 2, 1e-9);
  const lambdas = [450, 550, 650];
  const fractions = scatterFractions(rig, model, lambdas);
  const own = sourceFractions(rig, model, lambdas, [[sm.cx, sm.cy], null], fractions).smudge[0];
  assert.ok(own.bins.length > 1 && own.bins.length <= WIPE_BINS, `${own.bins.length} bins`);
  // The bins split the fraction without losing any of it.
  for (let w = 0; w < lambdas.length; w++) near(own.bins.reduce((t, b) => t + b.F[w], 0), own.F[w], 1e-12);
  // Through contaminationSources: one glare pattern per bin, each across its own direction.
  const src = contaminationSources(rig, model, [{ dir: [0, 0, -1], radiance: [1, 1, 1], angularRadius: 0.001 }], lambdas, fractions);
  const directions = new Set(src.scatter.filter((s) => s.kind !== SCATTER_SCRATCH).map((s) => Math.round(Math.atan2(s.axis[1], s.axis[0]) * 1000)));
  assert.ok(directions.size > 1, 'one direction only');
});

// Integral over a box of half sizes [ha, hb] mm of a density f(a, b), by the midpoint rule on a grid of n by n.
function integrate(f, ha, hb, n) {
  const da = (2 * ha) / n;
  const db = (2 * hb) / n;
  let sum = 0;
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) sum += f(-ha + (i + 0.5) * da, -hb + (j + 0.5) * db);
  }
  return sum * da * db;
}

// The K-correlation spectrum (Church, Takacs, and Leonard 1989): an exponent C of 2 is an exponential correlation, and the scatter falls as distance^-(C + 1).
test('a smudge with a tail exponent scatters the K-correlation spectrum with its energy kept', () => {
  const rig = dirtyRig({ smudge: { wipeAngle: 20, wipeRadiusMm: 0, tailExponent: 2.5, radiusMm: 30, seed: 1 } });
  const lambdas = [550];
  const model = contaminationModel(rig);
  const f = scatterFractions(rig, model, lambdas);
  const src = contaminationSources(rig, model, [{ dir: [0, 0, -1], radiance: [1, 1, 1], angularRadius: 0 }], lambdas, f);
  const smudge = src.scatter[0];
  assert.equal(smudge.kind, SCATTER_KCORR);
  assert.equal(smudge.exponent, 2.5);
  // The scale is efl lambda / (2 pi l).
  const efl = elementGeometry(rig).efl;
  near(smudge.widthA * 550, (efl * 550e-6) / (2 * Math.PI * 8e-3), 1e-9);
  // An isotropic pattern of scale s holds 1 - (1 + R^2 / s^2)^(-(C - 1) / 2) of its energy inside radius R.
  const s = { kind: SCATTER_KCORR, exponent: 2.5, widthA: 1e-3, widthB: 1e-3, sigma: 0 };
  const sa = 0.55;
  const R = 8 * sa;
  const inside = integrate((a, b) => (Math.hypot(a, b) <= R ? scatterDensity(s, a, b, 550, 0) : 0), R, R, 800);
  near(inside, 1 - (1 + 64) ** -0.75, 2e-3, 'enclosed energy');
  // The tail falls as distance^-(C + 1).
  const slope = Math.log(scatterDensity(s, 200, 0, 550, 0) / scatterDensity(s, 100, 0, 550, 0)) / Math.log(2);
  near(slope, -3.5, 1e-3, 'tail slope');
  // A tail exponent of 0 keeps the Gaussian correlation.
  const plain = dirtyRig({ smudge: { wipeRadiusMm: 0, tailExponent: 0 } });
  const pm = contaminationModel(plain);
  assert.equal(contaminationSources(plain, pm, [{ dir: [0, 0, -1], radiance: [1, 1, 1] }], lambdas).scatter[0].kind, SCATTER_GAUSSIAN);
  // Exponents of 1 or less do not integrate and are rejected.
  const bad = structuredClone(rig);
  bad.contamination.front.smudge.tailExponent = 0.8;
  assert.ok(validateRig(bad).errors.some((e) => e.includes('tailExponent')));
});

test('a K-correlation pattern reaches the farthest sensor corner and no further', () => {
  const sensor = { width: 36, height: 24 };
  const s = { kind: SCATTER_KCORR, exponent: 2, widthA: 1e-3, widthB: 1e-5, sigma: 0, x: 3, y: -2 };
  const [ea, eb] = scatterExtent(s, 700, 0.01, sensor);
  const corner = Math.hypot(3 + 18, 2 + 12);
  near(ea, corner, 1e-12);
  near(eb, corner, 1e-12);
  // A steep exponent ends where a Gaussian at the same enclosed energy would.
  const steep = { ...s, exponent: 17 };
  const [sa] = scatterExtent(steep, 700, 0, sensor);
  near(sa, 0.7 * Math.sqrt(Math.expm1(1)), 1e-12);
});

test('a scratch streak blurred by a wide source or pixel keeps its energy and loses its fringes', () => {
  for (const r of [0, 0.2, 1]) {
    let sum = 0;
    for (let x = -4000 + 0.005; x < 4000; x += 0.01) sum += streakProfile(x, r) * 0.01;
    near(sum, 1, 2e-4, `r ${r}`);
  }
  // Sharp, the zeros of sinc^2 are dark; blurred by r = 0.5 the profile at a zero is the fringe mean.
  assert.ok(streakProfile(3, 0) < 1e-20);
  near(streakProfile(3, 0.5) / (1 / (2 * Math.PI * Math.PI * 9) * (Math.PI / (2 * Math.SQRT2))), 1 - Math.exp(-0.5 * Math.PI * Math.PI), 1e-9);
  // The source's own sigma is half its image radius.
  near(sourceSigma({ angularRadius: 0.01 }, 50), (50 * Math.tan(0.01)) / 2, 1e-15);
  // A wide source spreads the same smudge energy over a wider pattern.
  const narrow = { kind: SCATTER_GAUSSIAN, widthA: 1e-4, widthB: 1e-4, sigma: 0 };
  const wide = { ...narrow, sigma: 0.2 };
  assert.ok(scatterDensity(wide, 0, 0, 550, 0.01) < 0.5 * scatterDensity(narrow, 0, 0, 550, 0.01));
});

test('lnGamma matches known values and the K-correlation factors keep the energy with a wedge', () => {
  near(lnGamma(1), 0, 1e-13);
  near(lnGamma(0.5), Math.log(Math.sqrt(Math.PI)), 1e-13);
  near(lnGamma(10), Math.log(362880), 1e-12);
  near(lnGamma(3.7), Math.log(4.17065178379660), 1e-11);
  for (const c of [2, 2.5, 4]) {
    const [along, across] = kcorrShape(c);
    near(along * across, (c - 1) / (2 * Math.PI), 1e-15);
    // A wedge spreads the pattern across but keeps its energy: the marginal along the axis is unchanged.
    const s = { kind: SCATTER_KCORR, exponent: c, shape: kcorrShape(c), widthA: 1e-3, widthB: 2e-5, wedge: spreadOf(Math.PI / 12), sigma: 0 };
    for (const a of [0.3, 2]) {
      let sum = 0;
      const h = 1e-4;
      for (let b = -40; b <= 40; b += h) sum += scatterDensity(s, a, b, 550, 0) * h;
      const sa = 1e-3 * 550;
      near(sum, (along / sa) * (1 + (a * a) / (sa * sa)) ** (-c / 2), 2e-3, `c ${c} a ${a}`);
    }
  }
  // The Gaussian kind is a product of its two factors, so a wedge keeps its energy too.
  const g = { kind: SCATTER_GAUSSIAN, widthA: 1e-3, widthB: 2e-5, wedge: 0.05, sigma: 0 };
  let total = 0;
  for (let a = -3; a <= 3; a += 0.01) for (let b = -1; b <= 1; b += 0.002) total += scatterDensity(g, a, b, 550, 0) * 0.01 * 0.002;
  near(total, 1, 2e-3);
});

test('scratch pieces vary in width and their streak averages over a spread of widths', () => {
  const rig = dirtyRig({ scratches: { count: 3, arcRadiusMm: 25, widthVariation: 0.5 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  const model = contaminationModel(rig);
  const widths = new Set();
  for (let i = 0; i < model.segCount; i++) widths.add(model.segs[i * 8 + 4]);
  assert.ok(widths.size > 3, `${widths.size} widths over ${model.segCount} pieces`);
  near(model.segSpread[0], 0.5, 1e-15);
  // The averaged streak holds what each width's does inside its 16 zeros, 1 - 1 / (16 pi^2) of the light.
  const s = { kind: SCATTER_SCRATCH, widthA: 5e-3, widthB: 1e-3, spread: 0.5, window: false, sigma: 0 };
  let sum = 0;
  const h = 0.002;
  for (let a = -100; a <= 100; a += h) {
    let col = 0;
    for (let b = -2; b <= 2; b += 0.01) col += scatterDensity(s, a, b, 550, 0) * 0.01;
    sum += col * h;
  }
  near(sum, 1 - 1 / (16 * Math.PI * Math.PI), 2e-3);
  // The positions are the same as without width variation: the widths come from a second random stream.
  const plain = contaminationModel(dirtyRig({ scratches: { count: 3, arcRadiusMm: 25, widthVariation: 0 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json'))));
  for (let i = 0; i < model.segCount * 8; i += 8) near(model.segs[i], plain.segs[i], 1e-7);
});

test("smudge ridges are arcs along the wipe, and each source lights the ones in its footprint", () => {
  const rig = dirtyRig({ smudge: { ridgeCount: 40, ridgeThicknessNm: 300, wipeRadiusMm: 15, radiusMm: 12 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  rig.iris.fNumber = 8;
  const model = contaminationModel(rig);
  assert.ok(model.ridges.length >= 40, `${model.ridges.length} pieces`);
  const sm = model.smudges[0];
  const wx = sm.cx - sm.wipeRadius * Math.sin(sm.wipe);
  const wy = sm.cy + sm.wipeRadius * Math.cos(sm.wipe);
  // Every piece lies on a circle about the wipe center.
  for (const r of model.ridges.slice(0, 20)) near(Math.hypot(r.u0 - wx, r.v0 - wy), Math.hypot(r.u1 - wx, r.v1 - wy), 1e-9);
  const lambdas = [450, 550, 650];
  const fractions = scatterFractions(rig, model, lambdas);
  const lit = (u, v) => sourceFractions(rig, model, lambdas, [[u, v], null], fractions).ridges.filter((r) => r.F[1] > 0).length;
  const a = lit(sm.cx, sm.cy);
  assert.ok(a > 0, 'a footprint on the smudge lights ridges');
  assert.equal(lit(sm.cx + 3 * sm.radius, sm.cy), 0, 'a footprint off the smudge lights none');
  // A phase strip of 300 nm scatters a different fraction at each wavelength.
  const f = sourceFractions(rig, model, lambdas, [[sm.cx, sm.cy], null], fractions).ridges.find((r) => r.F[1] > 0).F;
  assert.ok(f[0] !== f[2]);
  // Through contaminationSources: ridge streaks are drawn with the smudge and haze patterns.
  const src = contaminationSources(rig, model, [{ dir: [0, 0, -1], radiance: [1, 1, 1], angularRadius: 0.001 }], lambdas, fractions);
  const ridgeEntries = src.scatter.slice(0, src.glareScatter).filter((s) => s.kind === SCATTER_SCRATCH);
  assert.ok(ridgeEntries.length > 0);
});

test("each source's dust halo comes from the specks in its own footprint", () => {
  const rig = dirtyRig({ dust: { level: 1000 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  rig.iris.fNumber = 8;
  const model = contaminationModel(rig);
  const lambdas = [550];
  const fractions = scatterFractions(rig, model, lambdas);
  const weights = (u, v) => sourceFractions(rig, model, lambdas, [[u, v], null], fractions).dust[0];
  const axial = weights(0, 0);
  // The axial footprint's halo carries the scattered share u (1 - u) of the dust, u the fraction it leaves uncovered.
  const u = Math.exp(-fractions.shares.dust[0]);
  near(axial.reduce((s, w) => s + w, 0), u * (1 - u), 1e-12);
  const off = weights(0.6, 0.2);
  // A moved footprint holds other specks: the same scattered share, spread over the radius bins in other proportions.
  near(off.reduce((s, w) => s + w, 0), u * (1 - u), 1e-12);
  assert.ok(off.some((w, b) => Math.abs(w - axial[b]) > 1e-6 * u * (1 - u)), 'a moved footprint holds other dust');
  // Its kernel row is the bins' unit rows weighted by its own dust.
  const kernel = dustHaloKernel(rig, model, lambdas, 960, 640, fractions);
  // With no source size and no pixel filter the rows are not blurred.
  const rows = dustHaloRows(kernel, [{ element: 0, weights: axial }, { element: 0, weights: off }], 0);
  // The kernel's own row weighs the bins by the specks' area fractions, so the axial halo's row is it scaled to the scattered share.
  const k = (u * (1 - u)) / fractions.dust[0];
  for (const r of [0.01, 0.1, 1]) near(dustHaloAt(rows, 0, r)[1], k * dustHaloAt(kernel, 0, r)[1], 1e-6 * Math.max(1e-30, k * dustHaloAt(kernel, 0, r)[1]) + 1e-30);
});

test("a dust halo is blurred by its source's image and the pixel filter, and keeps its energy", () => {
  const rig = dirtyRig({ dust: { level: 2000 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  const model = contaminationModel(rig);
  const lambdas = [550];
  const fractions = scatterFractions(rig, model, lambdas);
  const weights = sourceFractions(rig, model, lambdas, [[0, 0], null], fractions).dust[0];
  const kernel = dustHaloKernel(rig, model, lambdas, 1920, 1280, fractions);
  const pixelFilter = 0.5 * Math.sqrt((rig.sensor.width / 1920) * (rig.sensor.height / 1280));
  // The image of a source 0.1 degrees in radius through 50 mm, as sourceSigma has it.
  const sourceSigma = (50 * Math.tan((0.1 * Math.PI) / 180)) / 2;
  const sharp = dustHaloRows(kernel, [{ element: 0, weights }], 0);
  const blurred = dustHaloRows(kernel, [{ element: 0, weights, sigma: sourceSigma }], pixelFilter);
  // Energy inside radius R, the integral of 2 pi r times the row as dustHaloAt reads it.
  const energy = (rows, R) => {
    let e = 0;
    const n = 20000;
    for (let i = 0; i < n; i++) {
      const r = R * (((i + 0.5) / n) ** 2);
      e += 2 * Math.PI * r * dustHaloAt(rows, 0, r)[1] * ((2 * R * (i + 0.5)) / (n * n));
    }
    return e;
  };
  const whole = energy(sharp, kernel.extentMm * 0.999);
  near(energy(blurred, kernel.extentMm * 0.999), whole, 1e-4 * whole);
  // The blur spreads the core: the peak falls, and less of the energy stays within one pixel filter of the center.
  assert.ok(dustHaloAt(blurred, 0, 0)[1] < 0.5 * dustHaloAt(sharp, 0, 0)[1], 'the blurred peak is lower');
  assert.ok(energy(blurred, pixelFilter) < energy(sharp, pixelFilter));
  // The blurred row agrees with a 2D convolution of the sharp row with the Gaussian of the combined deviation, summed on a polar grid.
  const s = Math.hypot(pixelFilter, sourceSigma);
  const convolved = (x) => {
    let v = 0;
    const nr = 400;
    const na = 256;
    for (let i = 0; i < nr; i++) {
      const q = (6 * s * (i + 0.5)) / nr;
      const g = Math.exp(-(q * q) / (2 * s * s)) / (2 * Math.PI * s * s);
      for (let j = 0; j < na; j++) {
        const a = (2 * Math.PI * (j + 0.5)) / na;
        v += g * dustHaloAt(sharp, 0, Math.hypot(x - q * Math.cos(a), q * Math.sin(a)))[1] * q * ((6 * s) / nr) * ((2 * Math.PI) / na);
      }
    }
    return v;
  };
  for (const x of [0, s, 3 * s]) {
    const want = convolved(x);
    near(dustHaloAt(blurred, 0, x)[1], want, 5e-3 * want);
  }
});

test('a contamination error names only the fields that fail', () => {
  const rig = defaultRig();
  rig.contamination.front.smudge.ridgeCount = 40.3;
  assert.deepEqual(validateRig(rig).errors, ['contamination.front.smudge: needs ridgeCount (integer in [0, 10000])']);
  rig.contamination.front.smudge.tailExponent = 0.5;
  assert.deepEqual(validateRig(rig).errors, ['contamination.front.smudge: needs tailExponent (0 for a Gaussian correlation, or > 1) and ridgeCount (integer in [0, 10000])']);
  rig.contamination.front.smudge.ridgeCount = 40;
  rig.contamination.front.smudge.tailExponent = 0;
  assert.deepEqual(validateRig(rig).errors, []);
  rig.sensor.dust.distanceMm = 0;
  assert.deepEqual(validateRig(rig).errors, ['sensor.dust: needs distanceMm (> 0)']);
});

test('a scratch streak is cut where its fringe envelope falls below contamination.minValue', () => {
  const s = { kind: SCATTER_SCRATCH, widthA: 0.015, widthB: 1e-5, spread: 0.4, sigma: 0.01, color: [100, 80, 60] };
  const reach = streakReach(s, 0.5, 700, 0.01, 1, 1);
  assert.ok(reach > 0 && Number.isFinite(reach));
  // The bound is quadratic in distance: four times the light reaches twice as far, and minValue 0 does not cut.
  near(streakReach(s, 2, 700, 0.01, 1, 1), 2 * reach, 1e-9, 'reach');
  assert.equal(streakReach(s, 0.5, 700, 0.01, 0, 1), Infinity);
  const [full] = scatterExtent(s, 700, 0.01, { width: 36, height: 24 });
  const [cut] = scatterExtent(s, 700, 0.01, { width: 36, height: 24 }, reach);
  assert.ok(cut < full, `cut ${cut} mm, full ${full} mm`);
  // Beyond the reach the drawn density is below the bound at every wavelength.
  const a = reach * 1.01;
  const value = Math.max(...s.color) * 0.5 * scatterDensity(s, a, 0, 700, 0.01);
  assert.ok(value <= 1, `value ${value} beyond the reach`);
});

test('the contamination patterns carry contamination.gain and draw whether or not the starburst and the glare are on', () => {
  const rig = dirtyRig({ dust: {}, scratches: {}, smudge: { radiusMm: 30, seed: 1 }, haze: { rmsNm: 20, correlationUm: 3, index: 1.5 } });
  const lambdas = [450, 550, 650];
  const em = [{ dir: [0.05, 0.02, -1], radiance: [1, 1, 1], angularRadius: 0.001 }];
  const total = (src) => [...src.halos, ...src.scatter].reduce((t, p) => t + p.color[0] + p.color[1] + p.color[2], 0);
  const count = (src) => src.halos.length + src.scatter.length;
  const base = contaminationSources(rig, contaminationModel(rig), em, lambdas);
  // The smudge and haze scatter come first in src.scatter (src.glareScatter of them), then the scratch streaks.
  assert.ok(base.halos.length > 0 && base.glareScatter > 0 && base.scatter.length > base.glareScatter, 'halos, smudge and haze scatter, and scratch streaks');
  // The starburst off, or its gain changed, leaves every pattern as it is.
  for (const edit of [(r) => { r.starburst.enabled = false; }, (r) => { r.starburst.gain = 5; }]) {
    const r = structuredClone(rig);
    edit(r);
    const src = contaminationSources(r, contaminationModel(r), em, lambdas);
    assert.equal(count(src), count(base));
    near(total(src), total(base), 1e-12 * total(base));
  }
  // The glare takes its share of the scattered light, glare.gain (fraction + veil), as it takes it from the disk.
  const share = glareShare(rig);
  assert.ok(share > 0);
  const noGlare = structuredClone(rig);
  noGlare.glare.enabled = false;
  const ng = contaminationSources(noGlare, contaminationModel(noGlare), em, lambdas);
  assert.equal(count(ng), count(base));
  near(total(base), (1 - share) * total(ng), 1e-12 * total(ng));
  // contamination.gain scales every pattern.
  const twice = structuredClone(rig);
  twice.contamination.gain = 2;
  near(total(contaminationSources(twice, contaminationModel(twice), em, lambdas)), 2 * total(base), 1e-12 * total(base));
});

test('contamination.enabled switches every component off at once and leaves their own switches', () => {
  const rig = dirtyRig({ dust: {}, smudge: { radiusMm: 30, seed: 1 } });
  assert.equal(contaminationActive(rig), true);
  const off = structuredClone(rig);
  off.contamination.enabled = false;
  assert.equal(contaminationActive(off), false);
  assert.equal(off.contamination.front.dust.enabled, true);
  assert.ok(validateRig(off).errors.length === 0);
});

test('drops cover their share of the clear aperture and enter the screen as discs', () => {
  const rig = dirtyRig({ drops: { coverage: 0.08, radiusMinMm: 0.3, radiusMaxMm: 1.2 } }, normalizeRig(readJSON('lenses/dgauss.50mm.json')));
  assert.equal(contaminationActive(rig), true);
  const model = contaminationModel(rig);
  const geo = elementGeometry(rig);
  let area = 0;
  let count = 0;
  for (let i = 0; i < model.discCount; i++) {
    if (!model.discDrop[i]) continue;
    count++;
    assert.ok(model.discMm[i] >= 0.3 - 1e-12 && model.discMm[i] <= 1.2 + 1e-12);
    assert.ok(Math.hypot(model.discs[i * 4], model.discs[i * 4 + 1]) * geo.front.pupilRadiusMm <= geo.front.clearRadiusMm + 1e-9);
    area += Math.PI * model.discMm[i] ** 2;
  }
  const target = 0.08 * Math.PI * geo.front.clearRadiusMm ** 2;
  assert.ok(count > 0 && count <= MAX_DROPS);
  assert.ok(area >= target && area < target + Math.PI * 1.2 ** 2, `drop area ${area} against ${target}`);
  const bad = defaultRig();
  bad.contamination.front.drops.contactAngle = 120;
  assert.equal(validateRig(bad).ok, false);
});

test('a drop cone ends at its geometric deviation and integrates to its share', () => {
  for (const [c, half] of [[20, 6.85], [40, 14.97], [60, 26.4]]) {
    const cone = dropCone(c, 1.52, false);
    assert.ok(Math.abs((cone.max * 180) / Math.PI - half) < 0.02, `contact ${c}: ${(cone.max * 180) / Math.PI}`);
    assert.ok(cone.share > 0.9 && cone.share <= 1);
    const k = cone.bins.length;
    let sum = 0;
    for (let j = 0; j < k; j++) sum += cone.bins[j] * 2 * Math.PI * (Math.cos((j / k) * cone.max) - Math.cos(((j + 1) / k) * cone.max));
    near(sum, cone.share, 1e-9);
    assert.equal(coneAt(cone, cone.max * 1.01), 0);
    assert.ok(dropCone(c, 1.52, true).share <= 1);
  }
});

test('the disk of a particle at the axis passes the frame center and none of the far corner at f/8', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  raw.iris = { ...raw.iris, fNumber: 8 };
  const rig = dirtyRig({ drops: { coverage: 0.05 } }, normalizeRig(raw));
  const model = contaminationModel(rig);
  const f = scatterFractions(rig, model, [550]);
  const kept = keptDisks(rig, model, f);
  assert.equal(kept.table.data.length, DISK_CHANNELS * DISK_FIELD_NODES * DISK_PUPIL_NODES * DISK_PUPIL_NODES * 4);
  const frame = { table: kept.table, particles: [{ x: 0, y: 0, drop: 1, dust: 0, radius: 0, h: kept.table.z - sagAt(rig, 0, 0) }], iris: rig.iris, scale: model.geometry.irisScale, efl: model.geometry.efl, pixelMm: 0.0375 };
  assert.deepEqual(diskGlowAt(frame, 0.5, 0.3).drops[0], [1, 1, 1]);
  assert.deepEqual(diskGlowAt(frame, 17, 11).drops[0], [0, 0, 0]);
  // Gathering keeps the summed weights of the particles and their weighted mean height.
  const rand = mulberry32(3);
  const all = Array.from({ length: 2000 }, () => ({ x: 20 * rand() - 10, y: 20 * rand() - 10, drop: rand(), dust: rand(), radius: rand(), h: rand() - 0.5, cls: 0 }));
  const gathered = diskParticles(all, 9);
  const total = (l, f) => l.reduce((s, p) => s + f(p), 0);
  near(total(gathered, (p) => p.drop + p.dust), total(all, (p) => p.drop + p.dust), 1e-9);
  near(total(gathered, (p) => (p.drop + p.dust) * p.h), total(all, (p) => (p.drop + p.dust) * p.h), 1e-9);
});

test('the disk of a particle of finite size is the disk of a point blurred over the particle, as a trace over the particle gives it', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  raw.iris = { ...raw.iris, fNumber: 8 };
  const rig = dirtyRig({ drops: { coverage: 0.05 } }, normalizeRig(raw));
  const model = contaminationModel(rig);
  const kept = keptDisks(rig, model, scatterFractions(rig, model, [550]));
  const geo = model.geometry;
  // The trace runs at the green channel's wavelength, which the compared channel is traced at.
  const n = mediumIndices(rig.lens, diskWavelengths(rig)[1]);
  const radius = 1.2;
  const P = [3, 1];
  const frame = (a) => ({ table: kept.table, particles: [{ x: P[0], y: P[1], drop: 1, dust: 0, radius: a, h: kept.table.z - sagAt(rig, P[0], P[1]) }], iris: rig.iris, scale: geo.irisScale, efl: geo.efl, pixelMm: 0.0375 });
  // The share of the particle's disc whose rays toward the sensor point pass, from a trace of a polar grid over the disc.
  const traced = (x, y) => {
    let pass = 0;
    let count = 0;
    for (let i = 0; i < 12; i++) {
      for (let j = 0; j < 24; j++) {
        const rr = radius * Math.sqrt((i + 0.5) / 12);
        const ang = (2 * Math.PI * (j + 0.5)) / 24;
        const qx = P[0] + rr * Math.cos(ang);
        const qy = P[1] + rr * Math.sin(ang);
        // diskRay takes the direction along +x, so the point is turned into the frame of the pixel's azimuth.
        const psi = Math.atan2(y, x);
        const [u, v, m] = diskRay(rig.lens, n, Math.cos(psi) * qx + Math.sin(psi) * qy, -Math.sin(psi) * qx + Math.cos(psi) * qy, Math.hypot(x, y) / geo.efl, sagAt(rig, qx, qy));
        const uw = Math.cos(psi) * u - Math.sin(psi) * v;
        const vw = Math.sin(psi) * u + Math.cos(psi) * v;
        const edge = Math.min(1, irisEdgeOf(rig, geo.irisScale, Math.atan2(vw, uw)));
        if (m > 0 && Math.hypot(uw, vw) <= edge) pass++;
        count++;
      }
    }
    return pass / count;
  };
  // Along a line through the disk's center and across its edge, the blurred pass follows the trace over the particle.
  let worst = 0;
  let pointWorst = 0;
  let sumBlur = 0;
  let sumPoint = 0;
  for (let k = 0; k <= 60; k++) {
    const x = -12 + (24 * k) / 60;
    const want = traced(x, 0.4);
    const got = diskGlowAt(frame(radius), x, 0.4).drops[0][1];
    const point = diskGlowAt(frame(0), x, 0.4).drops[0][1];
    worst = Math.max(worst, Math.abs(got - want));
    pointWorst = Math.max(pointWorst, Math.abs(point - want));
  }
  assert.ok(pointWorst > 0.3, `a point particle misses the trace over the particle by only ${pointWorst}`);
  assert.ok(worst < 0.06, `the blurred pass differs from the trace over the particle by ${worst}`);
  // The blur moves light across the edge and keeps the disk's energy, summed over the sensor.
  for (let j = 0; j <= 80; j++) {
    for (let k = 0; k <= 80; k++) {
      const x = -30 + (60 * k) / 80;
      const y = -30 + (60 * j) / 80;
      sumBlur += diskGlowAt(frame(radius), x, y).drops[0][1];
      sumPoint += diskGlowAt(frame(0), x, y).drops[0][1];
    }
  }
  near(sumBlur, sumPoint, 0.01 * sumPoint);
});

test('the share of a disc inside a line is 0 to 1, a half at its center, and odd about it', () => {
  assert.equal(discShare(-1.5), 0);
  assert.equal(discShare(1.5), 1);
  assert.equal(discShare(0), 0.5);
  for (const x of [0.1, 0.4, 0.9]) near(discShare(x) + discShare(-x), 1, 1e-12);
  // The area of a circular segment of height 1 - x over the area pi of the unit disc.
  const x = 0.3;
  near(1 - discShare(x), (Math.acos(x) - x * Math.sqrt(1 - x * x)) / Math.PI, 1e-12);
});

test('the share of a disc inside a circle is the lens of the two circles, and a large circle cuts the disc as a line', () => {
  near(circleShare(2, 0.5, 0), 1, 0);
  near(circleShare(2, 0.5, 3), 0, 0);
  near(circleShare(0.5, 1, 0), 0.25, 1e-12);
  // Two unit circles at distance 1 overlap in 2 pi / 3 - sqrt(3) / 2.
  near(circleShare(1, 1, 1), (2 * Math.PI / 3 - Math.sqrt(3) / 2) / Math.PI, 1e-12);
  for (const s of [-0.6, 0, 0.3, 0.8]) near(circleShare(1e4, 1, 1e4 - s), discShare(s), 1e-4);
});

test('each color channel of a disk has the edge a trace at its wavelength gives, so lateral and axial color fringe the edges', () => {
  const raw = readJSON('lenses/nikon-e-tele-1979.135mm.json');
  raw.iris = { ...raw.iris, fNumber: 8 };
  const rig = dirtyRig({ drops: { coverage: 0.05 } }, normalizeRig(raw));
  const model = contaminationModel(rig);
  const kept = keptDisks(rig, model, scatterFractions(rig, model, [550]));
  const geo = model.geometry;
  const lambdas = diskWavelengths(rig);
  assert.ok(lambdas[0] > lambdas[1] && lambdas[1] > lambdas[2], `channel wavelengths ${lambdas}`);
  const P = [0.25 * rig.lens.surfaces[0].semiDiameter, 0];
  const frame = { table: kept.table, particles: [{ x: P[0], y: P[1], drop: 1, dust: 0, radius: 0, h: kept.table.z - sagAt(rig, P[0], P[1]) }], iris: rig.iris, scale: geo.irisScale, efl: geo.efl, pixelMm: 0.02 };
  // Where the pass falls through one half along the x axis, from the left and the right of the disk.
  const edges = (pass) => {
    const xs = [];
    let prev = pass(-20);
    for (let k = 1; k <= 4000; k++) {
      const x = -20 + (40 * k) / 4000;
      const v = pass(x);
      if ((prev - 0.5) * (v - 0.5) < 0) xs.push(x);
      prev = v;
    }
    return xs;
  };
  const traced = (c) => (x) => {
    const n = mediumIndices(rig.lens, lambdas[c]);
    const psi = Math.atan2(0, x);
    const [u, v, m] = diskRay(rig.lens, n, Math.cos(psi) * P[0], -Math.sin(psi) * P[0], Math.abs(x) / geo.efl, sagAt(rig, P[0], P[1]));
    const uw = Math.cos(psi) * u - Math.sin(psi) * v;
    const vw = Math.sin(psi) * u + Math.cos(psi) * v;
    return m > 0 && Math.hypot(uw, vw) <= Math.min(1, irisEdgeOf(rig, geo.irisScale, Math.atan2(vw, uw))) ? 1 : 0;
  };
  const got = [0, 1, 2].map((c) => edges((x) => diskGlowAt(frame, x, 0).drops[0][c]));
  const want = [0, 1, 2].map((c) => edges(traced(c)));
  for (let c = 0; c < 3; c++) {
    assert.ok(got[c].length >= 1 && got[c].length === want[c].length, `channel ${c}: edges ${got[c]}, traced ${want[c]}`);
    got[c].forEach((x, e) => near(x, want[c][e], 0.03));
  }
  // The red and blue edges lie apart by more than the table's error, so the edge carries color.
  const shift = Math.abs(got[0][0] - got[2][0]);
  assert.ok(shift > 0.04, `the red and blue edges lie ${shift} mm apart`);
});

test('the iris edge of a disk spreads by the near field diffraction width sqrt(M lambda B) on the sensor', () => {
  const rig = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  const [stopSd, B] = diskStop(rig);
  assert.equal(stopSd, rig.lens.surfaces.find((s) => s.type === 'stop').semiDiameter);
  // B of the ray matrix from the stop to the sensor is shorter than the distance, as the rear group bends the rays toward the axis.
  const L = rig.sensor.z - rig.lens.surfaces.find((s) => s.type === 'stop').vertexZ;
  assert.ok(B > 0.5 * L && B < L, `B ${B} mm, distance ${L} mm`);
  // A disk magnifying the stop 3 times over 0.03 mm pixels: ws is the stop UV per pixel, and the width converts back to sqrt(M lambda B) mm.
  const M = 3;
  const pixel = 0.03;
  const ws = pixel / (M * stopSd);
  const wd = irisDiffraction([stopSd, B], 550, ws, pixel);
  near((wd / ws) * pixel, Math.sqrt(M * 550e-6 * B), 1e-12);
  assert.equal(irisDiffraction([0, 0], 550, ws, pixel), 0);
});

test('a pane in front of the lens draws disks of the size its distance gives, about efl times the entrance pupil diameter over the distance to the pupil', () => {
  const raw = readJSON('lenses/dgauss.50mm.json');
  raw.iris = { ...raw.iris, fNumber: 8 };
  const base = normalizeRig(raw);
  const r = structuredClone(base);
  r.contamination.pane = { ...r.contamination.pane, distanceMm: 200, drops: { ...r.contamination.pane.drops, enabled: true, coverage: 0.001 } };
  const rig = normalizeRig(r);
  const model = contaminationModel(rig);
  const f = scatterFractions(rig, model, [550]);
  const kept = keptDisks(rig, model, f);
  const pane = paneParticles(rig, model.geometry.efl);
  assert.ok(pane.drops.length > 0, 'no drops on the pane');
  assert.ok(f.shares.pane > 0, 'the pane takes no light from the beam');
  near(Math.exp(-f.shares.pane), 1 - pane.drops.reduce((s, p) => s + p.drop, 0) / (Math.PI * pane.extent * pane.extent), 1e-3);
  assert.ok(kept.cones[2] && kept.particles.every((p) => p.cls === 1), 'the pane drops carry the pane cone class');
  // One drop at the axis of the pane, a point, and the width of its disk along x through the frame center.
  const geo = model.geometry;
  const p = { x: 0, y: 0, drop: 1, dust: 0, radius: 0, h: pane.drops[0].h, cls: 1 };
  const frame = { table: kept.table, particles: [p], iris: rig.iris, scale: geo.irisScale, efl: geo.efl, pixelMm: 0.01 };
  const xs = [];
  for (let k = -400; k <= 400; k++) if (diskGlowAt(frame, k * 0.01, 0).drops[1][1] > 0.5) xs.push(k * 0.01);
  const width = xs[xs.length - 1] - xs[0];
  const para = paraxialTraceOf(rig);
  const toPupil = 200 + (para.entrancePupilZ - rig.lens.surfaces[0].vertexZ);
  const want = (geo.efl * 2 * para.entrancePupilRadius * geo.irisScale) / toPupil;
  near(width, want, 0.1 * want);
  // A pane twice as far draws a disk about half as wide: the sizes of the disks follow the distances of the particles.
  const p2 = { ...p, h: p.h + 200 };
  const xs2 = [];
  for (let k = -400; k <= 400; k++) if (diskGlowAt({ ...frame, particles: [p2] }, k * 0.01, 0).drops[1][1] > 0.5) xs2.push(k * 0.01);
  near((xs2[xs2.length - 1] - xs2[0]) / width, toPupil / (toPupil + 200), 0.1);
});

test('the disk of a large drop is continuous across the field nodes of the pass table', () => {
  const raw = readJSON('lenses/distagon-1973.28mm.json');
  const rig = dirtyRig({ drops: { coverage: 0.05 } }, normalizeRig(raw));
  const model = contaminationModel(rig);
  const kept = keptDisks(rig, model, scatterFractions(rig, model, [550]));
  const geo = model.geometry;
  const T = kept.table;
  const P = [2, 0];
  const frame = { table: T, particles: [{ x: P[0], y: P[1], drop: 1, dust: 0, radius: 1.4, h: T.z - sagAt(rig, P[0], P[1]) }], iris: rig.iris, scale: geo.irisScale, efl: geo.efl, pixelMm: 0.03 };
  const nf = DISK_FIELD_NODES;
  let worst = 0;
  let edges = 0;
  for (let k = 1; k < nf - 1; k++) {
    const x = -(T.tauMax * k) / (nf - 1) * geo.efl;
    const a = diskGlowAt(frame, x - 1e-7, 0).drops[0][1];
    const b = diskGlowAt(frame, x + 1e-7, 0).drops[0][1];
    if (a > 0.02 && a < 0.98) edges++;
    worst = Math.max(worst, Math.abs(a - b));
  }
  assert.ok(edges > 0, 'no field node falls on the edge of the disk');
  assert.ok(worst < 1e-4, `the pass jumps by ${worst} at a field node`);
});

test('dust on an inner surface ahead of the stop draws the disk that rays traced from it to the sensor fill', () => {
  const r = structuredClone(normalizeRig(readJSON('lenses/distagon-1973.28mm.json')));
  r.iris = { ...r.iris, fNumber: 8 };
  r.contamination.inner = { surface: 1, dust: { ...r.contamination.inner.dust, enabled: true, diffuse: 0.5, level: 500 } };
  const rig = normalizeRig(r);
  const j = 1;
  const start = innerStart(rig, j);
  assert.ok(start !== null, 'surface 1 of the Distagon carries no dust');
  const tb = innerTable(rig, j);
  assert.ok(tb && Math.abs(tb.b) > 0, 'no table for surface 1');
  const model = contaminationModel(rig);
  const f = scatterFractions(rig, model, [550]);
  const kept = keptDisks(rig, model, f);
  assert.ok(kept.inner && kept.particles.some((p) => p.table === 1), 'no inner specks among the disk particles');
  assert.ok(f.shares.inner > 0, 'the inner dust takes no light from the beam');
  // One speck on surface 1 off the axis: the landing points of rays traced from it through the rest of the lens, every rim and the iris clipping.
  const P = [2, 0.5];
  const lens = rig.lens;
  const n = mediumIndices(lens, AUTO_FOCUS_LAMBDA_NM);
  const pz = lens.surfaces[j].vertexZ + sagAt(rig, P[0], P[1], j);
  const geo = model.geometry;
  const xs = [];
  for (let iy = -60; iy <= 60; iy++) {
    for (let ix = -60; ix <= 60; ix++) {
      let d = [ix * 0.012, iy * 0.012, 1];
      const l0 = Math.hypot(...d);
      d = d.map((v) => v / l0);
      let pos = [P[0], P[1], pz];
      let ok = true;
      for (let k = start; k < lens.surfaces.length && ok; k++) {
        const s = lens.surfaces[k];
        const t = intersectSurfaceOf(s, pos, d);
        if (!(t >= 0)) { ok = false; break; }
        pos = pos.map((v, i) => v + t * d[i]);
        if (s.type === 'stop') {
          const u = pos[0] / s.semiDiameter;
          const v = pos[1] / s.semiDiameter;
          if (Math.hypot(u, v) > Math.min(1, irisEdgeOf(rig, geo.irisScale, Math.atan2(v, u)))) ok = false;
          if (n[k] === n[k + 1]) continue;
        } else if (Math.hypot(pos[0], pos[1]) > s.semiDiameter) ok = false;
        if (!ok) break;
        const o = refractOf(d, surfaceNormalOf(s, pos), n[k], n[k + 1]);
        if (!o) { ok = false; break; }
        const l = Math.hypot(...o);
        d = o.map((v) => v / l);
      }
      if (ok && d[2] > 0) xs.push([pos[0] + ((rig.sensor.z - pos[2]) / d[2]) * d[0], pos[1] + ((rig.sensor.z - pos[2]) / d[2]) * d[1]]);
    }
  }
  assert.ok(xs.length > 20, `${xs.length} rays reach the sensor`);
  const cx = xs.reduce((a, p) => a + p[0], 0) / xs.length;
  const cy = xs.reduce((a, p) => a + p[1], 0) / xs.length;
  const traced = 2 * Math.sqrt(xs.reduce((a, p) => a + (p[0] - cx) ** 2 + (p[1] - cy) ** 2, 0) / xs.length) * Math.SQRT2;
  // The same speck through the table: the pass along x through the traced center.
  const frame = { tables: [kept.table, tb], particles: [{ x: P[0], y: P[1], drop: 0, dust: 1, radius: 0, h: tb.z - sagAt(rig, P[0], P[1], j), cls: 0, table: 1 }], iris: rig.iris, scale: geo.irisScale, efl: geo.efl, pixelMm: 0.005 };
  const inside = [];
  for (let k = -800; k <= 800; k++) {
    const x = cx + k * 0.005;
    if (diskGlowAt(frame, x, cy).inner[1] > 0) inside.push(x);
  }
  const width = inside[inside.length - 1] - inside[0];
  near((inside[0] + inside[inside.length - 1]) / 2, cx, 0.1 * width);
  near(width, traced, 0.15 * traced);
});

test('the speckle of a speck has mean 1, the variance of fully developed speckle, and the hash the engine uses', () => {
  // The same values are pinned in lensed-pack disks.rs.
  assert.equal(pcgHash(1), 2831084092);
  assert.equal(pcgHash(0xffffffff), 3861530882);
  const node = speckleNode(-3, 5, 9);
  near(node[0], 0.199652438851889, 1e-12);
  near(node[1], -0.8689696229738993, 1e-12);
  let sum = 0;
  let squares = 0;
  const n = 200000;
  for (let i = 0; i < n; i++) {
    const v = speckleAt(i * 0.37, i * 0.11 + 3.3, 7);
    sum += v;
    squares += v * v;
  }
  near(sum / n, 1, 0.01);
  near(squares / n - (sum / n) ** 2, 1, 0.03);
  assert.equal(SPECKLE_BAND_SAMPLES, 4);
});

test('the speckle term keeps the mean and falls with the blur of the source', () => {
  const lambdas = [610, 540, 465];
  const rms = (w) => {
    let sum = 0;
    let squares = 0;
    const n = 20000;
    for (let i = 0; i < n; i++) {
      // Directions over 74 by 37 grains about the source.
      const v = speckleTerm(0.1, 3, -0.1 + (i % 200) * 1e-3, -0.05 + Math.floor(i / 200) * 1e-3, w, lambdas, 1);
      sum += v;
      squares += v * v;
    }
    return [sum / n, Math.sqrt(squares / n)];
  };
  const [mean, one] = rms(0);
  assert.ok(Math.abs(mean) < 0.05, `mean ${mean}`);
  // The band draws the grains out along the direction from the source, which lowers the contrast below 1.
  assert.ok(one > 0.2 && one < 1, `rms ${one}`);
  // A source as wide as three grains: the contrast falls by grain over cell, 1 / sqrt(10).
  const grain = (540e-6) / 0.2;
  assert.ok(rms(3 * grain)[1] < one / 2);
  // No radius, no speckle.
  assert.equal(speckleTerm(0, 3, 0.01, 0.01, 0, lambdas, 1), 0);
});

test('missed nodes of a pass table continue the stop UV of the traced nodes beside them', () => {
  const n = 4;
  const data = new Float32Array(2 * n * n * 4);
  // Layer 0: traced in the two left columns with u = x and v = 2 y, missed in the two right ones; layer 1: every node missed.
  for (let l = 0; l < 2; l++) {
    for (let y = 0; y < n; y++) {
      for (let x = 0; x < n; x++) {
        const o = ((l * n + y) * n + x) * 4;
        data.set(l === 0 && x < 2 ? [x, 2 * y, 0.5] : [4, 4, -1], o);
      }
    }
  }
  fillDiskTable(data, n);
  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      const o = (y * n + x) * 4;
      near(data[o], x, 1e-6);
      near(data[o + 1], 2 * y, 1e-6);
      assert.equal(data[o + 2], x < 2 ? 0.5 : -1);
      // A layer without a traced node keeps its values.
      assert.deepEqual([...data.slice(n * n * 4 + o, n * n * 4 + o + 3)], [4, 4, -1]);
    }
  }
});