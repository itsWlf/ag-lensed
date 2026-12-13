// Source tracking (core/track.js, docs/TRACKING.md): matching, carrying out of frame, and the field cutoff on the Double Gauss.
// Every setting comes from lenses/dgauss.50mm.json and its sources.track section.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeRig, validateRig, defaultRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { emittersFromLuminance } from '../core/sources.js';
import { fieldContext, rigPaths, createFieldTable, fieldReach } from '../core/cutoff.js';
import { trackEmitters, trackSequence, matchDirections, rotate, angleBetween, applyCutoff, carryFade, BACKWARD_TRACK_OFFSET } from '../core/track.js';
import { readJSON } from './fixtures/helpers.js';

const DEG = Math.PI / 180;
const W = 360;
const H = 240;
const FRAMES = 30;

function dgauss(track) {
  const rig = readJSON('lenses/dgauss.50mm.json');
  rig.sensor.cols = W;
  rig.sensor.rows = H;
  rig.sources.track = { ...defaultRig().sources.track, ...track };
  return rig;
}

// A much wider lens than the Double Gauss, same sensor format, for rig swap tests: its field reach cuts off much farther off axis.
function fisheye(track) {
  const rig = readJSON('lenses/fisheye-nikkor-1970.6mm.json');
  rig.sensor.cols = W;
  rig.sensor.rows = H;
  rig.sources.track = { ...defaultRig().sources.track, ...track };
  return rig;
}

function unitDir(v) {
  const l = Math.hypot(v[0], v[1], v[2]);
  return [v[0] / l, v[1] / l, v[2] / l];
}

// Unit direction toward horizontal and vertical field angles in degrees.
function dirXY(xDeg, yDeg) {
  return unitDir([Math.tan(xDeg * DEG), Math.tan(yDeg * DEG), -1]);
}

// Renders disks of constant radiance at directions through the pinhole model and extracts emitters, as a plate of the sequence.
function plate(rig, efl, blobs) {
  const r = normalizeRig(rig);
  const image = { width: W, height: H, data: new Float32Array(W * H * 3).fill(0.05) };
  for (const { dir, radiusPx, value } of blobs) {
    if (!(dir[2] < 0)) continue;
    const x = (efl * dir[0]) / dir[2];
    const y = (efl * dir[1]) / dir[2];
    const col = (0.5 - x / r.sensor.width) * W;
    const row = (0.5 + y / r.sensor.height) * H;
    for (let py = 0; py < H; py++) {
      for (let px = 0; px < W; px++) {
        if (Math.hypot(px + 0.5 - col, py + 0.5 - row) > radiusPx) continue;
        const p = (py * W + px) * 3;
        image.data[p] += value;
        image.data[p + 1] += value;
        image.data[p + 2] += value;
      }
    }
  }
  return emittersFromLuminance(image, rig);
}

// Runs the tracker over a sequence of frames given as functions of the frame number returning blobs.
function run(rig, blobsAt, frames = FRAMES) {
  const efl = paraxialTrace(normalizeRig(rig).lens, 550).efl;
  const out = [];
  let prev = [];
  for (let f = 0; f < frames; f++) {
    prev = trackEmitters(prev, plate(rig, efl, blobsAt(f)), rig, 1);
    out.push(prev);
  }
  return out;
}

// One blob crossing the plate along a great circle 3 degrees above the axis, at 3.5 degrees per frame, from -12 degrees.
// It leaves through the right edge near frame 9.
const SPEED = 3.5 * DEG;
const SLOPE_Y = Math.tan(3 * DEG);
const PATH_AXIS = unitDir([0, -1, -SLOPE_Y]);
const START = dirXY(-12, 3);
function exitDir(f) {
  return rotate(START, PATH_AXIS.map((v) => v * SPEED * f));
}

