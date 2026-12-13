import { test } from 'node:test';
import assert from 'node:assert/strict';
import { paraxialTrace, focusZ, sensorToPixel, pixelToSensor, lensSqueeze, plateSensorHeight, nominalSqueeze, frameSensorHeight } from '../core/sensor.js';
import { traceRay, propagateToZ } from '../core/trace.js';
import { layoutSurfaces } from '../core/prescription.js';
import { normalizeRig, defaultRig } from '../core/rig.js';
import { readJSON, near } from './fixtures/helpers.js';

function singlet(n, r1, r2, t, stopFirst) {
  const glass = { n };
  const lensSurfaces = [
    { type: 'sphere', radius: r1, thickness: t, glass, semiDiameter: 10 },
    { type: 'sphere', radius: r2, thickness: stopFirst ? 0 : 5, glass: 'air', semiDiameter: 10 },
  ];
  const stop = { type: 'stop', radius: 0, thickness: stopFirst ? 3 : 0, glass: 'air', semiDiameter: 5 };
  return { surfaces: layoutSurfaces(stopFirst ? [stop, ...lensSurfaces] : [...lensSurfaces, stop]) };
}

test('paraxial efl and bfl of a thick singlet match the thick lens formulas', () => {
  const n = 1.5;
  const r1 = 60;
  const r2 = -40;
  const t = 6;
  const lens = singlet(n, r1, r2, t, true);
  const p1 = (n - 1) / r1;
  const p2 = (1 - n) / r2;
  const power = p1 + p2 - (t / n) * p1 * p2;
  const px = paraxialTrace(lens, 550);
  near(px.efl, 1 / power, 1e-9, 'efl');
  near(px.bfl, (1 / power) * (1 - (t / n) * p1), 1e-9, 'bfl');
});

test('a front stop is its own entrance pupil; a rear stop is its own exit pupil', () => {
  const front = paraxialTrace(singlet(1.5, 60, -40, 6, true), 550);
  near(front.entrancePupilZ, 0, 1e-12, 'EP z');
  near(front.entrancePupilRadius, 5, 1e-12, 'EP radius');
  const rear = singlet(1.5, 60, -40, 6, false);
  const back = paraxialTrace(rear, 550);
  near(back.exitPupilZ, rear.surfaces[2].vertexZ, 1e-12, 'XP z');
  near(back.exitPupilRadius, 5, 1e-12, 'XP radius');
});

test('a rear stop seen through a thin lens forms the entrance pupil the lens equation predicts', () => {
  // Thin lens of focal length f with the stop a distance d behind it: the stop images to a virtual pupil at z = d f / (f - d), magnified by f / (f - d).
  const f = 50;
  const d = 20;
  const lens = { surfaces: layoutSurfaces([
    { type: 'sphere', radius: 50, thickness: 0, glass: { n: 1.5 }, semiDiameter: 10 },
    { type: 'sphere', radius: -50, thickness: d, glass: 'air', semiDiameter: 10 },
    { type: 'stop', radius: 0, thickness: 0, glass: 'air', semiDiameter: 4 },
  ]) };
  const px = paraxialTrace(lens, 550);
  near(px.efl, f, 1e-9, 'efl');
  near(px.entrancePupilZ, (d * f) / (f - d), 1e-9, 'EP z');
  near(px.entrancePupilRadius, (4 * f) / (f - d), 1e-9, 'EP radius');
});

test('double Gauss pupils give its f/2 rating', () => {
  const px = paraxialTrace(normalizeRig(readJSON('lenses/dgauss.50mm.json')).lens, 587.6);
  near(px.efl / (2 * px.entrancePupilRadius), 2, 0.05, 'f-number');
  assert.ok(px.exitPupilRadius > 0 && Number.isFinite(px.exitPupilZ));
});

test('focusZ images an axial object point: real rays from it converge there', () => {
  const lens = normalizeRig(readJSON('lenses/dgauss.50mm.json')).lens;
  const d = 1000;
  const z = focusZ(lens, d, 550);
  assert.ok(z > focusZ(lens, 1e9, 550));
  near(focusZ(lens, Infinity, 550), paraxialTrace(lens, 550).backFocusZ, 1e-9, 'infinity');
  near(focusZ(lens, 1e9, 550), paraxialTrace(lens, 550).backFocusZ, 1e-3, '1e9 mm');
  const slope = 0.0005;
  const r = traceRay(lens, [0, 0, -d], [slope, 0, 1], 550, null);
  assert.ok(r.alive);
  near(propagateToZ(r.pos, r.dir, z)[0], 0, 1e-4, 'paraxial ray at focus');
});

