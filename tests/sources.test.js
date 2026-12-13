import { test } from 'node:test';
import assert from 'node:assert/strict';
import { emittersFromLuminance, emittersFromPositions, fieldPosition, fromEntrancePupil, imageScale, mergeSceneSources, platePixelEmitter } from '../core/sources.js';
import { normalizeRig, AUTO_FOCUS_LAMBDA_NM } from '../core/rig.js';
import { paraxialTrace, sensorToPixel } from '../core/sensor.js';
import { traceRay, propagateToZ } from '../core/trace.js';
import { chiefRayImage } from '../core/starburst.js';
import { readJSON, near } from './fixtures/helpers.js';

const W = 360;
const H = 240;

function testRig() {
  const rig = readJSON('lenses/dgauss.50mm.json');
  // The expected directions and radiances are those of the paraxial image plane, on which the image scale is the efl.
  rig.sensor.focusPlane = 'paraxial';
  rig.sensor.cols = W;
  rig.sensor.rows = H;
  rig.sources.threshold = 1;
  rig.sources.minPixels = 2;
  return rig;
}

function blank() {
  return { width: W, height: H, data: new Float32Array(W * H * 3).fill(0.05) };
}

// Paints a square blob of size x size pixels with its top left pixel at (x0, y0).
function paint(image, x0, y0, size, rgb) {
  for (let y = y0; y < y0 + size; y++) {
    for (let x = x0; x < x0 + size; x++) {
      const p = (y * image.width + x) * 3;
      image.data[p] = rgb[0];
      image.data[p + 1] = rgb[1];
      image.data[p + 2] = rgb[2];
    }
  }
}

function expectedDir(rig, col, row) {
  const efl = paraxialTrace(normalizeRig(rig).lens, 550).efl;
  const x = (0.5 - col / W) * rig.sensor.width;
  const y = (row / H - 0.5) * rig.sensor.height;
  const l = Math.hypot(x, y, efl);
  return [-x / l, -y / l, -efl / l];
}

test('emittersFromLuminance reads NaN and negative infinity as 0 and positive infinity as 65504', () => {
  const rig = testRig();
  const image = blank();
  paint(image, 89, 59, 3, [10, 10, 10]);
  const zeroed = { width: W, height: H, data: Float32Array.from(image.data) };
  // A NaN component inside the blob, lone NaN and negative infinite pixels away from it, and a positive infinite pixel, a source of 65504.
  image.data[(60 * W + 90) * 3 + 1] = NaN;
  zeroed.data[(60 * W + 90) * 3 + 1] = 0;
  for (const [x, y, v, read] of [[200, 100, Infinity, 65504], [300, 50, -Infinity, 0], [150, 200, NaN, 0]]) {
    paint(image, x, y, 2, [v, v, v]);
    paint(zeroed, x, y, 2, [read, read, read]);
  }
  const ours = emittersFromLuminance(image, rig);
  assert.equal(ours.length, 2);
  assert.ok(ours[0].radiance.every(Number.isFinite));
  assert.deepEqual(ours, emittersFromLuminance(zeroed, rig));
});

test('emittersFromLuminance on two bright blobs returns two emitters with the expected directions', () => {
  const rig = testRig();
  const image = blank();
  // Blob A: 3 x 3 at the top left quarter, centroid at pixel position (90.5, 60.5).
  paint(image, 89, 59, 3, [10, 10, 10]);
  // Blob B: 4 x 4 at the bottom right quarter, brighter, centroid at (270, 180).
  paint(image, 268, 178, 4, [40, 20, 10]);
  // A single bright pixel is below minPixels and is dropped.
  paint(image, 20, 200, 1, [100, 100, 100]);
  const emitters = emittersFromLuminance(image, rig);
  assert.equal(emitters.length, 2);
  const [b, a] = emitters;
  for (const [e, col, row] of [[a, 90.5, 60.5], [b, 270, 180]]) {
    const d = expectedDir(rig, col, row);
    for (let c = 0; c < 3; c++) near(e.dir[c], d[c], 1e-12, `dir ${c}`);
    near(Math.hypot(...e.dir), 1, 1e-12, 'unit');
    assert.equal(e.distanceMm, rig.sources.assumedDistanceMm);
  }
  // Top left of the plate is up and to the left in the scene.
  assert.ok(a.dir[0] < 0 && a.dir[1] > 0 && a.dir[2] < 0);
  assert.ok(b.dir[0] > 0 && b.dir[1] < 0);
  // Uniform blobs keep their pixel radiance.
  for (let c = 0; c < 3; c++) near(a.radiance[c], 10, 1e-9, 'radiance A');
  near(b.radiance[0], 40, 1e-9, 'radiance B');
  // Angular radius: the disk with the blob solid angle, sqrt(n A cos^3(theta) / (pi efl^2)) for n pixels of area A at field angle theta.
  const efl = paraxialTrace(normalizeRig(rig).lens, 550).efl;
  const cosTheta = -a.dir[2];
  near(a.angularRadius, Math.sqrt((9 * 0.1 * 0.1 * cosTheta ** 3) / Math.PI) / efl, 1e-7, 'angular radius A');
  assert.equal(a.pixelCount, 9);
});

