// core/handles.js keeps one handle of the WebAssembly module per lens object and traces rays in batches.
// Each batch result is compared with traceRay and paraxialTrace of core/, ray by ray.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { lensHandle, forgetLens, paraxialOf, traceRays, encodeSequence, RAY_STRIDE, RESULT_STRIDE, RESULT } from '../core/handles.js';
import { normalizeRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { traceRay, mediumIndices, encounterSequence } from '../core/trace.js';
import { enumerateGhosts, ghostPathOf } from '../core/ghosts.js';

const load = (name) => JSON.parse(readFileSync(new URL(`../lenses/${name}`, import.meta.url), 'utf8'));

const close = (a, b, at) => assert.ok(a === b || Math.abs(a - b) <= 1e-9 * (1 + Math.abs(b)), `${at}: ${a} vs ${b}`);

// Rays across the first surface at three field slopes and two wavelengths, RAY_STRIDE numbers each.
function rays(lens) {
  const sd = lens.surfaces[0].semiDiameter;
  const out = [];
  for (const f of [-0.7, 0, 0.4, 0.9]) {
    for (const [tx, ty] of [[0, 0], [0.12, -0.05], [0.3, 0.1]]) {
      for (const lambda of [450, 600]) out.push(f * sd * 0.5, 0.3 * f * sd * 0.5, -2 * sd, tx, ty, 1, lambda);
    }
  }
  return Float64Array.from(out);
}

function assertSame(lens, list, path, options, label) {
  const out = traceRays(lens, list, path, options);
  assert.equal(out.length, (list.length / RAY_STRIDE) * RESULT_STRIDE);
  let alive = 0;
  for (let i = 0; i < list.length / RAY_STRIDE; i++) {
    const r = list.subarray(i * RAY_STRIDE, (i + 1) * RAY_STRIDE);
    const want = traceRay(lens, [r[0], r[1], r[2]], [r[3], r[4], r[5]], r[6], path, options);
    const got = out.subarray(i * RESULT_STRIDE, (i + 1) * RESULT_STRIDE);
    const at = `${label} ray ${i}`;
    assert.equal(got[RESULT.alive] === 1, want.alive, at);
    for (let c = 0; c < 3; c++) {
      close(got[RESULT.pos + c], want.pos[c], `${at} pos`);
      close(got[RESULT.dir + c], want.dir[c], `${at} dir`);
    }
    close(got[RESULT.throughput], want.throughput, `${at} throughput`);
    if (want.stopUV === null) assert.ok(Number.isNaN(got[RESULT.stopUV]), at);
    else for (let c = 0; c < 2; c++) close(got[RESULT.stopUV + c], want.stopUV[c], `${at} stopUV`);
    close(got[RESULT.stopThroughput], want.stopThroughput, `${at} stopThroughput`);
    assert.equal(got[RESULT.rim], want.rim, `${at} rim`);
    close(got[RESULT.rimThroughput], want.rimThroughput, `${at} rimThroughput`);
    if (want.alive) alive++;
  }
  return alive;
}

test('one handle is kept per lens object and made again when a part is replaced', () => {
  const lens = normalizeRig(load('dgauss.50mm.json')).lens;
  const h = lensHandle(lens);
  assert.equal(lensHandle(lens), h);
  lens.sensorPlane = { ...lens.sensorPlane, reflectance: 0.2 };
  const h2 = lensHandle(lens);
  assert.notEqual(h2, h);
  forgetLens(lens);
  assert.notEqual(lensHandle(lens), h2);
});

test('paraxialOf gives the values of paraxialTrace', () => {
  for (const name of ['dgauss.50mm.json', 'distagon-1973.28mm.json', 'sirui-2019.35mm.json']) {
    const lens = normalizeRig(load(name)).lens;
    for (const lambda of [450, 550, 587.56]) {
      const want = paraxialTrace(lens, lambda);
      const got = paraxialOf(lens, lambda);
      assert.deepEqual(Object.keys(got), Object.keys(want));
      for (const k of Object.keys(want)) close(got[k], want[k], `${name} ${lambda} ${k}`);
    }
  }
});

test('traceRays gives the rays of traceRay on the direct path and on ghost, sensor, iris face, and wall paths', () => {
  let alive = 0;
  let paths = 0;
  for (const name of ['dgauss.50mm.json', 'distagon-1973.28mm.json', 'sirui-2019.35mm.json']) {
    const doc = load(name);
    doc.iris = { ...(doc.iris || {}), faceReflectance: 0.3 };
    doc.lens.barrel = { enabled: true };
    doc.lens.hood = { enabled: true };
    const lens = normalizeRig(doc).lens;
    const list = rays(lens);
    alive += assertSame(lens, list, null, null, `${name} direct`);
    assertSame(lens, list, null, { geometryOnly: true }, `${name} geometry`);
    const ghosts = enumerateGhosts(lens, 4);
    const pick = (test) => ghosts.filter(test).filter((g, i, all) => i === 0 || i === Math.floor(all.length / 2));
    const kinds = [(g) => /^\d/.test(g.id) && !g.id.includes('x'), (g) => g.id.startsWith('s-'), (g) => g.id.includes('x'), (g) => g.id.startsWith('f-'), (g) => g.id.startsWith('w-')];
    for (const kind of kinds) {
      for (const g of pick(kind)) {
        alive += assertSame(lens, list, ghostPathOf(g), null, `${name} ${g.id}`);
        paths++;
      }
    }
    const wall = ghosts.find((g) => g.id.startsWith('w-'));
    assertSame(lens, list, ghostPathOf(wall), { wallTilt: [0.01, -0.02] }, `${name} wall tilt`);
    assertSame(lens, list, ghostPathOf(wall), { wallFacets: true }, `${name} wall facets`);
  }
  assert.ok(alive > 20, `${alive} live rays`);
  assert.ok(paths >= 8, `${paths} paths`);
});

test('traceRays takes the media and the sequence a caller computed', () => {
  const lens = normalizeRig(load('dgauss.50mm.json')).lens;
  const list = rays(lens).filter((v, i) => Math.floor(i / RAY_STRIDE) % 2 === 0);
  const path = { reflectAt: [4, 1] };
  const options = { media: mediumIndices(lens, 450), sequence: encounterSequence(lens, path) };
  assertSame(lens, list, path, options, 'media and sequence');
  const encoded = traceRays(lens, list, null, { sequence: encodeSequence(options.sequence) });
  assert.deepEqual(encoded, traceRays(lens, list, path));
});

test('an invalid path throws the message of encounterSequence', () => {
  const lens = normalizeRig(load('dgauss.50mm.json')).lens;
  for (const path of [{ reflectAt: [1, 4] }, { reflectAt: [4] }, { wallAt: 0 }, { reflectAt: [4, -1] }]) {
    let want;
    try {
      encounterSequence(lens, path);
    } catch (err) {
      want = err.message;
    }
    assert.ok(want, JSON.stringify(path));
    assert.throws(() => traceRays(lens, rays(lens), path), { message: want });
  }
});
