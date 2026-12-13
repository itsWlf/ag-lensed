import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  defaultScene, normalizeScene, validateScene, defaultManualEmitter, EMITTER_MODES, SCENE_VERSION,
} from '../core/scene.js';
import { defaultRig, withWrittenBy, RIG_VERSION } from '../core/rig.js';
import { LENSED_VERSION } from '../core/version.js';
import { readJSON } from './fixtures/helpers.js';

test('defaultScene carries the current schema version, kind "scene", and one manual test emitter', () => {
  const s = defaultScene();
  assert.equal(s.lensed, SCENE_VERSION);
  assert.equal(SCENE_VERSION, RIG_VERSION);
  assert.equal(s.kind, 'scene');
  assert.equal(s.inputs, null);
  assert.equal(s.emitters.mode, 'manual');
  assert.equal(s.emitters.manual.length, 1);
  assert.deepEqual(s.emitters.manual[0], defaultManualEmitter());
  assert.equal(s.emitters.track, null);
  assert.equal(s.emitters.plate, false);
  assert.equal(s.emitters.enabled, true);
  assert.equal(s.emitters.manual[0].on, true);
  assert.equal(s.frame, null);
  assert.deepEqual(s.view, { exposure: 0, layers: null });
  assert.deepEqual(validateScene(s), { ok: true, errors: [], warnings: [] });
});

test('normalizeScene normalizes an inline rig and round trips through JSON', () => {
  const n = normalizeScene(defaultScene());
  assert.equal(n.rig.lensed, RIG_VERSION);
  assert.equal(typeof n.rig.sensor.z, 'number');
  assert.deepEqual(JSON.parse(JSON.stringify(n)), n);
});

test('normalizeScene is idempotent and does not mutate its input', () => {
  const raw = defaultScene();
  const copy = structuredClone(raw);
  const once = normalizeScene(raw);
  assert.deepEqual(raw, copy);
  assert.deepEqual(normalizeScene(once), once);
});

test('a scene may point at a rig by path instead of carrying it inline', () => {
  const s = { ...defaultScene(), rig: { path: 'lenses/dgauss.50mm.json' } };
  assert.deepEqual(validateScene(s), { ok: true, errors: [], warnings: [] });
  const n = normalizeScene(s);
  assert.deepEqual(n.rig, { path: 'lenses/dgauss.50mm.json' });
});

test('a rig path with no path string is rejected', () => {
  const s = { ...defaultScene(), rig: { path: '' } };
  const v = validateScene(s);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => /rig\.path/.test(e)));
});

test('an inline rig is checked against core/rig.js, with errors prefixed "rig."', () => {
  const s = defaultScene();
  s.rig.iris.fNumber = 0;
  const v = validateScene(s);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => e === 'rig.iris.fNumber: must be a number > 0'), v.errors.join('; '));
  assert.throws(() => normalizeScene(s), /iris\.fNumber/);
});

test('an older rig embedded in a scene migrates through normalizeScene', () => {
  const old = defaultRig();
  delete old.lensed;
  old.render.primarySource = 'plate';
  const s = { ...defaultScene(), rig: old };
  const n = normalizeScene(s);
  assert.equal(n.rig.lensed, RIG_VERSION);
  assert.equal(n.rig.render.primarySource, 'none');
});

test('inputs: null, a plate, or a sequence, never both', () => {
  assert.deepEqual(validateScene({ ...defaultScene(), inputs: null }), { ok: true, errors: [], warnings: [] });
  const withPlate = { ...defaultScene(), inputs: { plate: { path: '/plates/a.exr', colorspace: 'rec709' } } };
  assert.deepEqual(validateScene(withPlate), { ok: true, errors: [], warnings: [] });
  const withSequence = { ...defaultScene(), inputs: { sequence: { pattern: '/plates/a.%04d.exr', first: 1, last: 10, colorspace: 'acescg' } } };
  assert.deepEqual(validateScene(withSequence), { ok: true, errors: [], warnings: [] });
  const both = { ...defaultScene(), inputs: { plate: withPlate.inputs.plate, sequence: withSequence.inputs.sequence } };
  const v = validateScene(both);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => e.includes('exactly one of plate or sequence')));
});