test('emitters are capped at maxEmitters, brightest first', () => {
  const rig = testRig();
  rig.sources.maxEmitters = 2;
  const image = blank();
  paint(image, 10, 10, 2, [5, 5, 5]);
  paint(image, 100, 100, 2, [50, 50, 50]);
  paint(image, 200, 50, 2, [20, 20, 20]);
  const emitters = emittersFromLuminance(image, rig);
  assert.equal(emitters.length, 2);
  near(emitters[0].radiance[0], 50, 1e-9, 'first');
  near(emitters[1].radiance[0], 20, 1e-9, 'second');
});

test('diagonal neighbors are separate components under 4 connectivity', () => {
  const rig = testRig();
  rig.sources.minPixels = 1;
  const image = blank();
  paint(image, 50, 50, 1, [5, 5, 5]);
  paint(image, 51, 51, 1, [5, 5, 5]);
  assert.equal(emittersFromLuminance(image, rig).length, 2);
});

test('an emitter direction traced through the lens lands back on its blob', () => {
  const rig = testRig();
  const image = blank();
  paint(image, 200, 100, 3, [10, 10, 10]);
  const [e] = emittersFromLuminance(image, rig);
  const n = normalizeRig(rig);
  const px = paraxialTrace(n.lens, 550);
  // Chief ray: through the entrance pupil center, traveling away from the emitter.
  const s = (-20 - px.entrancePupilZ) / e.dir[2];
  const origin = [e.dir[0] * s, e.dir[1] * s, px.entrancePupilZ + e.dir[2] * s];
  const r = traceRay(n.lens, origin, [-e.dir[0], -e.dir[1], -e.dir[2]], 550, null);
  assert.ok(r.alive);
  const hit = propagateToZ(r.pos, r.dir, n.sensor.z);
  const [col, row] = sensorToPixel(n, hit[0], hit[1]);
  near(col, 201.5, 0.5, 'col');
  near(row, 101.5, 0.5, 'row');
});

test('emittersFromPositions takes direction and distance from camera space positions', () => {
  const rig = testRig();
  rig.camera.sceneUnitToMm = 10;
  const colors = blank();
  paint(colors, 100, 80, 2, [10, 10, 10]);
  const positions = { width: W, height: H, data: new Float32Array(W * H * 3).fill(Number.NaN) };
  // The camera sits at world (1, 2, 3) with no rotation; the blob is at world (2, 3, -97), so camera space (1, 1, -100) scene units.
  for (const [x, y] of [[100, 80], [101, 80], [100, 81], [101, 81]]) {
    const p = (y * W + x) * 3;
    positions.data[p] = 2;
    positions.data[p + 1] = 3;
    positions.data[p + 2] = -97;
  }
  const columnLayout = [1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1, 3, 0, 0, 0, 1];
  const rowLayout = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1, 2, 3, 1];
  for (const m of [columnLayout, rowLayout]) {
    const [e] = emittersFromPositions(positions, colors, m, rig);
    const expected = [10, 10, -1000];
    const len = Math.hypot(...expected);
    near(e.distanceMm, len, 1e-6, 'distance');
    for (let c = 0; c < 3; c++) near(e.dir[c], expected[c] / len, 1e-9, `dir ${c}`);
    near(e.radiance[0], 10, 1e-9, 'radiance');
  }
});

