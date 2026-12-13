// Playback cache keys, invalidation, scheduling, and the source cache (host/web/play/).

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { defaultRig, normalizeRig } from '../core/rig.js';
import {
  rigStageKeys, frameStageKeys, missingStages, stageValid, stageProvisional, stageSize, sizeMatches, lensBlurStage, emitterKey, STAGES, QUALITY_DRAFT, QUALITY_FULL,
} from '../host/web/play/keys.js';
import {
  playbackSettings, fpsFromMetadata, rangeFrames, nextFrame, fillOrder, frameBytes, useHalf, evictionOrder, fillCapacity, fillPlan, measuredFps,
  PLAYBACK_DEFAULTS,
} from '../host/web/play/schedule.js';
import { createSourceCache } from '../host/web/play/sourceCache.js';

const rig = () => normalizeRig(defaultRig());
const DGAUSS = JSON.parse(readFileSync(new URL('../lenses/dgauss.50mm.json', import.meta.url), 'utf8'));

const SOURCE = { emitterKey: emitterKey([{ dir: [0, 0, -1], radiance: [10, 10, 10], angularRadius: 0.001 }]), plateId: 'plate#1' };

// The stages whose key differs between two rigs, as a sorted list.
function changed(a, b, source = SOURCE) {
  const ka = frameStageKeys(rigStageKeys(a), source);
  const kb = frameStageKeys(rigStageKeys(b), source);
  return STAGES.filter((n) => ka[n] !== kb[n]).sort();
}

function edit(base, fn) {
  const r = structuredClone(base);
  fn(r);
  return normalizeRig(r);
}

test('post settings change no stage key', () => {
  const a = rig();
  const posts = [
    (r) => { r.render.exposure = 3; },
    (r) => { r.sensor.bloom.gain = 2; r.sensor.bloom.radiusPx = 9; r.sensor.bloom.threshold = 0.5; },
    (r) => { r.sensor.halation.enabled = true; r.sensor.halation.gain = 0.3; },
    (r) => { r.sources.threshold = 4; r.sources.track.enabled = true; },
  ];
  for (const fn of posts) assert.deepEqual(changed(a, edit(a, fn)), [], fn.toString());
});

test('the starburst and glare gains and enabled flags reach the primary layer through the drawn disks, and nothing else', () => {
  // drawnPrimaryGain (core/energy.js) takes their share of the emitter energy out of the disks drawn for emitters.
  const a = rig();
  assert.deepEqual(changed(a, edit(a, (r) => { r.starburst.gain = 4; })), ['primary']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.starburst.enabled = false; })), ['primary']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.glare.gain = 0.2; })), ['primary']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.glare.enabled = false; })), ['primary']);
  // A gain change that leaves the drawn share unchanged changes no key.
  const off = edit(a, (r) => { r.starburst.enabled = false; r.glare.enabled = false; });
  assert.deepEqual(changed(off, edit(off, (r) => { r.starburst.gain = 4; r.glare.gain = 0.2; })), []);
});

test('a coating change invalidates the traced layers only', () => {
  const a = normalizeRig(DGAUSS);
  const b = edit(a, (r) => { for (const s of r.lens.surfaces) if (s.type !== 'stop') s.coating = { type: 'preset', name: 'vintage-amber-double' }; });
  assert.deepEqual(changed(a, b), ['ghosts', 'primary']);
  const c = edit(a, (r) => { r.sensor.reflectance = 0.1; });
  assert.deepEqual(changed(a, c), ['ghosts', 'primary']);
});

test('a lens change invalidates every stage that depends on the lens', () => {
  const a = normalizeRig(DGAUSS);
  const b = edit(a, (r) => { r.lens.surfaces[0].radius *= 1.01; });
  assert.deepEqual(changed(a, b), ['ghosts', 'glare', 'primary', 'starburst']);
  const c = edit(a, (r) => { r.sensor.cols = 960; r.sensor.rows = 640; });
  // The contamination layer draws nothing while every component is off, and the edge scatter layer while no rim or wall has a finish.
  assert.deepEqual(changed(a, c), STAGES.filter((n) => n !== 'contamination' && n !== 'edgeScatter').sort());
});