test('a video is a sequence of its frames, with the color space it is read from', () => {
  const video = { ...defaultScene(), inputs: { sequence: { pattern: '/plates/clip.mov', first: 0, last: 239, inputSpace: 'rec709_bt1886' } } };
  assert.deepEqual(validateScene(video), { ok: true, errors: [], warnings: [] });
  const bad = { ...defaultScene(), inputs: { sequence: { pattern: '/plates/clip.mov', first: 0, last: 239, inputSpace: 7 } } };
  assert.ok(validateScene(bad).errors.some((e) => e.includes('inputs.sequence.inputSpace')));
  const still = { ...defaultScene(), inputs: { plate: { path: '/plates/clip.mov', inputSpace: 7 } } };
  assert.ok(validateScene(still).errors.some((e) => e.includes('inputs.plate.inputSpace')));
});

test('a scene with a plate sequence and a USD stage under each Sources choice round trips, and an unknown sources.mode is an error', () => {
  for (const mode of ['luminance', 'position', 'usd', 'luminance+usd']) {
    const scene = { ...defaultScene(), inputs: { sequence: { pattern: '/plates/night.%04d.exr', first: 1, last: 240 } }, emitters: { ...defaultScene().emitters, mode: 'extracted', plate: true } };
    scene.rig.sources.mode = mode;
    scene.rig.sources.usd = { ...scene.rig.sources.usd, path: '/shots/night.usda', camera: '/Shots/NightCam' };
    assert.deepEqual(validateScene(scene), { ok: true, errors: [], warnings: [] }, mode);
    const back = normalizeScene(JSON.parse(JSON.stringify(normalizeScene(scene))));
    assert.equal(back.rig.sources.mode, mode);
    assert.equal(back.rig.sources.usd.path, '/shots/night.usda');
    assert.equal(back.rig.sources.usd.camera, '/Shots/NightCam');
    assert.deepEqual(back.inputs, scene.inputs);
    assert.equal(back.emitters.plate, true);
  }
  const bad = defaultScene();
  bad.rig.sources.mode = 'plate3d';
  assert.ok(validateScene(bad).errors.some((e) => e.startsWith('rig.sources.mode')));
});

test('a sequence needs a pattern and first <= last', () => {
  const bad = { ...defaultScene(), inputs: { sequence: { pattern: 'a.%04d.exr', first: 10, last: 1 } } };
  const v = validateScene(bad);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => e.includes('inputs.sequence.last')));
});

test('emitters.mode must be one of EMITTER_MODES, and manual emitters are checked field by field', () => {
  assert.deepEqual(EMITTER_MODES, ['manual', 'extracted']);
  const badMode = { ...defaultScene(), emitters: { ...defaultScene().emitters, mode: 'auto' } };
  assert.ok(validateScene(badMode).errors.some((e) => e.includes('emitters.mode')));

  const s = defaultScene();
  s.emitters.manual = [{ on: true, xDeg: 1, yDeg: 1, intensity: 1, sizeDeg: 0.1 }, { on: 'yes', xDeg: 0, yDeg: 0, intensity: 1, sizeDeg: 1 }];
  const v = validateScene(s);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => e === 'emitters.manual[1].on: must be a boolean'), v.errors.join('; '));
});

test('view.exposure must be finite and view.layers is an opaque object or null', () => {
  const s = defaultScene();
  s.view.exposure = NaN;
  assert.ok(validateScene(s).errors.some((e) => e.includes('view.exposure')));
  const ok = { ...defaultScene(), view: { exposure: -2, layers: { rows: { plate: { visible: false, solo: false, gain: 0 } } } } };
  assert.deepEqual(validateScene(ok), { ok: true, errors: [], warnings: [] });
});

test('frame is null or a finite number', () => {
  assert.deepEqual(validateScene({ ...defaultScene(), frame: 42 }), { ok: true, errors: [], warnings: [] });
  assert.ok(validateScene({ ...defaultScene(), frame: 'two' }).errors.some((e) => e.includes('frame')));
});

test('kind must be "scene"', () => {
  const s = { ...defaultScene(), kind: 'rig' };
  assert.ok(validateScene(s).errors.some((e) => e.includes('kind')));
});

test('a schema version newer than this build knows is rejected with a clear message', () => {
  const s = defaultScene();
  s.lensed = SCENE_VERSION + 1;
  const v = validateScene(s);
  assert.equal(v.ok, false);
  assert.ok(v.errors.some((e) => /newer than this build supports/.test(e)));
  assert.throws(() => normalizeScene(s), /newer than this build supports/);
});

test('validateScene and normalizeScene reject a non object', () => {
  assert.deepEqual(validateScene(null), { ok: false, errors: ['scene: must be an object'], warnings: [] });
  assert.throws(() => normalizeScene(42), /scene: must be an object/);
});