test('exit: a source leaving the frame is carried without a gap along its measured velocity', () => {
  // A match radius above the speed lets the second frame match before a velocity is known.
  const rig = dgauss({ enabled: true, matchRadiusDeg: 4 });
  const frames = run(rig, (f) => [{ dir: exitDir(f), radiusPx: 6, value: 50 }]);
  const firstCarried = frames.findIndex((list) => list.some((e) => e.carried));
  assert.ok(firstCarried > 0, 'the source is carried once it leaves the plate');
  const lastSeen = frames[firstCarried - 1][0];
  const v = lastSeen.velocity;
  assert.ok(v, 'the last seen emitter has a measured velocity');
  near(Math.hypot(...v) / DEG, SPEED / DEG, 0.05, 'measured angular speed');
  // Detections touching the plate edge keep the velocity measured before them.
  const firstEdge = frames.findIndex((list) => list[0]?.edge);
  assert.ok(firstEdge > 1 && firstEdge < firstCarried);
  for (let f = firstEdge; f < firstCarried; f++) assert.deepEqual(frames[f][0].velocity, frames[firstEdge - 1][0].velocity);
  // They and the carried emitter keep the radiance and size of the last detection entirely on the plate.
  const whole = frames[firstEdge - 1][0];
  assert.deepEqual(lastSeen.radiance, whole.radiance);
  assert.equal(lastSeen.angularRadius, whole.angularRadius);
  let dropped = -1;
  for (let f = 0; f < FRAMES; f++) {
    const list = frames[f];
    if (list.length === 0) {
      dropped = f;
      break;
    }
    assert.equal(list.length, 1, `one emitter at frame ${f}`);
    assert.equal(list[0].trackId, 0, `frame ${f} keeps track 0`);
    if (f < firstCarried) {
      assert.equal(list[0].carried, false);
      continue;
    }
    const e = list[0];
    const k = f - firstCarried + 1;
    assert.equal(e.carried, true);
    assert.equal(e.carriedFrames, k);
    assert.deepEqual(e.radiance, lastSeen.radiance, 'a carried emitter keeps its radiance');
    assert.equal(e.angularRadius, lastSeen.angularRadius, 'a carried emitter keeps its angular size');
    const expected = rotate(lastSeen.dir, v.map((x) => x * k));
    assert.ok(angleBetween(e.dir, expected) < 1e-9, `frame ${f} continues along the measured velocity`);
    assert.ok(angleBetween(e.dir, exitDir(f)) < 0.5 * DEG, `frame ${f} stays within 0.5 degrees of the true path`);
  }
  for (let f = dropped + 1; f < FRAMES; f++) assert.equal(frames[f].length, 0, `nothing returns at frame ${f}`);
  assert.ok(dropped > firstCarried, 'the source is dropped within the sequence');

  // The drop frame is the first frame at which fieldReach, over every drawn path of the rig, finds nothing on the sensor.
  const r = normalizeRig(rig);
  const ctx = fieldContext(r);
  const { paths, ids } = rigPaths(r);
  const table = createFieldTable(r.lens, paths, ctx);
  const pathIndices = ids.map((_, i) => i).filter((i) => ids[i] === null || r.ghosts.overrides[ids[i]]?.enabled !== false);
  const reach = (dir) => fieldReach(table, dir, { irisRadius: ctx.irisRadius, sensor: ctx.sensor, pathIndices }).onSensor;
  for (let f = firstCarried; f < dropped; f++) assert.ok(reach(frames[f][0].dir), `fieldReach finds light on the sensor at frame ${f}`);
  const next = rotate(lastSeen.dir, v.map((x) => x * (dropped - firstCarried + 1)));
  assert.equal(reach(next), false, 'fieldReach finds nothing on the sensor at the drop frame');
});

test('exit: with tracking disabled the source disappears when it leaves the plate', () => {
  const rig = dgauss({ enabled: false, matchRadiusDeg: 4 });
  const frames = run(rig, (f) => [{ dir: exitDir(f), radiusPx: 6, value: 50 }], 14);
  const gone = frames.findIndex((list) => list.length === 0);
  assert.ok(gone > 0);
  assert.ok(frames.every((list) => list.every((e) => !e.carried)));
  assert.ok(frames[gone - 1][0].velocity, 'matching and velocity run without carrying');
});