test('ghost settings invalidate the ghost layer only, primary settings the primary layer only', () => {
  const a = normalizeRig(DGAUSS);
  assert.deepEqual(changed(a, edit(a, (r) => { r.ghosts.overrides = { '1-3': { enabled: false } }; })), ['ghosts']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.ghosts.minEnergy = 1e-3; })), ['ghosts']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.render.ghosts = false; })), ['ghosts']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.render.primarySource = 'emitters'; })), ['primary']);
  // With bloom on the primary layer is drawn whether or not it is shown, so hiding it changes nothing cached.
  const bloomOn = edit(a, (r) => { r.sensor.bloom.enabled = true; });
  assert.deepEqual(changed(bloomOn, edit(bloomOn, (r) => { r.render.primary = false; })), []);
  const bloomOff = edit(a, (r) => { r.sensor.bloom.enabled = false; });
  assert.deepEqual(changed(bloomOff, edit(bloomOff, (r) => { r.render.primary = false; })), ['primary']);
});

test('starburst and glare shape settings invalidate their own layers', () => {
  const a = rig();
  assert.deepEqual(changed(a, edit(a, (r) => { r.starburst.size = 2; })), ['starburst']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.starburst.falloff = 1; })), ['starburst']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.glare.exponent = 2; })), ['glare']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.glare.veil = 0.01; })), ['glare', 'primary']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.glare.fraction = 0.01; })), ['glare', 'primary']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.iris.blades = 5; })), ['ghosts', 'primary', 'starburst']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.render.wavelengths = 7; })), ['ghosts', 'primary', 'starburst']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.ghosts.gridSize = 16; })), ['ghosts', 'primary']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.ghosts.culledGridSize = 0; })), ['ghosts']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.ghosts.edgeDiffraction = false; })), ['ghosts']);
  assert.deepEqual(changed(a, edit(a, (r) => { r.ghosts.cellPixels = 0; })), ['ghosts']);
  // The starburst and glare layers are drawn at the sensor resolution, so the ghost layer scale leaves them alone.
  assert.deepEqual(changed(a, edit(a, (r) => { r.render.ghostScale = 0.5; })), ['ghosts', 'primary']);
  // The pattern layers are drawn at render.patternScale times the sensor resolution.
  assert.deepEqual(changed(a, edit(a, (r) => { r.render.patternScale = 0.5; })), ['glare', 'starburst']);
});

test('lens blur invalidates only the plate layer, which holds the plate in every mode', () => {
  const a = normalizeRig(DGAUSS);
  const plateMode = edit(a, (r) => { r.lensBlur.enabled = true; });
  assert.equal(lensBlurStage(a), null);
  assert.equal(lensBlurStage(plateMode), 'plate');
  assert.deepEqual(changed(a, plateMode), ['plate']);
  const relensedOff = edit(a, (r) => { r.render.primarySource = 'relensed'; });
  const relensed = edit(relensedOff, (r) => { r.lensBlur.enabled = true; });
  assert.equal(lensBlurStage(relensed), 'plate');
  assert.deepEqual(changed(relensedOff, relensed), ['plate']);
  // The relensed plate layer reads the lens, so a lens change invalidates it in relensed mode only.
  assert.ok(changed(relensedOff, edit(relensedOff, (r) => { r.lens.surfaces[0].radius *= 1.01; })).includes('plate'));
  assert.ok(!changed(a, edit(a, (r) => { r.lens.surfaces[0].radius *= 1.01; })).includes('plate'));
  // Emitter disks are never blurred, so in emitters mode the blur goes to the plate layer.
  const emitters = edit(a, (r) => { r.render.primarySource = 'emitters'; r.lensBlur.enabled = true; });
  assert.equal(lensBlurStage(emitters), 'plate');
  for (const fn of [
    (r) => { r.lensBlur.mix = 0.5; },
    (r) => { r.lensBlur.pupilSamples = 32; },
    (r) => { r.lensBlur.fieldSamples = [5, 5]; },
    (r) => { r.lensBlur.maxRadiusPx = 8; },
    (r) => { r.lensBlur.diffraction = false; },
    (r) => { r.lensBlur.edge = 'black'; },
    (r) => { r.iris.fNumber = 8; },
    (r) => { r.sensor.focusDistanceMm = 3000; },
  ]) {
    const plateChanged = changed(plateMode, edit(plateMode, fn));
    assert.ok(plateChanged.includes('plate'), fn.toString());
    const relensedChanged = changed(relensed, edit(relensed, fn));
    assert.ok(relensedChanged.includes('plate'), fn.toString());
  }
  // A blur setting changes nothing cached while the blur is off.
  assert.deepEqual(changed(a, edit(a, (r) => { r.lensBlur.pupilSamples = 32; r.lensBlur.mix = 0.2; })), []);
  // Coatings are not in the atlas, so a coating change leaves the blurred plate layer alone.
  const coated = edit(plateMode, (r) => { for (const s of r.lens.surfaces) if (s.type !== 'stop') s.coating = { type: 'preset', name: 'vintage-amber-double' }; });
  assert.deepEqual(changed(plateMode, coated), ['ghosts', 'primary']);
});

