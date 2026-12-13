import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig } from '../core/rig.js';
import {
  stmap, stmapSetup, distortUV, undistortUV, sensorToUV, uvToSensor, pixelCenterToSensor, INVALID_UV,
} from '../core/stmap.js';
import { sensorToPixel } from '../core/sensor.js';
import { readJSON, near } from './fixtures/helpers.js';

// tests/fixtures/stmap_dgauss_gpu64.json holds kernels/stmap.wgsl output on a 64 by 64 grid, captured in the browser with parityImage from host/web/gpu/stmap.js.
// Recapture it after any change to core/stmap.js, kernels/stmap.wgsl, or the rig.
const GPU_FIXTURE = 'tests/fixtures/stmap_dgauss_gpu64.json';
const GPU_TOLERANCE = 1e-4;

// The double Gauss with the sensor on the paraxial image of its focus distance (sensor.focusPlane "paraxial"), the rig of the GPU fixture.
const rig = normalizeRig({ ...readJSON('lenses/dgauss.50mm.json'), sensor: { ...readJSON('lenses/dgauss.50mm.json').sensor, focusPlane: 'paraxial' } });
const setup = stmapSetup(rig);
const lens = rig.lens;

test('uv follows the Nuke convention: origin bottom left, u right, v up', () => {
  const s = rig.sensor;
  // A sensor point maps to u = col / cols and v = 1 - row / rows with sensorToPixel.
  for (const [x, y] of [[3, -2], [-10, 7], [17.9, 11.9]]) {
    const [col, row] = sensorToPixel(rig, x, y);
    const [u, v] = sensorToUV(setup, x, y);
    near(u, col / s.cols, 1e-12, 'u');
    near(v, 1 - row / s.rows, 1e-12, 'v');
    const back = uvToSensor(setup, u, v);
    near(back[0], x, 1e-12, 'x');
    near(back[1], y, 1e-12, 'y');
  }
  // The top left pixel of a map sits at small u and large v.
  const m = stmap(rig, { cols: 8, rows: 8 });
  assert.ok(m.data[0] < 0.1 && m.data[1] > 0.9);
  // u grows along a row and v falls down a column.
  assert.ok(m.data[3] > m.data[0]);
  assert.ok(m.data[8 * 3 + 1] < m.data[1]);
});

test('the axis maps to the image center in both maps', () => {
  for (const fn of [distortUV, undistortUV]) {
    const uv = fn(lens, setup, 0, 0, 550);
    near(uv[0], 0.5, 1e-12, 'u');
    near(uv[1], 0.5, 1e-12, 'v');
  }
});

test('near the axis the maps approach the identity', () => {
  const x = 0.2;
  const y = -0.1;
  const expected = sensorToUV(setup, x, y);
  for (const fn of [distortUV, undistortUV]) {
    const uv = fn(lens, setup, x, y, 550);
    near(uv[0], expected[0], 1e-6, 'u');
    near(uv[1], expected[1], 1e-6, 'v');
  }
});

test('distort and undistort are inverses', () => {
  for (const [u, v] of [[0.01, 0.99], [0.25, 0.6], [0.9, 0.1], [0, 0], [1, 1], [0.5, 0.97]]) {
    const [x, y] = uvToSensor(setup, u, v);
    const lensed = undistortUV(lens, setup, x, y, 550);
    const [lx, ly] = uvToSensor(setup, lensed[0], lensed[1]);
    const ideal = distortUV(lens, setup, lx, ly, 550);
    near(ideal[0], u, 1e-9, `u at ${u}, ${v}`);
    near(ideal[1], v, 1e-9, `v at ${u}, ${v}`);
  }
});

test('the double Gauss shows barrel distortion at the corner', () => {
  const [x, y] = pixelCenterToSensor(setup, 64, 64, 0, 0);
  const pixel = sensorToUV(setup, x, y);
  const ideal = distortUV(lens, setup, x, y, 550);
  // The ideal corner lies farther from the center than the lensed corner.
  assert.ok(Math.hypot(ideal[0] - 0.5, ideal[1] - 0.5) > Math.hypot(pixel[0] - 0.5, pixel[1] - 0.5));
});

test('the chromatic maps differ at the corner and agree on the axis', () => {
  const [x, y] = pixelCenterToSensor(setup, 64, 64, 0, 0);
  const blue = distortUV(lens, setup, x, y, 450);
  const red = distortUV(lens, setup, x, y, 650);
  assert.ok(Math.hypot(blue[0] - red[0], blue[1] - red[1]) > 1e-4);
  const b0 = distortUV(lens, setup, 0, 0, 450);
  const r0 = distortUV(lens, setup, 0, 0, 650);
  near(b0[0], r0[0], 1e-12, 'u');
  near(b0[1], r0[1], 1e-12, 'v');
});

test('maps are full resolution, B is 0, and no pixel is invalid on the double Gauss', () => {
  const m = stmap(rig, { kind: 'undistort', cols: 24, rows: 16 });
  assert.equal(m.width, 24);
  assert.equal(m.height, 16);
  assert.equal(m.data.length, 24 * 16 * 3);
  assert.equal(m.invalid, 0);
  for (let i = 0; i < 24 * 16; i++) {
    assert.equal(m.data[i * 3 + 2], 0);
    assert.notEqual(m.data[i * 3], INVALID_UV);
  }
});

test('kernels/stmap.wgsl agrees with core/stmap.js within 1e-4 on a 64 by 64 grid', () => {
  const fixture = readJSON(GPU_FIXTURE);
  assert.equal(readJSON(fixture.rig).name, rig.name);
  const { cols, rows } = fixture;
  assert.equal(cols, 64);
  assert.equal(rows, 64);
  assert.ok(fixture.maps.length >= 2);
  for (const m of fixture.maps) {
    const bytes = Buffer.from(m.uv, 'base64');
    const gpu = new Float32Array(bytes.buffer, bytes.byteOffset, bytes.byteLength / 4);
    assert.equal(gpu.length, cols * rows * 2);
    const cpu = stmap(rig, { kind: m.kind, lambdaNm: m.lambdaNm, cols, rows });
    let max = 0;
    for (let i = 0; i < cols * rows; i++) {
      for (let c = 0; c < 2; c++) max = Math.max(max, Math.abs(cpu.data[i * 3 + c] - gpu[i * 2 + c]));
    }
    assert.ok(max <= GPU_TOLERANCE, `${m.kind} at ${m.lambdaNm} nm: max difference ${max}`);
  }
});
