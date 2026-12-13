// The WebAssembly module of the Rust core (host/web/wasm/) is what tools/wasm.mjs builds from engine/lensed-core, engine/lensed-pack, and engine/lensed-wasm.
// The module of the GPU engine (host/web/engine/) is what it builds from those two crates, engine/lensed-gpu, engine/lensed-gpu-web, and kernels/.
// The first two tests need no Rust toolchain: they compare the hashes build.json records with the sources and the built files.
// The others load the module from disk through core/wasm.js and compare its calls with core/rig.js and core/sensor.js on lenses/dgauss.50mm.json.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { stale, MODULES } from '../tools/wasm.mjs';
import { wasm } from '../core/wasm.js';
import { normalizeRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';

const DGAUSS = readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8');

// Asserts two JSON values are equal, numbers within a relative tolerance.
function assertClose(actual, expected, tolerance, at) {
  if (typeof expected === 'number') {
    assert.equal(typeof actual, 'number', at);
    assert.ok(Math.abs(actual - expected) <= tolerance * (1 + Math.abs(expected)), `${at}: ${actual} vs ${expected}`);
  } else if (Array.isArray(expected)) {
    assert.ok(Array.isArray(actual), at);
    assert.equal(actual.length, expected.length, `${at}: length`);
    expected.forEach((e, i) => assertClose(actual[i], e, tolerance, `${at}[${i}]`));
  } else if (expected && typeof expected === 'object') {
    assert.ok(actual && typeof actual === 'object' && !Array.isArray(actual), at);
    assert.deepEqual(Object.keys(actual).sort(), Object.keys(expected).sort(), `${at}: keys`);
    for (const k of Object.keys(expected)) assertClose(actual[k], expected[k], tolerance, `${at}.${k}`);
  } else {
    assert.equal(actual, expected, at);
  }
}

test('host/web/wasm is up to date with the Rust sources (run node tools/wasm.mjs build)', () => {
  assert.deepEqual(stale(), [], 'run node tools/wasm.mjs build');
});

test('host/web/engine is up to date with the Rust sources and the kernels (run node tools/wasm.mjs build)', () => {
  assert.deepEqual(stale(MODULES.engine), [], 'run node tools/wasm.mjs build');
});

test('the module loads from disk and names its version', () => {
  assert.match(wasm().lensed_version(), /^lensed \d+\.\d+\.\d+ \(lensed-wasm, /);
});

test('normalize_rig gives the rig of normalizeRig', () => {
  const ours = JSON.parse(wasm().normalize_rig(DGAUSS));
  // JSON text carries no undefined members and no -0, so the JavaScript rig goes through JSON first.
  const expected = JSON.parse(JSON.stringify(normalizeRig(JSON.parse(DGAUSS))));
  assertClose(ours, expected, 1e-12, 'rig');
});

test('paraxial and focal_length give the values of paraxialTrace', () => {
  const lens = normalizeRig(JSON.parse(DGAUSS)).lens;
  for (const lambda of [550, 587.56]) {
    const expected = paraxialTrace(lens, lambda);
    assertClose(JSON.parse(wasm().paraxial(DGAUSS, lambda)), JSON.parse(JSON.stringify(expected)), 1e-9, `paraxial ${lambda}`);
    assertClose(wasm().focal_length(DGAUSS, lambda), expected.efl, 1e-9, `focal length ${lambda}`);
  }
});

test('an error of the core is thrown with its message', () => {
  assert.throws(() => wasm().normalize_rig('[]'), { message: 'rig: must be an object' });
  assert.throws(() => wasm().focal_length('{', 550), /^Error: rig: invalid JSON/);
});

test('a panic in the module is thrown with its location and message, and the module still answers', () => {
  assert.throws(() => wasm().raise_panic('first panic'), /^Error: lensed-wasm: panicked at .*bindings\.rs:\d+:\d+:\nfirst panic$/);
  assert.throws(() => wasm().raise_panic('second panic'), /second panic$/);
  assert.equal(wasm().take_panic(), undefined);
  assert.match(wasm().lensed_version(), /^lensed /);
});