test('sensorToPixel follows the documented flip and pixelToSensor inverts it', () => {
  const rig = defaultRig();
  assert.deepEqual(sensorToPixel(rig, 0, 0), [960, 640]);
  // Positive sensor x and y land left of center and below center, since the output undoes the image inversion.
  const [c, r] = sensorToPixel(rig, 9, 6);
  assert.ok(c < 960 && r > 640);
  assert.deepEqual(sensorToPixel(rig, 18, -12), [0, 0]);
  for (const [x, y] of [[1.25, -3.5], [-17, 11], [0, 0]]) {
    const [col, row] = sensorToPixel(rig, x, y);
    const back = pixelToSensor(rig, col, row);
    near(back[0], x, 1e-12, 'x');
    near(back[1], y, 1e-12, 'y');
  }
});

test('lensSqueeze and plateSensorHeight: a desqueezed plate gets pixels 1 / squeeze as wide as tall on the sensor', () => {
  const anamorphic = normalizeRig(readJSON('lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json'));
  near(lensSqueeze(anamorphic.lens), 2, 0.01);
  assert.equal(lensSqueeze(normalizeRig(readJSON('lenses/dgauss.50mm.json')).lens), 1);
  near(plateSensorHeight(21.3, 960, 540, 2, false), 21.3 * 540 / 960, 1e-12);
  near(plateSensorHeight(21.3, 960, 540, 2, true), 2 * 21.3 * 540 / 960, 1e-12);
  assert.equal(plateSensorHeight(36, 1920, 1080, 1, true), 36 * 1080 / 1920);
  assert.equal(normalizeRig(readJSON('lenses/dgauss.50mm.json')).sources.plateSqueeze, 'desqueezed');
});

test('frameSensorHeight takes the nominal squeeze, so the sensor of a lens that focuses by its groups keeps its height', () => {
  // Without lens.squeeze the nominal squeeze is the traced one.
  const { squeeze, ...lens } = readJSON('lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json').lens;
  const doc = { ...readJSON('lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json'), lens };
  const at = (focus) => normalizeRig({ ...doc, sensor: { ...doc.sensor, z: 'auto', focusDistanceMm: focus } });
  const [nearRig, farRig] = [at(429), at(547.3824820521024)];
  assert.ok(Math.abs(lensSqueeze(nearRig.lens) - lensSqueeze(farRig.lens)) > 1e-3, 'the traced squeeze changes with the focus');
  assert.equal(nominalSqueeze(nearRig.lens), nominalSqueeze(farRig.lens));
  assert.equal(nominalSqueeze(farRig.lens), farRig.lens.focus.squeeze);
  near(nominalSqueeze(farRig.lens), 2, 1e-6);
  assert.equal(frameSensorHeight(nearRig, 1920, 1080, true), frameSensorHeight(farRig, 1920, 1080, true));
  assert.equal(frameSensorHeight(farRig, 1920, 1080, true), plateSensorHeight(farRig.sensor.width, 1920, 1080, farRig.lens.focus.squeeze, true));
  assert.equal(frameSensorHeight(farRig, 1920, 1080, false), plateSensorHeight(farRig.sensor.width, 1920, 1080, 1, false));
  const dgauss = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  assert.equal(frameSensorHeight(dgauss, 1920, 1080, true), dgauss.sensor.width * 1080 / 1920);
});

test('lens.squeeze round trips, is a number above 0, and is the nominal squeeze and the frame height', async () => {
  const { validateRig } = await import('../core/rig.js');
  const doc = readJSON('lenses/lookalike/kowa-cine-prominar-anamorphic/kowa-cine-prominar-anamorphic.40mm.json');
  assert.equal(doc.lens.squeeze, 2, 'the lens file states 2');
  const at = (focus, squeeze) => {
    const { squeeze: _, ...lens } = doc.lens;
    return { ...doc, lens: squeeze === undefined ? lens : { squeeze, ...lens }, sensor: { ...doc.sensor, z: 'auto', focusDistanceMm: focus }, sources: { ...doc.sources, plateSqueeze: 'desqueezed' } };
  };
  const stated = normalizeRig(at(1e9, 1.8));
  assert.equal(stated.lens.squeeze, 1.8);
  assert.equal(normalizeRig(JSON.parse(JSON.stringify(stated))).lens.squeeze, 1.8);
  assert.equal('squeeze' in normalizeRig(at(1e9)).lens, false, 'absent stays absent');
  const v = validateRig(at(1e9, 1.946));
  assert.equal(v.ok, true, v.errors.join('; '));
  assert.deepEqual(v.warnings.filter((w) => w.startsWith('lens.squeeze')), []);
  for (const bad of [0, -2, '2x', null, [2]]) {
    assert.ok(validateRig(at(1e9, bad)).errors.includes('lens.squeeze: must be a number above 0'), `${JSON.stringify(bad)}`);
  }
  for (const focus of [429, 547.3824820521024]) {
    const rig = normalizeRig(at(focus, 2));
    const without = normalizeRig(at(focus));
    assert.equal(nominalSqueeze(rig.lens), 2, `stated at ${focus} mm`);
    assert.equal(nominalSqueeze(without.lens), without.lens.focus.squeeze, `traced at ${focus} mm`);
    assert.equal(lensSqueeze(rig.lens), lensSqueeze(without.lens), `the traced squeeze ignores lens.squeeze at ${focus} mm`);
    assert.equal(frameSensorHeight(rig, 1920, 1080, true), (rig.sensor.width * 1080) / 1920 * 2, `height at ${focus} mm`);
    assert.equal(frameSensorHeight(without, 1920, 1080, true), plateSensorHeight(without.sensor.width, 1920, 1080, without.lens.focus.squeeze, true), `height without the field at ${focus} mm`);
  }
});