test('exit: maxCarryFrames caps the carry and damping slows it', () => {
  const capped = run(dgauss({ enabled: true, matchRadiusDeg: 4, maxCarryFrames: 3 }), (f) => [{ dir: exitDir(f), radiusPx: 6, value: 50 }], 20);
  const carried = capped.filter((list) => list.some((e) => e.carried)).length;
  assert.equal(carried, 3);
  const damping = 0.25;
  const damped = run(dgauss({ enabled: true, matchRadiusDeg: 4, damping }), (f) => [{ dir: exitDir(f), radiusPx: 6, value: 50 }], 16);
  const speeds = damped.map((list) => list[0]).filter((e) => e && e.carried).map((e) => Math.hypot(...e.velocity));
  assert.ok(speeds.length >= 3);
  for (let k = 1; k < speeds.length; k++) near(speeds[k] / speeds[k - 1], 1 - damping, 1e-9, 'damped speed ratio');
});

test('rig change: a track persists across a lens swap, and only the field cutoff re-evaluates', () => {
  // Tracked once with options.cutoff false, as host/web/trackWorker.js always runs the Track button: every carried frame is kept, bounded only by maxCarryFrames.
  const dg = dgauss({ enabled: true, matchRadiusDeg: 4 });
  const fish = fisheye({ enabled: true, matchRadiusDeg: 4 });
  const efl = paraxialTrace(normalizeRig(dg).lens, 550).efl;
  const frames = 60;
  const lists = [];
  let prev = [];
  for (let f = 0; f < frames; f++) {
    prev = trackEmitters(prev, plate(dg, efl, [{ dir: exitDir(f), radiusPx: 6, value: 50 }]), dg, 1, { cutoff: false });
    lists.push(prev);
  }
  // The continuous track never drops within maxCarryFrames: the same track, every frame, whatever lens later decides if it reaches the sensor.
  for (const list of lists) {
    assert.equal(list.length, 1);
    assert.equal(list[0].trackId, 0);
  }

  // applyCutoff (core/track.js) finds where each lens stops reaching the source: the wider fisheye reaches farther off axis than the Double Gauss.
  const dgCut = lists.map((list) => applyCutoff(list, dg));
  const fishCut = lists.map((list) => applyCutoff(list, fish));
  const dgDrop = dgCut.findIndex((list) => list.length === 0);
  const fishDrop = fishCut.findIndex((list) => list.length === 0);
  assert.ok(dgDrop > 0, 'the Double Gauss drops the source within the sequence');
  assert.ok(fishDrop > dgDrop, `the fisheye reaches the sensor longer: Double Gauss drops at ${dgDrop}, fisheye at ${fishDrop}`);

  // Reading the sequence through the Double Gauss, then swapping to the fisheye mid sequence, before the Double Gauss would have dropped it:
  // this is what a rig swap does (host/web/panes/sourcesSequence.js trackedAt), re-applying the cutoff of whichever rig is active when a frame is read, without a new Track run.
  const swapAt = dgDrop - 3;
  assert.ok(swapAt > 0, 'the swap happens before the Double Gauss would have dropped the source');
  const displayed = lists.map((list, f) => applyCutoff(list, f < swapAt ? dg : fish));
  for (let f = 0; f < swapAt; f++) assert.equal(displayed[f].length, 1, `frame ${f} is seen through the Double Gauss, before the swap`);
  // After the swap the fisheye keeps reaching it well past where the Double Gauss would have dropped it.
  for (let f = swapAt; f < fishDrop; f++) {
    assert.equal(displayed[f].length, 1, `frame ${f} is seen through the fisheye after the swap`);
    assert.equal(displayed[f][0].trackId, 0, `frame ${f} is still track 0: no new track was started`);
    assert.equal(displayed[f][0].velocity, lists[f][0].velocity, `frame ${f} kept the velocity the continuous track measured`);
  }
  for (let f = fishDrop; f < frames; f++) assert.equal(displayed[f].length, 0, `frame ${f} is dropped by the fisheye too`);

  // Swapping back to the Double Gauss drops it again at the same frame fieldReach found the first time: the cutoff is re-evaluated, not remembered.
  const backAgain = lists.map((list) => applyCutoff(list, dg));
  assert.equal(backAgain.findIndex((list) => list.length === 0), dgDrop);
});

// Two blobs crossing at 0.5 degrees per frame each, a bright one moving right and a dim one moving left, meeting at frame 12.
function crossing(dyDeg) {
  return (f) => [
    { dir: dirXY(-6 + 0.5 * f, 0), radiusPx: 4, value: 40 },
    { dir: dirXY(6 - 0.5 * f, dyDeg), radiusPx: 4, value: 20 },
  ];
}