test('sensor response sections are post stages and change no stage key', () => {
  const a = normalizeRig(DGAUSS);
  for (const fn of [
    (r) => { r.sensor.noise.enabled = true; r.sensor.noise.gain = 3; r.sensor.noise.seed = 7; r.sensor.noise.readElectrons = 10; },
    (r) => { r.sensor.grain.enabled = true; r.sensor.grain.radiusUm = [1, 1, 1]; r.sensor.grain.seed = 2; },
    (r) => { r.sensor.olpf.enabled = true; r.sensor.olpf.spacingPx = 2; },
    (r) => { r.sensor.mosaic.enabled = true; r.sensor.mosaic.pattern = 'bggr'; r.sensor.mosaic.demosaic = 'bilinear'; },
    (r) => { r.sensor.highlights.enabled = true; r.sensor.highlights.shoulder = true; },
    (r) => { r.sensor.photosite.electronsPerUnit = 500; r.sensor.photosite.fullWellElectrons = 5000; },
  ]) assert.deepEqual(changed(a, edit(a, fn)), [], fn.toString());
});

test('lens contamination invalidates the layers it is drawn into, sensor dust none', () => {
  const a = normalizeRig(DGAUSS);
  const dusty = edit(a, (r) => { r.contamination.front.dust.enabled = true; });
  // The screen dims the traced layers and enters the starburst texture; the scatter is the contamination layer's, not the glare's.
  assert.deepEqual(changed(a, dusty), ['contamination', 'ghosts', 'primary', 'starburst']);
  assert.deepEqual(changed(dusty, edit(dusty, (r) => { r.contamination.front.dust.level = 700; })), ['contamination', 'ghosts', 'primary', 'starburst']);
  // Its gain scales the cached layer when it is composited.
  assert.deepEqual(changed(dusty, edit(dusty, (r) => { r.contamination.gain = 3; })), []);
  // The glare switch no longer reaches it: the cached glare layer is composited at gain 0, and only the disks' drawn gain changes.
  assert.deepEqual(changed(dusty, edit(dusty, (r) => { r.glare.enabled = false; })), ['primary']);
  // Settings of a component that is off draw nothing.
  assert.deepEqual(changed(a, edit(a, (r) => { r.contamination.front.dust.level = 700; })), []);
  assert.deepEqual(changed(a, edit(a, (r) => { r.sensor.dust.enabled = true; r.sensor.dust.gain = 2; r.sensor.dust.level = 100; })), []);
});

test('capture results mark a stage drawn before its lens blur arrived as provisional', () => {
  const r = rig();
  const keys = frameStageKeys(rigStageKeys(r), SOURCE);
  const want = { keys, quality: QUALITY_FULL, exposure: 0, minEnergy: 1e-5 };
  const result = { provisional: false, cullExposure: 0, plate: true, blurPending: 'plate' };
  const stages = Object.fromEntries(STAGES.map((n) => [n, { key: keys[n], quality: QUALITY_FULL, provisional: stageProvisional(n, result), cullExposure: 0 }]));
  assert.deepEqual([...missingStages(stages, want)], ['plate']);
  assert.equal(stageProvisional('primary', { provisional: false, blurPending: 'primary' }), true);
  assert.equal(stageProvisional('plate', { provisional: true, blurPending: null }), false, 'probe fits do not touch the plate layer');
  assert.equal(stageProvisional('ghosts', { provisional: true, blurPending: 'plate' }), true);
  assert.equal(stageProvisional('starburst', { provisional: true, blurPending: 'primary' }), false);
});