// Paints a disk of radius rad pixels centered at (cx, cy) in continuous pixel coordinates; profile maps the distance from the center to a gray value.
function paintDisk(image, cx, cy, rad, profile) {
  for (let y = 0; y < image.height; y++) {
    for (let x = 0; x < image.width; x++) {
      const r = Math.hypot(x + 0.5 - cx, y + 0.5 - cy);
      if (r > rad) continue;
      const v = profile(r);
      const p = (y * image.width + x) * 3;
      image.data[p] = v;
      image.data[p + 1] = v;
      image.data[p + 2] = v;
    }
  }
}

// Luminance times solid angle of an emitter, using the solid angle of its angular radius.
function flux(e) {
  return (0.2126 * e.radiance[0] + 0.7152 * e.radiance[1] + 0.0722 * e.radiance[2]) * Math.PI * e.angularRadius * e.angularRadius;
}

test('components away from the plate edge are in frame, not edge, and keep their visible centroid', () => {
  const rig = testRig();
  const image = blank();
  paint(image, 89, 59, 3, [10, 10, 10]);
  const [e] = emittersFromLuminance(image, rig);
  assert.equal(e.inFrame, true);
  assert.equal(e.edge, false);
  assert.equal(e.hiddenFraction, 0);
  near(e.pixel[0], 90.5, 1e-12, 'col');
});

test('a uniform disk sliding out of the right edge keeps its center and flux until most of it is hidden', () => {
  const rig = testRig();
  const rad = 8;
  const row = 120.3;
  let reference = null;
  for (let off = -2 * rad; off <= rad - 2; off += 1) {
    const image = blank();
    const cx = W + off;
    paintDisk(image, cx, row, rad, () => 10);
    const [e] = emittersFromLuminance(image, rig);
    if (reference === null) reference = flux(e);
    assert.equal(e.edge, off > -rad - 1, `edge flag at offset ${off}`);
    if (e.hiddenFraction > 0.75) continue;
    near(e.pixel[0], cx, 1, `center col at offset ${off}`);
    near(e.pixel[1], row, 0.5, `center row at offset ${off}`);
    near(flux(e) / reference, 1, 0.1, `flux at offset ${off}, hidden fraction ${e.hiddenFraction}`);
    for (let c = 0; c < 3; c++) near(e.radiance[c], 10, 1e-6, 'radiance');
    // The estimated center leaves the frame once the true center is a pixel or more past the edge.
    if (off >= 1) assert.equal(e.inFrame, false, `off frame at offset ${off}`);
    if (off <= -1) assert.equal(e.inFrame, true, `in frame at offset ${off}`);
  }
});

test('a disk with a bright core keeps its flux while its center is inside the plate', () => {
  const rig = testRig();
  const rad = 8;
  let reference = null;
  for (let off = -2 * rad; off <= 0; off += 1) {
    const image = blank();
    paintDisk(image, W + off, 120.3, rad, (r) => 2 + 40 * Math.exp(-(r * r) / (2 * (rad / 3) ** 2)));
    const [e] = emittersFromLuminance(image, rig);
    if (reference === null) reference = flux(e);
    near(flux(e) / reference, 1, 0.1, `flux at offset ${off}`);
  }
});

test('a disk leaving through the top right corner is extrapolated past both edges', () => {
  const rig = testRig();
  const rad = 20;
  const image = blank();
  paintDisk(image, W - 8, 8, rad, () => 10);
  const [e] = emittersFromLuminance(image, rig);
  assert.equal(e.edge, true);
  near(e.pixel[0], W - 8, 1, 'col');
  near(e.pixel[1], 8, 1, 'row');
  assert.ok(e.hiddenFraction > 0.3, `hidden fraction ${e.hiddenFraction}`);
});