function checkIdentities(frames, blobsAt) {
  const ids = [null, null];
  frames.forEach((list, f) => {
    const truth = blobsAt(f).map((b) => b.dir);
    assert.equal(list.length, 2, `two emitters at frame ${f}`);
    // Where the two true directions are closer than the tolerance, either track is nearest to both and identity is not observable.
    if (angleBetween(truth[0], truth[1]) < 0.5 * DEG) return;
    truth.forEach((d, k) => {
      const nearest = list.reduce((best, e) => (angleBetween(e.dir, d) < angleBetween(best.dir, d) ? e : best));
      assert.ok(angleBetween(nearest.dir, d) < 0.25 * DEG, `blob ${k} is tracked at frame ${f}`);
      if (ids[k] === null) ids[k] = nearest.trackId;
      assert.equal(nearest.trackId, ids[k], `blob ${k} keeps its track at frame ${f}`);
    });
  });
  assert.notEqual(ids[0], ids[1]);
}

test('crossing: two sources passing within the match radius keep their identities', () => {
  // Rows 0.6 degrees apart: the blobs do not touch, and nearest neighbor matching from the previous positions would swap them after they pass.
  const rig = dgauss({ enabled: true });
  checkIdentities(run(rig, crossing(0.6), 24), crossing(0.6));
});

test('crossing: two sources that overlap on the plate keep their identities', () => {
  // Same row: for three frames the blobs form one component, and both tracks are carried at their predictions.
  const rig = dgauss({ enabled: true });
  const frames = run(rig, crossing(0), 24);
  checkIdentities(frames, crossing(0));
  assert.ok(frames.some((list) => list.every((e) => e.carried)), 'both tracks are carried while merged');
});

test('re-entry: a source that comes back rejoins its track', () => {
  // Out at 1 degree per frame through the right edge, back after three frames; damping keeps the prediction near the edge.
  const rig = dgauss({ enabled: true, matchRadiusDeg: 3, damping: 0.5 });
  const xAt = (f) => (f <= 23 ? f - 2 : 44 - f);
  const blobs = (f) => [{ dir: dirXY(xAt(f), 0), radiusPx: 6, value: 50 }];
  const frames = run(rig, blobs, 34);
  const carried = frames.map((list) => list.some((e) => e.carried));
  const first = carried.indexOf(true);
  const back = carried.indexOf(false, first);
  assert.ok(first > 0 && back > first, 'carried, then seen again');
  assert.equal(frames[back].length, 1);
  assert.equal(frames[back][0].trackId, 0, 'the returning source continues track 0');
  for (let f = back; f < frames.length; f++) assert.equal(frames[f][0].trackId, 0);
});

test('matchDirections minimizes the total angle rather than matching greedily', () => {
  // Track 0 is nearest to detection 0, but giving it detection 1 lets track 1 match too.
  const p = [dirXY(0, 0), dirXY(0.9, 0)];
  const d = [dirXY(0.5, 0), dirXY(-0.4, 0)];
  assert.deepEqual(Array.from(matchDirections(p, d, 1 * DEG)), [1, 0]);
  // Outside the gate nothing matches.
  assert.deepEqual(Array.from(matchDirections([dirXY(0, 0)], [dirXY(2, 0)], 1 * DEG)), [-1]);
});

test('sources.track defaults and validation', () => {
  const r = normalizeRig(defaultRig());
  assert.deepEqual(r.sources.track, { enabled: false, matchRadiusDeg: 1, maxCarryFrames: 240, fadeStartFrames: 240, damping: 0, cameraMotion: true, motionSearchDeg: 15, backward: true });
  const bad = (track) => {
    const rig = defaultRig();
    rig.sources.track = { ...rig.sources.track, ...track };
    return validateRig(rig).errors.join('; ');
  };
  assert.match(bad({ enabled: 1 }), /sources\.track\.enabled/);
  assert.match(bad({ matchRadiusDeg: 0 }), /sources\.track\.matchRadiusDeg/);
  assert.match(bad({ maxCarryFrames: 1.5 }), /sources\.track\.maxCarryFrames/);
  assert.match(bad({ damping: 2 }), /sources\.track\.damping/);
  assert.throws(() => trackEmitters([], [], defaultRig(), 0), /dt/);
});