test('the barrel gain invalidates the ghost layer, the edge scatter gain no layer, and a finish the edge scatter layer only', () => {
  // A normalized rig keeps the derived walls as a list, whose keys come out in another order once normalized again, so the base is normalized twice as the edits are.
  const a = edit(normalizeRig({ ...DGAUSS, lens: { ...DGAUSS.lens, barrel: { enabled: true } } }), () => {});
  // The wall paths are drawn into the cached ghosts layer at lens.barrel.gain.
  assert.deepEqual(changed(a, edit(a, (r) => { r.lens.barrel.gain = 2; })), ['ghosts']);
  const finished = edit(a, (r) => { r.lens.edgeFinish = 'anodized'; });
  assert.deepEqual(changed(a, finished), ['edgeScatter']);
  // Its gain scales the cached edgeScatter layer when it is composited.
  assert.deepEqual(changed(finished, edit(finished, (r) => { r.edgeScatter.gain = 3; })), []);
  // The glare no longer holds the scatter.
  assert.deepEqual(changed(finished, edit(finished, (r) => { r.glare.veil = 0.001; })), ['glare', 'primary']);
});

test('frame data: emitters invalidate all but the plate, the plate the plate and traced layers', () => {
  const r = rig();
  const otherEmitters = { ...SOURCE, emitterKey: emitterKey([{ dir: [0.1, 0, -0.99], radiance: [10, 10, 10], angularRadius: 0.001 }]) };
  assert.deepEqual(changed(r, r, SOURCE).length, 0);
  const ka = frameStageKeys(rigStageKeys(r), SOURCE);
  const kb = frameStageKeys(rigStageKeys(r), otherEmitters);
  assert.deepEqual(STAGES.filter((n) => ka[n] !== kb[n]).sort(), ['contamination', 'edgeScatter', 'ghosts', 'glare', 'primary', 'starburst']);
  const kc = frameStageKeys(rigStageKeys(r), { ...SOURCE, plateId: 'plate#2' });
  assert.deepEqual(STAGES.filter((n) => ka[n] !== kc[n]).sort(), ['ghosts', 'plate', 'primary']);
});

test('emitterKey depends on every emitter field', () => {
  const e = [{ dir: [0, 0, -1], radiance: [1, 2, 3], angularRadius: 0.01 }];
  assert.equal(emitterKey(e), emitterKey(structuredClone(e)));
  assert.notEqual(emitterKey(e), emitterKey([{ ...e[0], angularRadius: 0.02 }]));
  assert.notEqual(emitterKey(e), emitterKey([{ ...e[0], carried: true }]));
  assert.notEqual(emitterKey([]), emitterKey(e));
});

test('stage records: quality rank, provisional fits, and the cull exposure', () => {
  const r = rig();
  const keys = frameStageKeys(rigStageKeys(r), SOURCE);
  const want = (quality, exposure = 0, minEnergy = 1e-5) => ({ keys, quality, exposure, minEnergy });
  const record = (name, quality, extra = {}) => ({ key: keys[name], quality, provisional: false, cullExposure: 2, ...extra });
  const full = Object.fromEntries(STAGES.map((n) => [n, record(n, QUALITY_FULL)]));
  assert.equal(missingStages(full, want(QUALITY_FULL)).size, 0);
  assert.equal(missingStages(full, want(QUALITY_DRAFT)).size, 0, 'a full frame serves a draft request');
  const draft = Object.fromEntries(STAGES.map((n) => [n, record(n, QUALITY_DRAFT)]));
  assert.deepEqual([...missingStages(draft, want(QUALITY_FULL))].sort(), ['ghosts', 'primary'], 'only the traced layers depend on quality');
  assert.equal(stageValid('ghosts', record('ghosts', QUALITY_FULL, { provisional: true }), want(QUALITY_DRAFT)), false);
  // Culled at exposure 2 (render.exposure 0 plus 2 stops of headroom): valid up to exposure 2.
  assert.equal(stageValid('ghosts', full.ghosts, want(QUALITY_FULL, 2)), true);
  assert.equal(stageValid('ghosts', full.ghosts, want(QUALITY_FULL, 2.5)), false);
  assert.equal(stageValid('ghosts', full.ghosts, want(QUALITY_FULL, 2.5, 0)), true, 'minEnergy 0 culls nothing');
  assert.equal(stageValid('primary', full.primary, want(QUALITY_FULL, 10)), true);
  assert.deepEqual([...missingStages(null, want(QUALITY_DRAFT))], STAGES);
});