test('a camera aperture maps to the sensor width over the lens squeeze', async () => {
  const { cameraSensorWidth, lensSqueeze } = await import('../core/sensor.js');
  const { normalizeRig } = await import('../core/rig.js');
  const { readJSON } = await import('./fixtures/helpers.js');
  const sirui = normalizeRig(readJSON('lenses/sirui-2019.35mm.json'));
  const s = lensSqueeze(sirui.lens);
  assert.ok(s > 1.2 && s < 1.45, `squeeze ${s}`);
  assert.equal(cameraSensorWidth(36, sirui.lens), 36 / 1.33, 'over the squeeze the lens file states');
  const { squeeze, ...lens } = readJSON('lenses/sirui-2019.35mm.json').lens;
  assert.equal(cameraSensorWidth(36, normalizeRig({ ...readJSON('lenses/sirui-2019.35mm.json'), lens }).lens), 36 / s, 'over the traced squeeze without lens.squeeze');
  const dgauss = normalizeRig(readJSON('lenses/dgauss.50mm.json'));
  assert.equal(cameraSensorWidth(36, dgauss.lens), 36);
});

// With the camera's focal length the sensor sees the camera's field, so a scene point lands on the pixel the camera puts it on whatever the lens, spherical or anamorphic.
test('a camera focal length sizes the sensor so the pinhole matches the camera', async () => {
  const { cameraSensorWidth, plateSensorHeight, lensSqueeze } = await import('../core/sensor.js');
  const { normalizeRig } = await import('../core/rig.js');
  const { fieldPosition } = await import('../core/sources.js');
  const { readJSON } = await import('./fixtures/helpers.js');
  const [cols, rows, aperture, focal] = [1280, 720, 20.955, 32];
  const dir = [0.18, 0.13, -1];
  const n = Math.hypot(...dir);
  const unit = dir.map((v) => v / n);
  // The CG camera: square pixels, the aperture across.
  const want = [(0.5 + (focal * (dir[0] / -dir[2])) / aperture) * cols, (0.5 - (focal * (dir[1] / -dir[2])) / ((aperture * rows) / cols)) * rows];
  for (const file of ['lenses/dgauss.50mm.json', 'lenses/sirui-2019.35mm.json']) {
    // On the paraxial image plane (sensor.focusPlane "paraxial") the image scale is the efl the sensor width is sized by.
    const rig = normalizeRig({ ...readJSON(file), sensor: { ...readJSON(file).sensor, focusPlane: 'paraxial' } });
    rig.sensor.cols = cols;
    rig.sensor.rows = rows;
    rig.sensor.width = cameraSensorWidth(aperture, rig.lens, focal);
    rig.sensor.height = plateSensorHeight(rig.sensor.width, cols, rows, lensSqueeze(rig.lens), true);
    const fp = fieldPosition(unit, normalizeRig(rig));
    const got = [(0.5 - fp.sensor[0] / rig.sensor.width) * cols, (0.5 + fp.sensor[1] / rig.sensor.height) * rows];
    // Down, the sensor height takes the squeeze at the d line (lensSqueeze) and the pinhole the efl at 550 nm, which differ by under 0.1 pixel here.
    assert.ok(Math.abs(got[0] - want[0]) < 1e-6 && Math.abs(got[1] - want[1]) < 0.1, `${file}: ${got} vs ${want}`);
  }
});

