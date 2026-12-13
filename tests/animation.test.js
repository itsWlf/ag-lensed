// The animation section of a rig (docs/schema/animation.md) through core/animation.js, on the Zoom-Nikkor of US 4,452,513.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { normalizeRig, validateRig } from '../core/rig.js';
import { paraxialTrace } from '../core/sensor.js';
import { animatedValues, rigAtFrame, inputNames, isAnimated, channelOf, setKey, removeKey, setInput, removeChannel } from '../core/animation.js';

const file = () => JSON.parse(readFileSync(new URL('../lenses/zoom-nikkor-1981.80mm.json', import.meta.url), 'utf8'));

test('a rig without channels is its own rig at every frame', () => {
  const raw = file();
  assert.equal(rigAtFrame(raw, 12), raw);
  assert.deepEqual(animatedValues(raw, 12), []);
  assert.equal(isAnimated(raw), false);
});

test('keys set from the panel move the zoom through normalizeRig', () => {
  const raw = file();
  setKey(raw, 'lens.zoom.position', 25, 1);
  setKey(raw, 'lens.zoom.position', 1, 0);
  setKey(raw, 'lens.zoom.position', 25, 1, 'smooth');
  assert.deepEqual(channelOf(raw, 'lens.zoom.position').keys.map((k) => k.frame), [1, 25]);
  assert.equal(validateRig(raw).ok, true);
  assert.deepEqual(validateRig(raw).warnings, []);
  assert.equal(isAnimated(raw), true);
  const efl = (frame) => Math.abs(paraxialTrace(normalizeRig(rigAtFrame(raw, frame)).lens, 550).efl);
  assert.ok(Math.abs(efl(1) - 80) < 0.2);
  assert.ok(Math.abs(efl(25) - 195.2) < 0.5);
  assert.ok(efl(13) > efl(1) && efl(13) < efl(25));
  assert.deepEqual(animatedValues(raw, 13), [['lens.zoom.position', 0.5]]);
  // The document itself keeps its stored value.
  assert.equal(raw.lens.zoom.position, file().lens.zoom.position);
  removeKey(raw, 'lens.zoom.position', 1);
  removeKey(raw, 'lens.zoom.position', 25);
  assert.equal(rigAtFrame(raw, 13), raw);
  removeChannel(raw, 'lens.zoom.position');
  assert.equal(raw.animation, undefined);
});

test('an input channel follows the host and a disabled channel writes nothing', () => {
  const raw = file();
  setInput(raw, 'sensor.focusDistanceMm', 'focusDistance', 1000);
  setInput(raw, 'iris.fNumber', 'fNumber');
  assert.deepEqual(inputNames(raw), ['focusDistance', 'fNumber']);
  assert.equal(rigAtFrame(raw, 1), raw);
  const at = rigAtFrame(raw, 1, { focusDistance: 2, fNumber: 8 });
  assert.equal(at.sensor.focusDistanceMm, 2000);
  assert.equal(at.iris.fNumber, 8);
  channelOf(raw, 'iris.fNumber').enabled = false;
  assert.deepEqual(animatedValues(raw, 1, { focusDistance: 2, fNumber: 8 }), [['sensor.focusDistanceMm', 2000]]);
});

test('a faulty section is an error of the rig', () => {
  const raw = file();
  raw.animation = { channels: [{ path: 'iris.fNumber', source: 'keys', keys: [{ frame: 2, value: 4 }, { frame: 1, value: 8 }] }] };
  assert.equal(validateRig(raw).ok, false);
  assert.throws(() => normalizeRig(raw), /rise/);
});

test('zoomForFocalLength gives the zoom position of a focal length, the edit helpers write keys or the value', async () => {
  const { zoomForFocalLength, animationMode, setAnimated } = await import('../core/animation.js');
  const raw = file();
  const efl = (p) => {
    const d = structuredClone(raw);
    d.lens.zoom.position = p;
    return Math.abs(paraxialTrace(normalizeRig(d).lens, 550).efl);
  };
  const p = zoomForFocalLength(raw, 0, 135);
  assert.ok(p > 0 && p < 1);
  assert.ok(Math.abs(efl(p) - 135) < 1e-6, `efl ${efl(p)} at ${p}`);
  assert.equal(zoomForFocalLength(raw, 0, 1000), 1);
  const plain = structuredClone(raw);
  delete plain.lens.zoom;
  assert.equal(zoomForFocalLength(plain, 0, 100), null);
  const d = structuredClone(raw);
  assert.equal(animationMode(d, 'iris.fNumber'), 'fixed');
  setAnimated(d, 'iris.fNumber', 5, 8);
  assert.equal(d.iris.fNumber, 8);
  setKey(d, 'iris.fNumber', 1, 4);
  assert.equal(animationMode(d, 'iris.fNumber'), 'keys');
  setAnimated(d, 'iris.fNumber', 5, 11);
  assert.equal(d.iris.fNumber, 8);
  assert.deepEqual(channelOf(d, 'iris.fNumber').keys.map((k) => [k.frame, k.value]), [[1, 4], [5, 11]]);
});

test('a focus distance set on a fixed sensor plane sets sensor.z to auto', async () => {
  const { setAnimated } = await import('../core/animation.js');
  const d = { sensor: { z: 51.46, focusDistanceMm: 1e9 }, iris: { fNumber: 2 } };
  setAnimated(d, 'iris.fNumber', 1, 4);
  assert.equal(d.sensor.z, 51.46);
  setAnimated(d, 'sensor.focusDistanceMm', 1, 1750);
  assert.equal(d.sensor.z, 'auto');
  assert.equal(d.sensor.focusDistanceMm, 1750);
});