test('stage records drawn at another layer size are missing', () => {
  const r = rig();
  const keys = frameStageKeys(rigStageKeys(r), SOURCE);
  // Full quality at 1920 by 1080 with render.ghostScale 0.25, and a draft with render.patternScale 0.25 at the same resolution.
  const full = { layerSize: [1920, 1080], ghostLayerSize: [480, 270], patternLayerSize: [1920, 1080] };
  const draft = { layerSize: [1920, 1080], ghostLayerSize: [480, 270], patternLayerSize: [480, 270] };
  const want = (quality, sizes) => ({ keys, quality, exposure: 0, minEnergy: 1e-5, sizes });
  const records = (quality, sizes) => Object.fromEntries(STAGES.map((n) => [n, { key: keys[n], quality, provisional: false, cullExposure: 2, size: stageSize(n, sizes) }]));
  const drafted = records(QUALITY_DRAFT, draft);
  assert.deepEqual(drafted.starburst.size, [480, 270], 'a post layer has the pattern layer size');
  assert.deepEqual(drafted.ghosts.size, [480, 270]);
  assert.deepEqual(drafted.plate.size, [1920, 1080]);
  // A post layer captured at draft size is missing for a full request, though its key matches; the traced layers are missing for their quality rank.
  assert.equal(stageValid('starburst', drafted.starburst, want(QUALITY_FULL, full)), false);
  assert.deepEqual([...missingStages(drafted, want(QUALITY_FULL, full))].sort(), ['contamination', 'edgeScatter', 'ghosts', 'glare', 'primary', 'starburst']);
  // It is kept for a request drawn at its size.
  assert.equal(stageValid('starburst', drafted.starburst, want(QUALITY_DRAFT, draft)), true);
  assert.equal(missingStages(drafted, want(QUALITY_DRAFT, draft)).size, 0);
  // A full frame serves a draft request drawn at its sizes, and not one drawn at smaller pattern layers.
  const whole = records(QUALITY_FULL, full);
  assert.equal(missingStages(whole, want(QUALITY_DRAFT, full)).size, 0);
  assert.deepEqual([...missingStages(whole, want(QUALITY_DRAFT, draft))].sort(), ['contamination', 'edgeScatter', 'glare', 'starburst']);
  // A record without a size is missing for a request with sizes; a request whose sizes are not known compares none.
  const { size, ...bare } = whole.starburst;
  assert.equal(stageValid('starburst', bare, want(QUALITY_FULL, full)), false);
  assert.equal(stageValid('starburst', drafted.starburst, want(QUALITY_FULL, null)), true);
  assert.equal(sizeMatches('starburst', drafted.starburst, draft), true);
  assert.equal(sizeMatches('starburst', drafted.starburst, full), false);
});

test('settings validation and frame rates from EXR headers', () => {
  assert.deepEqual(playbackSettings(null), { ...PLAYBACK_DEFAULTS });
  const s = playbackSettings({ fps: -1, fill: 'nope', cacheMB: 512, precision: 'half', prefetch: 2.5, cullHeadroom: 3 });
  assert.equal(s.fps, null);
  assert.equal(s.fill, PLAYBACK_DEFAULTS.fill);
  assert.equal(s.cacheMB, 512);
  assert.equal(s.precision, 'half');
  assert.equal(s.prefetch, PLAYBACK_DEFAULTS.prefetch);
  assert.equal(s.cullHeadroom, 3);
  assert.equal(fpsFromMetadata({ FramesPerSecond: [24000, 1001] }).toFixed(3), '23.976');
  assert.equal(fpsFromMetadata({ 'lensed:framesPerSecond': 25 }), 25);
  assert.equal(fpsFromMetadata({ framesPerSecond: '30/1' }), 30);
  assert.equal(fpsFromMetadata({ compression: 'zip' }), null);
  assert.equal(fpsFromMetadata(null), null);
});

test('transport: range, next frame, and fill order', () => {
  const frames = [1001, 1002, 1003, 1004, 1005, 1006];
  assert.deepEqual(rangeFrames(frames, 1002, 1004), [1002, 1003, 1004]);
  assert.deepEqual(rangeFrames(frames, null, null), frames);
  const r = rangeFrames(frames, 1002, 1004);
  assert.equal(nextFrame(r, 1002, false), 1003);
  assert.equal(nextFrame(r, 1004, false), null);
  assert.equal(nextFrame(r, 1004, true), 1002);
  assert.equal(nextFrame(r, 1006, true), 1002, 'outside the range moves to the in point');
  assert.deepEqual(fillOrder(frames, 1004, true), [1004, 1005, 1006, 1001, 1002, 1003]);
  assert.deepEqual(fillOrder(frames, 1004, false), [1004, 1005, 1006, 1003, 1002, 1001]);
});