// With camera.fit physical the camera's focal length is ignored: the sensor is the aperture over the squeeze, so a lens of another focal length moves the point by the focal ratio.
test('camera.fit physical ignores the focal length and the lens focal length changes the framing', async () => {
  const { cameraSensorWidth } = await import('../core/sensor.js');
  const { AUTO_FOCUS_LAMBDA_NM, validateRig } = await import('../core/rig.js');
  const { fieldPosition } = await import('../core/sources.js');
  const { readJSON } = await import('./fixtures/helpers.js');
  assert.equal(defaultRig().camera.fit, 'camera');
  assert.equal(validateRig({ ...defaultRig(), camera: { sceneUnitToMm: 10, fit: 'sideways' } }).errors.filter((e) => e.startsWith('camera.fit')).length, 1);
  const [aperture, focal] = [20.955, 32];
  const dir = [0.18, 0.13, -1];
  const n = Math.hypot(...dir);
  const unit = dir.map((v) => v / n);
  // On the paraxial image plane (sensor.focusPlane "paraxial") the image scale is the efl the sensor width is sized by.
  const rig = normalizeRig({ ...readJSON('lenses/dgauss.50mm.json'), sensor: { ...readJSON('lenses/dgauss.50mm.json').sensor, focusPlane: 'paraxial' } });
  const eflX = Math.abs(paraxialTrace(rig.lens, AUTO_FOCUS_LAMBDA_NM).eflX);
  assert.ok(Math.abs(eflX - focal) > 5, `lens efl ${eflX} differs from the camera's ${focal}`);
  assert.equal(cameraSensorWidth(aperture, rig.lens, focal, 'physical'), aperture / lensSqueeze(rig.lens));
  assert.equal(cameraSensorWidth(aperture, rig.lens, focal, 'physical'), cameraSensorWidth(aperture, rig.lens, 0));
  assert.equal(cameraSensorWidth(aperture, rig.lens, focal, 'camera'), (aperture * eflX) / focal);
  const offset = (fit) => {
    const r = JSON.parse(JSON.stringify(rig));
    r.sensor.width = cameraSensorWidth(aperture, r.lens, focal, fit);
    r.sensor.height = (r.sensor.width * r.sensor.rows) / r.sensor.cols;
    const fp = fieldPosition(unit, normalizeRig(r));
    return (0.5 - fp.sensor[0] / r.sensor.width) - 0.5;
  };
  // Fit: the point lands at the camera's projection, focal * tan over the aperture; Physical: it moves by the ratio of the lens's focal length to the camera's.
  const camera = (focal * (dir[0] / -dir[2])) / aperture;
  assert.ok(Math.abs(offset('camera') - camera) < 1e-6, `${offset('camera')} vs ${camera}`);
  assert.ok(Math.abs(offset('physical') - camera * (eflX / focal)) < 1e-4, `${offset('physical')} vs ${camera * (eflX / focal)}`);
});

// Fit to camera sizes the sensor by the image scale (rig_camera_sensor_width, which the plugins call), so the camera's projection and fieldPosition agree on the plane "best" focuses on and at close focus, where the efl alone does not.
test('rigCameraSensorWidth makes the pinhole of the image scale match the camera at any focus', async () => {
  const { rigCameraSensorWidth, cameraSensorWidth, nominalSqueeze } = await import('../core/sensor.js');
  const { normalizeRig } = await import('../core/rig.js');
  const { fieldPosition } = await import('../core/sources.js');
  const { readJSON } = await import('./fixtures/helpers.js');
  const [cols, rows, aperture, focal] = [1920, 1080, 20.955, 24];
  const dir = [0.31, -0.17, -1];
  const n = Math.hypot(...dir);
  const unit = dir.map((v) => v / n);
  const want = (0.5 + (focal * (dir[0] / -dir[2])) / aperture) * cols;
  for (const focus of [1e9, 600]) {
    const doc = readJSON('lenses/patents/photo/US007715117_Example01P.json');
    const rig = normalizeRig({ ...doc, sensor: { ...doc.sensor, z: 'auto', focusDistanceMm: focus, cols, rows } });
    const width = rigCameraSensorWidth(rig, aperture, focal);
    const fitted = normalizeRig({ ...doc, sensor: { ...doc.sensor, z: rig.sensor.z, focusDistanceMm: focus, cols, rows, width, height: (width * rows) / cols } });
    const col = (0.5 - fieldPosition(unit, fitted).sensor[0] / width) * cols;
    assert.ok(Math.abs(col - want) < 1e-6, `focus ${focus} mm: column ${col} against the camera's ${want}`);
    // The efl alone (cameraSensorWidth) is off by the sensor's distance behind the paraxial image.
    const byEfl = cameraSensorWidth(aperture, rig.lens, focal);
    assert.ok(Math.abs(byEfl - width) > 1e-6 * width, `focus ${focus} mm: the efl gives ${byEfl}, the image scale ${width}`);
    assert.equal(rigCameraSensorWidth({ ...rig, camera: { ...rig.camera, fit: 'physical' } }, aperture, focal), aperture / nominalSqueeze(rig.lens));
    assert.equal(rigCameraSensorWidth(rig, aperture, 0), aperture / nominalSqueeze(rig.lens));
  }
});