function near(actual, expected, tol, label) {
  assert.ok(Math.abs(actual - expected) <= tol, `${label}: expected ${expected} within ${tol}, got ${actual}`);
}

// A point source at a direction, as extraction returns it, away from the plate edge.
function point(xDeg, yDeg) {
  return { dir: dirXY(xDeg, yDeg), radiance: [50, 50, 50], angularRadius: 0.05 * DEG, edge: false, distanceMm: 1e9 };
}

test('camera motion: a pan faster than the match radius keeps every track', () => {
  const step = 3; // degrees per frame, three times the 1 degree match radius
  const lights = [[-6, 2], [0, -3], [5, 4], [8, -1]];
  const run = (cameraMotion) => {
    const rig = dgauss({ enabled: true, cameraMotion });
    let prev = [];
    const ids = [];
    for (let f = 0; f < 4; f++) {
      prev = trackEmitters(prev, lights.map(([x, y]) => point(x - step * f, y)), rig);
      ids.push(prev.filter((e) => !e.carried).map((e) => e.trackId).join(','));
    }
    return ids;
  };
  const withMotion = run(true);
  assert.ok(withMotion.every((ids) => ids === withMotion[0]), withMotion.join(' / '));
  const without = run(false);
  assert.notEqual(without[1], without[0]);
});

test('backward: a source entering the frame is carried back before it was first seen', () => {
  const rig = dgauss({ enabled: true, backward: true });
  const efl = Math.abs(paraxialTrace(normalizeRig(rig).lens, 587.56).efl);
  const halfW = Math.atan(normalizeRig(rig).sensor.width / 2 / efl) / DEG;
  // A light that enters through the left edge moving right 1.5 degrees per frame; a second light stays put so the frames are never empty.
  const frames = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
  const xs = frames.map((f) => -halfW - 6 + 1.5 * f);
  const raws = frames.map((f, k) => [point(0, 5), ...(xs[k] > -halfW + 1 ? [point(xs[k], 0)] : [])]);
  const firstSeen = raws.findIndex((list) => list.length === 2);
  assert.ok(firstSeen > 1, `first seen at ${firstSeen}`);
  const out = trackSequence(frames, raws, rig);
  const back = out[firstSeen - 1].filter((e) => e.carriedBackward);
  assert.equal(back.length, 1);
  const b = back[0];
  assert.ok(b.carried && b.trackId >= BACKWARD_TRACK_OFFSET);
  assert.ok(angleBetween(b.dir, dirXY(xs[firstSeen - 1], 0)) < 0.2 * DEG, 'carried back along its path');
  // Its velocity points forward in time: rotating by it moves the direction toward the frame.
  const ahead = rotate(b.dir, b.velocity);
  assert.ok(ahead[0] / -ahead[2] > b.dir[0] / -b.dir[2]);
  // Without backward tracking nothing appears before the source is seen.
  const fwd = trackSequence(frames, raws, dgauss({ enabled: true, backward: false }));
  assert.equal(fwd[firstSeen - 1].length, 1);
});

test('carryFade: full up to fadeStartFrames, then linear to 0 the frame after maxCarryFrames, and no fade at or past maxCarryFrames', () => {
  const track = { maxCarryFrames: 8, fadeStartFrames: 3 };
  assert.equal(carryFade(1, track), 1);
  assert.equal(carryFade(3, track), 1);
  assert.equal(carryFade(4, track), 5 / 6);
  assert.equal(carryFade(8, track), 1 / 6);
  assert.equal(carryFade(9, track), 0);
  assert.equal(carryFade(100, { maxCarryFrames: 240, fadeStartFrames: 240 }), 1);
  assert.equal(carryFade(100, { maxCarryFrames: 50, fadeStartFrames: 240 }), 1);
  assert.match(validateRig({ ...defaultRig(), sources: { ...defaultRig().sources, track: { ...defaultRig().sources.track, fadeStartFrames: -1 } } }).errors.join('; '), /sources.track.fadeStartFrames/);
});