test('memory: frame bytes, precision choice, capacity, and eviction order', () => {
  const hd = { cols: 1920, rows: 1080, ghostCols: 480, ghostRows: 270 };
  assert.equal(frameBytes({ ...hd, half: true }), (1920 * 1080 * 6 + 480 * 270) * 8);
  assert.equal(frameBytes({ ...hd, half: false, plate: false }), (1920 * 1080 * 5 + 480 * 270) * 16);
  assert.equal(frameBytes({ ...hd, patternCols: 960, patternRows: 540, half: true }), (1920 * 1080 * 2 + 480 * 270 + 960 * 540 * 4) * 8);
  const f32 = frameBytes({ ...hd, half: false });
  assert.equal(useHalf('auto', 2048 * 2 ** 20, f32, 8), false);
  assert.equal(useHalf('auto', 2048 * 2 ** 20, f32, 48), true);
  assert.equal(useHalf('float', 1, f32, 48), false);
  assert.equal(useHalf('half', 1e15, f32, 1), true);
  assert.equal(fillCapacity(100, 30), 3);
  assert.equal(fillCapacity(10, 30), 1);
  const entries = [
    { frame: 1, bytes: 10, lastUsed: 5 }, { frame: 2, bytes: 10, lastUsed: 1 }, { frame: 3, bytes: 10, lastUsed: 2 },
    { frame: 9, bytes: 10, lastUsed: 9 }, { frame: 8, bytes: 10, lastUsed: 3 },
  ];
  // Fill order 1, 2, 3; frames 8 and 9 are outside it and go first, least recently used first; then the latest in the order.
  assert.deepEqual(evictionOrder(entries, [1, 2, 3], 20), [8, 9, 3]);
  assert.deepEqual(evictionOrder(entries, [1, 2, 3], 20, new Set([3])), [8, 9, 2]);
  assert.deepEqual(evictionOrder(entries, [1, 2, 3], 50), []);
});

test('measured frame rate', () => {
  const times = [];
  for (let i = 0; i < 25; i++) times.push(1000 + (i * 1000) / 24);
  assert.ok(Math.abs(measuredFps(times, times.at(-1)) - 24) < 1e-9);
  assert.equal(measuredFps([5], 5), 0);
});

test('source cache: reads once per signature, prefetches, and keeps within its budget', async () => {
  let sig = 'a';
  const reads = [];
  const released = [];
  const provider = {
    signature: () => sig,
    plateAt: async (f) => ({ name: `p${f}`, frame: f }),
    emittersAt: async (f) => {
      reads.push(f);
      return [{ dir: [0, 0, -1], radiance: [f, f, f], angularRadius: 0.001 }];
    },
    release: (f) => released.push(f),
  };
  const imageOf = async () => ({ width: 2, height: 2, data: new Float32Array(12) });
  const cache = createSourceCache({ provider, imageOf, budgetBytes: 48 * 3 });
  const a = await cache.get(1);
  assert.equal(a.plateId, 'p1#1');
  await cache.get(1);
  assert.deepEqual(reads, [1]);
  cache.prefetch([2, 3, 4, 5], 3);
  await Promise.all([cache.get(2), cache.get(3), cache.get(4)]);
  assert.deepEqual(reads.slice().sort(), [1, 2, 3, 4]);
  assert.ok(cache.usage.bytes <= 48 * 3, 'within budget');
  assert.equal(cache.usage.frames, 3);
  assert.ok(released.includes(1), 'the least recently used frame was released');
  sig = 'b';
  assert.equal(cache.peek(4), null, 'a new signature drops old entries');
  const again = await cache.get(4);
  assert.equal(reads.filter((f) => f === 4).length, 2);
});

// A normalized default rig with an enabled flicker section whose organic amount is `organic`, or the section off.
function flickerRig(organic, enabled = true) {
  const flicker = { enabled, fps: 24, shutterAngle: 180, seed: 3, variation: 1, mains: { amount: 0, lineHz: 60 }, organic: { amount: organic, speedHz: 2 }, twinkle: { amount: 0, speedHz: 10 } };
  return normalizeRig({ ...defaultRig(), flicker });
}