test('the double Gauss lens loads as a scene rig by path and normalizes', () => {
  const lens = readJSON('lenses/dgauss.50mm.json');
  assert.equal(typeof lens.lensed, 'number');
  const s = { ...defaultScene(), rig: lens };
  const n = normalizeScene(s);
  assert.equal(n.rig.lensed, RIG_VERSION);
});

test('emitters.plate defaults to false for a scene that leaves it out, and must be a boolean', () => {
  const old = defaultScene();
  delete old.emitters.plate;
  assert.equal(normalizeScene(old).emitters.plate, false);
  const bad = defaultScene();
  bad.emitters.plate = 'yes';
  assert.ok(validateScene(bad).errors.some((e) => e.startsWith('emitters.plate')));
});

test('a scene field this build does not know is a warning, and an inline rig reports its own prefixed with "rig."', () => {
  const s = defaultScene();
  assert.deepEqual(validateScene(s).warnings, []);
  s.meta = { writtenBy: 'lensed-app 9.0.0' };
  s.link = { host: 'nuke', anything: 1 };
  s.view.futureView = 1;
  s.emitters.manual[0].futureEmitter = 1;
  s.futureTop = true;
  s.rig.lensBlur.futureField = 3;
  s.rig.meta = { writtenBy: 'lensed-app 9.0.0' };
  const v = validateScene(s);
  assert.equal(v.ok, true);
  assert.deepEqual(v.warnings, [
    'emitters.manual[0].futureEmitter: unknown field',
    'view.futureView: unknown field',
    'futureTop: unknown field',
    'meta.writtenBy: written by lensed-app 9.0.0',
    'rig.lensBlur.futureField: unknown field',
    'rig.meta.writtenBy: written by lensed-app 9.0.0',
  ]);
  assert.equal(normalizeScene(s).futureTop, true);
  // A rig named by path is not read here, so it has no warnings.
  assert.deepEqual(validateScene({ ...defaultScene(), rig: { path: 'lenses/dgauss.50mm.json' } }).warnings, []);
});

test('withWrittenBy records the writer on a scene and on its inline rig', () => {
  const s = withWrittenBy(defaultScene(), 'lensed-app');
  assert.equal(s.meta.writtenBy, `lensed-app ${LENSED_VERSION}`);
  assert.equal(s.rig.meta.writtenBy, s.meta.writtenBy);
  assert.deepEqual(validateScene(s), { ok: true, errors: [], warnings: [] });
  assert.equal(normalizeScene(s).meta.writtenBy, s.meta.writtenBy);
  const byPath = withWrittenBy({ ...defaultScene(), rig: { path: 'a.json' } }, 'lensed-app');
  assert.deepEqual(byPath.rig, { path: 'a.json' });
});

test('validateScene reports a member that holds undefined as an unknown field when the schema does not name it', () => {
  const scene = defaultScene();
  const base = validateScene(scene);
  const r = validateScene({ ...scene, notAField: undefined });
  assert.deepEqual(r.errors, base.errors);
  assert.deepEqual(r.warnings.filter((w) => !base.warnings.includes(w)), ['notAField: unknown field']);
});

test('the web scene of host/web opens a public library lens with the manual source, the direct image, and the ghosts on', () => {
  const scene = readJSON('host/web/web.lensedscene.json');
  assert.equal(scene.kind, 'scene');
  assert.deepEqual(validateScene(scene).errors, []);
  const n = normalizeScene(scene);
  const path = n.rig.path;
  // The public folders of lenses/; a lens with a template passes only when its template is in one of them too.
  const PUBLIC = /^lenses\/([^/]+|(lookalike|patents\/anamorphic|patents\/photo)\/.+)\.json$/;
  assert.match(path, PUBLIC);
  const rig = readJSON(path);
  const template = rig.meta?.lookalike?.template;
  if (template !== undefined) assert.match(template, PUBLIC);
  const doc = normalizeScene({ ...scene, rig }).rig;
  assert.equal(doc.render.primary, true);
  assert.equal(doc.render.ghosts, true);
  assert.equal(n.emitters.enabled, true);
  assert.equal(n.emitters.manual.length, 1);
  assert.equal(n.emitters.manual[0].on, true);
  assert.notEqual(Math.hypot(n.emitters.manual[0].xDeg, n.emitters.manual[0].yDeg), 0);
});