test('fieldPosition classifies directions in frame, in the overscan border, and beyond it', () => {
  const rig = normalizeRig(testRig());
  const efl = paraxialTrace(rig.lens, 550).efl;
  // The pinhole image of a direction is efl dir / dir[2], inverted, so the scene's top right maps to the sensor's bottom left.
  const toward = (x, y) => {
    const l = Math.hypot(x, y, efl);
    return [-x / l, -y / l, -efl / l];
  };
  const inside = fieldPosition(toward(10, 5), rig);
  assert.equal(inside.inFrame, true);
  near(inside.sensor[0], 10, 1e-9, 'sensor x');
  const corner = fieldPosition(toward(-19, -13), rig);
  assert.equal(corner.inFrame, false);
  assert.equal(corner.inOverscan, true);
  assert.ok(corner.deg[0] > 0 && corner.deg[1] > 0, 'the scene top right has positive angles');
  const far = fieldPosition(toward(-40, 0), rig);
  assert.equal(far.inOverscan, false);
  near(far.fieldDeg, Math.atan(40 / efl) * 180 / Math.PI, 1e-9, 'field angle');
  assert.equal(fieldPosition([0, 0, 1], rig).inFrame, false);
});

test('a plate light on an anamorphic lens images back onto its own pixel', () => {
  // The Cooke Anamorphic/i Special Flare 50mm lookalike: the plate maps through eflX across, so the chief ray of the extracted direction lands where the light was, within the lens distortion the paraxial pinhole leaves out.
  const rig = normalizeRig(readJSON('lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json'));
  const w = rig.sensor.cols;
  const h = rig.sensor.rows;
  const p = paraxialTrace(rig.lens, 550);
  assert.ok(Math.abs(p.eflX / p.efl - 0.5) < 0.01);
  for (const [fc, fr] of [[0.2, 0.4], [0.7, 0.25], [0.45, 0.8]]) {
    const image = { width: w, height: h, data: new Float32Array(w * h * 3) };
    const col = Math.round(w * fc);
    const row = Math.round(h * fr);
    for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) image.data.fill(50, ((row + dy) * w + col + dx) * 3, ((row + dy) * w + col + dx) * 3 + 3);
    const [e] = emittersFromLuminance(image, rig);
    const pos = fieldPosition(e.dir, rig);
    near(pos.sensor[0], (0.5 - (col + 0.5) / w) * rig.sensor.width, 1e-6, 'pinhole x');
    const hit = chiefRayImage(rig, e);
    const px = (0.5 - hit.x / rig.sensor.width) * w;
    const py = (0.5 + hit.y / rig.sensor.height) * h;
    // 3 percent of the distance from the center, for distortion.
    const tol = 0.03 * Math.hypot(col + 0.5 - w / 2, row + 0.5 - h / 2) + 1;
    assert.ok(Math.hypot(px - (col + 0.5), py - (row + 0.5)) < tol, `pixel ${col}, ${row} imaged at ${px.toFixed(1)}, ${py.toFixed(1)}`);
  }
});

test('fromEntrancePupil moves a scene emitter from the camera center at the entrance pupil to the first vertex, and leaves an emitter at infinity alone', () => {
  const rig = normalizeRig(testRig());
  const z = paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM).entrancePupilZ;
  assert.ok(z > 0, 'the pupil lies behind the front vertex');
  const d = 120;
  const dir = [0.3 / Math.hypot(0.3, 1), 0, -1 / Math.hypot(0.3, 1)];
  const [moved, far, none] = fromEntrancePupil([{ dir, distanceMm: d }, { dir, distanceMm: Infinity }, { dir }], rig);
  const p = [dir[0] * d, 0, dir[2] * d + z];
  near(moved.distanceMm, Math.hypot(...p), 1e-9, 'distance');
  near(moved.dir[0], p[0] / Math.hypot(...p), 1e-12, 'dir x');
  // Seen from the pupil the emitter keeps its direction: the vertex point minus the pupil is along dir.
  near(Math.atan2(moved.dir[0] * moved.distanceMm, -(moved.dir[2] * moved.distanceMm - z)), Math.atan2(dir[0], -dir[2]), 1e-12, 'angle from the pupil');
  assert.deepEqual(far.dir, dir);
  assert.deepEqual(none.dir, dir);
});