test('the playback cache keys of the emitter stages follow the flicker section while it is on', () => {
  const off = rigStageKeys(normalizeRig(defaultRig()));
  const offChanged = rigStageKeys(flickerRig(0.5, false));
  const on = rigStageKeys(flickerRig(0.5));
  const on2 = rigStageKeys(flickerRig(0.6));
  for (const s of ['primary', 'ghosts', 'starburst', 'glare']) {
    assert.equal(off[s], offChanged[s], `${s}: a disabled section is in no key`);
    assert.notEqual(on[s], on2[s], `${s}: an enabled section is in the key`);
  }
  assert.equal(on.plate, on2.plate);
});

test('fill plan: the first frame the cache lacks, within the budget, walking the fill order', () => {
  const order = [5, 6, 1, 2, 3, 4];
  const entries = new Map([[5, 30], [6, 30], [1, 50]]);
  const plan = (readySet, budgetBytes, perFrame = 30) => fillPlan(order, { ready: (f) => readySet.has(f), bytesOf: (f) => entries.get(f), perFrame, budgetBytes });
  assert.equal(plan(new Set([5]), 1000), 6);
  assert.equal(plan(new Set([5, 6]), 1000), 1);
  // Frame 1 is not ready, so it counts the bytes of a frame at the fill quality.
  assert.equal(plan(new Set([5, 6]), 90), 1);
  assert.equal(plan(new Set([5, 6]), 89), null, 'a frame past the budget is not rendered');
  // A ready frame counts its own bytes.
  assert.equal(plan(new Set([5, 6, 1]), 140), 2);
  assert.equal(plan(new Set([5, 6, 1]), 139), null);
  assert.equal(plan(new Set(order), 1e9), null, 'every frame ready');
  assert.equal(plan(new Set(), 1), 5, 'the playhead is always within the budget');
});

// A fake renderer for the playback controller: layer sizes at full quality and at draft, and a record of every capture and present.
// With unsized true it reports no layer size until applied() resolves, as the engine does before it packs its first scene.
function fakeRenderer({ unsized = false } = {}) {
  const FULL = { layerSize: [1000, 500], ghostLayerSize: [250, 125], patternLayerSize: [1000, 500] };
  const DRAFT = { layerSize: [1000, 500], ghostLayerSize: [250, 125], patternLayerSize: [500, 250] };
  const NONE = { layerSize: [0, 0], ghostLayerSize: [0, 0], patternLayerSize: [0, 0] };
  let packed = !unsized;
  const at = (q) => (!packed ? NONE : q && q.quality !== 'real' ? DRAFT : FULL);
  const r = {
    draft: null,
    captures: [],
    presents: [],
    setRig() {},
    setEmitters() {},
    setPlate() {},
    setViewGains() {},
    setCullHeadroom() {},
    setDraft(q) { r.draft = q; },
    layerSizes: (q) => at(q),
    settled: () => Promise.resolve(),
    applied: () => {
      packed = true;
      return Promise.resolve();
    },
    async capture(slots, missing, frame) {
      r.captures.push({ frame, draft: r.draft, stages: [...missing] });
      await new Promise((done) => setTimeout(done, 2));
      return { provisional: false, cullExposure: 99, plate: false };
    },
    async present(slots, frame) {
      r.presents.push({ frame: frame.number, draft: r.draft });
    },
    get stats() {
      return { ...at(r.draft), float32Blendable: true, layerFormat: 'rgba32float' };
    },
  };
  return r;
}

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

// A paused playback controller over a six frame sequence without a plate, with a fake renderer and device, and a cache budget of 64 MB at half precision.
// A full quality frame takes 20.25 MB (three fit), a draft one 8.25 MB.
// The globals it sets are put back, and the fill turned off, when test t ends.
async function pausedPlayback(t, quietMs = 40, rendererOptions = {}) {
  const names = ['GPUTextureUsage', 'requestAnimationFrame', 'cancelAnimationFrame'];
  const saved = names.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  globalThis.GPUTextureUsage ??= { RENDER_ATTACHMENT: 16, TEXTURE_BINDING: 4 };
  globalThis.requestAnimationFrame ??= (fn) => setTimeout(() => fn(performance.now()), 1);
  globalThis.cancelAnimationFrame ??= (id) => clearTimeout(id);
  const { createPlayback } = await import('../host/web/play/controller.js');
  const emitters = [{ dir: [0, 0, -1], radiance: [10, 10, 10], angularRadius: 0.001 }];
  const app = {
    sequence: { name: 'fake', kind: 'exr', frames: [1, 2, 3, 4, 5, 6] },
    frame: 1,
    plate: null,
    frameProvider: { signature: () => 'sig', fps: () => 24, plateAt: async () => null, emittersAt: async () => emitters, release() {} },
    on() {},
    status() {},
    setFrame(f) { app.frame = f; },
    edit() {},
  };
  const playback = createPlayback(app, { imageOf: async () => null, quietMs });
  const renderer = fakeRenderer(rendererOptions);
  const device = {
    createTexture: ({ size, format }) => {
      if (!(size[0] > 0 && size[1] > 0)) throw new Error(`empty texture ${size}`);
      return { width: size[0], height: size[1], format, destroy() {} };
    },
    queue: { onSubmittedWorkDone: () => Promise.resolve() },
  };
  playback.attach(renderer, device, () => {});
  playback.set({ cacheMB: 64, precision: 'half', fill: 'full' });
  const fillCaptures = () => renderer.captures.filter((c) => c.draft === null).map((c) => c.frame);
  t.after(async () => {
    playback.set({ fill: 'off' });
    await wait(100);
    for (const [name, d] of saved) {
      if (d) Object.defineProperty(globalThis, name, d);
      else delete globalThis[name];
    }
  });
  return { app, playback, renderer, fillCaptures };
}

const DRAFT_VIEW = { quality: 'normal', mode: 'always', gridSize: 8 };

test('the background fill renders the frames the budget holds once each, then stops', async (t) => {
  const { playback, renderer, fillCaptures } = await pausedPlayback(t);
  await playback.draw({ rig: rig(), quality: null, draft: DRAFT_VIEW, gains: {} });
  await wait(400);
  assert.deepEqual(fillCaptures(), [1, 2, 3], 'the drawn frame, then the next two, which fill the budget');
  assert.equal(playback.stats.fillTarget, null);
  assert.equal(playback.fillDone, true, 'the fill is done with three of the six frames, all the budget holds');
  assert.ok(playback.stats.bytes <= playback.stats.budgetBytes);
  const count = renderer.captures.length;
  await wait(200);
  assert.equal(renderer.captures.length, count, 'a full cache renders nothing more');
});

test('the background fill waits while the viewport draws drafts a full frame follows, and for the quiet period after a draw', async (t) => {
  const { playback, renderer, fillCaptures } = await pausedPlayback(t, 150);
  const r = rig();
  await playback.draw({ rig: r, quality: DRAFT_VIEW, interim: true, draft: DRAFT_VIEW, gains: {} });
  for (let i = 0; i < 4; i++) {
    const edited = structuredClone(r);
    edited.starburst.size *= 1.01 + i * 0.01;
    await playback.draw({ rig: edited, quality: DRAFT_VIEW, interim: true, draft: DRAFT_VIEW, gains: {} });
    await wait(60);
  }
  await wait(300);
  assert.deepEqual(fillCaptures(), [], 'no full quality fill while a full frame is still to come');
  assert.ok(renderer.captures.every((c) => c.draft), 'only the viewport drafts were drawn');
  await playback.draw({ rig: null, quality: null, draft: DRAFT_VIEW, gains: {} });
  const drawn = fillCaptures().length;
  await wait(60);
  assert.equal(fillCaptures().length, drawn, 'the fill waits for the quiet period after a draw');
  await wait(500);
  assert.deepEqual(fillCaptures(), [1, 2, 3]);
});

test('a paused draft request of a frame cached at full quality presents it at full quality without a capture', async (t) => {
  const { playback, renderer } = await pausedPlayback(t);
  await playback.draw({ rig: rig(), quality: null, draft: DRAFT_VIEW, gains: {} });
  await wait(400);
  const count = renderer.captures.length;
  const out = await playback.draw({ rig: null, quality: DRAFT_VIEW, draft: DRAFT_VIEW, gains: {} });
  assert.equal(out.captured, false);
  assert.equal(renderer.captures.length, count);
  assert.equal(renderer.presents.at(-1).draft, null, 'presented at the quality its layers were drawn at');
});

test('a capture before the engine has packed its first scene waits for it and lays out the sizes it draws at', async (t) => {
  const { playback, renderer } = await pausedPlayback(t, 40, { unsized: true });
  const out = await playback.draw({ rig: rig(), quality: null, draft: DRAFT_VIEW, gains: {} });
  assert.equal(out.captured, true);
  assert.equal(renderer.captures.length >= 1, true);
});