test('the last sliver of a source leaving the frame, whose outline no circle fits, is not emitted', () => {
  const rig = testRig();
  // A bright disk whose center is 7.2 px past the right edge of the plate leaves a column of a few pixels: a straight outline.
  const image = blank();
  paintDisk(image, W + 7.2, 120.5, 8, () => 10);
  let lit = 0;
  for (let i = 0; i < W * H; i++) if (image.data[i * 3] >= 5) lit++;
  assert.ok(lit > 0 && lit < 12, `${lit} pixels lit`);
  assert.deepEqual(emittersFromLuminance(image, rig), []);
  // Further in, the outline is a curve again and the source is extrapolated past the edge.
  const wider = blank();
  paintDisk(wider, W + 4.2, 120.5, 8, () => 10);
  const [e] = emittersFromLuminance(wider, rig);
  assert.ok(e && e.edge && e.hiddenFraction > 0.5 && e.pixel[0] > W, JSON.stringify(e && { pixel: e.pixel, hidden: e.hiddenFraction }));
});

// The case engine/lensed-core/tests/merge_scene_sources.rs checks the same way.
test('mergeSceneSources drops the plate sources within the match radius beyond a scene light', () => {
  const at = (deg, angularRadius = 0, name = '') => ({ dir: [Math.sin((deg * Math.PI) / 180), 0, -Math.cos((deg * Math.PI) / 180)], radiance: [1, 1, 1], angularRadius, name });
  const plate = [at(0, 0, 'a'), at(2, 0, 'b'), at(8, 0, 'c'), at(13.5, 0, 'd')];
  const scene = [at(1.5, 0, 's'), at(12, (2 * Math.PI) / 180, 't')];
  // b is 0.5 degrees from s; d is 1.5 degrees from t, inside its 2 degree disk plus the 1 degree radius; a is 1.5 degrees from s, outside.
  assert.deepEqual(mergeSceneSources(plate, scene, 1).map((e) => e.name), ['a', 'c', 's', 't']);
  assert.deepEqual(mergeSceneSources(plate, [], 1).map((e) => e.name), ['a', 'b', 'c', 'd']);
  assert.deepEqual(mergeSceneSources([], scene, 1).map((e) => e.name), ['s', 't']);
});

// The Thalia 70 mm lookalike on a 2000 by 2000 pixel frame, sensor.z auto, focused at focusMm on the plane of sensor.focusPlane `plane`.
function thalia(focusMm, plane = 'best') {
  const rig = readJSON('lenses/lookalike/leitz-thalia/leitz-thalia.70mm.json');
  rig.sensor.z = 'auto';
  rig.sensor.focusPlane = plane;
  rig.sensor.focusDistanceMm = focusMm;
  rig.sensor.cols = 2000;
  rig.sensor.rows = 2000;
  return normalizeRig(rig);
}

// The cases engine/lensed-core/tests/image_scale.rs and engine/lensed-pack/tests/manual_source_lands.rs check the same way.
test('imageScale is the paraxial efl at infinity focus and grows with the extension at close focus', () => {
  const far = thalia(1e9, 'paraxial');
  const p = paraxialTrace(far.lens, AUTO_FOCUS_LAMBDA_NM);
  assert.deepEqual(imageScale(far, far.sources.assumedDistanceMm), [p.eflX, p.efl]);
  const close = thalia(330, 'paraxial');
  const [across, down] = imageScale(close, close.sources.assumedDistanceMm);
  assert.equal(across, down);
  assert.ok(Math.abs(down / p.efl - 1.329) < 0.002, `scale ${down} against efl ${p.efl}`);
});

test('a manual source lands on its pixel at infinity and at close focus', () => {
  for (const focus of [1e9, 330]) {
    const rig = thalia(focus);
    for (const [col, row] of [[1300, 1150], [850, 700], [1000, 1300]]) {
      const e = platePixelEmitter(rig, 2000, 2000, col, row, 3, [10, 10, 10]);
      const hit = chiefRayImage(rig, e, AUTO_FOCUS_LAMBDA_NM);
      assert.ok(hit, `focus ${focus}: the chief ray reaches the sensor`);
      const [c, r] = sensorToPixel(rig, hit.x, hit.y);
      assert.ok(Math.abs(c - col) <= 2 && Math.abs(r - row) <= 2, `focus ${focus} mm: marker (${col}, ${row}), primary image (${c}, ${r})`);
      // fieldPosition draws the direction back at the pixel it came from.
      const at = fieldPosition(e.dir, rig);
      const [fc, fr] = sensorToPixel(rig, at.sensor[0], at.sensor[1]);
      near(fc, col, 1e-9);
      near(fr, row, 1e-9);
    }
  }
});
