// Scene files and lens presets (host/web/io/scenefile.js, docs/SCENE.md): path math, the file table, the lookup of footage from the scene file's folder then by absolute path, the inputs held back for missing files, the lens preset boundary, depthOfField.quality across a save, and a field by field round trip of a scene whose rig has every field it can take set away from its default.
// The sample depth plate of LENSED_DEPTH_SAMPLES is used when present and skipped otherwise.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import {
  isAbsolutePath, dirName, baseName, joinPath, relativePath, getPointer, setPointer, fileRefs, withFileTable, resolveFiles, splitInputs, mergeHeld,
  lensPreset, isLensPreset, applyLensPreset, fileStem, fieldKind, PRESET_SECTIONS,
} from '../host/web/io/scenefile.js';
import { defaultScene, normalizeScene, validateScene } from '../core/scene.js';
import { defaultRig, normalizeRig, validateRig, withWrittenBy, wallsAreBarrels, depthOfFieldRung } from '../core/rig.js';
import { migrateRig } from '../core/migrate.js';
import { enumerateGhosts } from '../core/ghosts.js';

const ROOT = join(import.meta.dirname, '..');

// A rig document as app.js docFromRig makes it: normalized, without the derived vertexZ, lens.irisScale, and barrel walls, with sensor.z "auto" when the input leaves it out or says "auto".
function docFromRig(input) {
  const rig = normalizeRig(input);
  const doc = JSON.parse(JSON.stringify(rig));
  for (const s of doc.lens.surfaces) delete s.vertexZ;
  delete doc.lens.irisScale;
  if (rig.lens.wallsFromBarrel || input?.lens?.wallsFromBarrel) delete doc.lens.walls;
  else if (wallsAreBarrels(doc)) delete doc.lens.walls;
  const z = input?.sensor?.z;
  if (z === undefined || z === 'auto') doc.sensor.z = 'auto';
  return doc;
}

// An exists() for resolveFiles that answers from a set of present paths, recording what it was asked.
function existsIn(present) {
  const asked = [];
  const fn = async (paths) => {
    asked.push(...paths);
    return paths.map((p) => present.has(p));
  };
  fn.asked = asked;
  return fn;
}

test('paths are absolute, split, joined, and made relative as on Windows and POSIX', () => {
  for (const p of ['D:/shots/a.exr', 'D:\\shots\\a.exr', '//server/share/a.exr', '/srv/a.exr']) assert.equal(isAbsolutePath(p), true, p);
  for (const p of ['a.exr', 'shots/a.exr', '../a.exr', 'D:a.exr']) assert.equal(isAbsolutePath(p), false, p);
  assert.equal(dirName('D:/shots/scene.lensedscene.json'), 'D:/shots');
  assert.equal(dirName('D:\\shots\\scene.json'), 'D:\\shots');
  assert.equal(dirName('D:/scene.json'), 'D:/');
  assert.equal(dirName('/scene.json'), '/');
  assert.equal(baseName('D:\\shots\\plate.%04d.exr'), 'plate.%04d.exr');
  assert.equal(joinPath('D:/shots/scenes', '../plates/a.exr'), 'D:/shots/plates/a.exr');
  assert.equal(joinPath('D:\\shots\\scenes', '../plates/a.exr'), 'D:\\shots\\plates\\a.exr');
  assert.equal(joinPath('/srv/me', './a/./b.exr'), '/srv/me/a/b.exr');
  assert.equal(joinPath('D:/x', 'E:/y.exr'), 'E:/y.exr');
  assert.equal(relativePath('D:/shots/scenes', 'D:/shots/plates/a.exr'), '../plates/a.exr');
  assert.equal(relativePath('D:\\Shots\\Scenes', 'd:/shots/scenes/plate.%04d.exr'), 'plate.%04d.exr');
  assert.equal(relativePath('D:/shots', 'E:/plates/a.exr'), null);
  assert.equal(relativePath('/srv/me', '/srv/me'), '.');
  assert.equal(relativePath('/srv/Me', '/srv/me/a.exr'), '../me/a.exr');
  assert.equal(relativePath('shots', 'D:/a.exr'), null);
  // A relative path joined back to its folder is the path it came from.
  for (const [dir, to] of [['D:/a/b/c', 'D:/a/x/y.exr'], ['/srv/shot/scenes', '/srv/plates/p.####.exr'], ['//nas/show/sc', '//nas/show/pl/a.exr']]) {
    assert.equal(joinPath(dir, relativePath(dir, to)), to);
  }
});

test('JSON pointers read and write nested fields', () => {
  const doc = { inputs: { depth: { layers: [{ path: 'a' }, { path: 'b' }] } }, 'a/b': { '~x': 1 } };
  assert.equal(getPointer(doc, '/inputs/depth/layers/1/path'), 'b');
  assert.equal(getPointer(doc, '/a~1b/~0x'), 1);
  assert.equal(getPointer(doc, '/inputs/plate/path'), undefined);
  assert.equal(setPointer(doc, '/inputs/depth/layers/0/path', 'z'), true);
  assert.equal(doc.inputs.depth.layers[0].path, 'z');
  assert.equal(setPointer(doc, '/inputs/plate/path', 'p'), false);
});

// A scene with a plate, two depth layers, and a USD stage, as the app saves it from D:/show/sc010/scenes.
function footageScene() {
  const rig = docFromRig(defaultRig());
  rig.sources.usd.path = 'D:/show/sc010/usd/set.usda';
  return {
    ...defaultScene(),
    rig,
    inputs: {
      plate: { path: 'D:/show/sc010/plates/plate.exr', colorspace: 'acescg' },
      depth: { layers: [{ path: 'D:/show/sc010/plates/fg.%04d.exr' }, { path: 'D:/show/sc010/plates/bg.exr', depthChannel: 'Z' }], depthUnit: 'cm' },
    },
  };
}

test('the file table lists every footage path with its path from the scene folder', () => {
  const scene = footageScene();
  assert.deepEqual(fileRefs(scene).map((r) => r.field), ['/inputs/plate/path', '/inputs/depth/layers/0/path', '/inputs/depth/layers/1/path', '/rig/sources/usd/path']);
  const saved = withFileTable(scene, 'D:/show/sc010/scenes/shot.lensedscene.json');
  assert.deepEqual(saved.files, [
    { field: '/inputs/plate/path', path: 'D:/show/sc010/plates/plate.exr', relative: '../plates/plate.exr' },
    { field: '/inputs/depth/layers/0/path', path: 'D:/show/sc010/plates/fg.%04d.exr', relative: '../plates/fg.%04d.exr' },
    { field: '/inputs/depth/layers/1/path', path: 'D:/show/sc010/plates/bg.exr', relative: '../plates/bg.exr' },
    { field: '/rig/sources/usd/path', path: 'D:/show/sc010/usd/set.usda', relative: '../usd/set.usda' },
  ]);
  assert.equal(scene.files, undefined, 'the scene itself is not changed');
  const elsewhere = withFileTable(scene, 'E:/scenes/shot.lensedscene.json');
  assert.ok(elsewhere.files.every((f) => f.relative === null), 'another drive has no relative path');
  assert.ok(withFileTable(scene, null).files.every((f) => f.relative === null), 'a download has no folder');
  assert.equal(withFileTable(defaultScene(), 'D:/a.lensedscene.json').files, undefined, 'a scene without footage has no table');
  assert.deepEqual(validateScene(saved).errors, []);
  assert.deepEqual(validateScene(saved).warnings, []);
});

test('an opened scene finds footage beside it first, then by absolute path, and lists what is missing', async () => {
  const saved = withFileTable(footageScene(), 'D:/show/sc010/scenes/shot.lensedscene.json');
  // The show folder moved to another drive: the relative paths find the plate and the stage there.
  const moved = existsIn(new Set(['F:/archive/sc010/plates/plate.exr', 'F:/archive/sc010/usd/set.usda', 'D:/show/sc010/plates/bg.exr']));
  const r = await resolveFiles(saved, 'F:/archive/sc010/scenes/shot.lensedscene.json', moved);
  assert.equal(r.scene.inputs.plate.path, 'F:/archive/sc010/plates/plate.exr');
  assert.equal(r.scene.rig.sources.usd.path, 'F:/archive/sc010/usd/set.usda');
  assert.equal(r.scene.inputs.depth.layers[1].path, 'D:/show/sc010/plates/bg.exr', 'the absolute path is the second place looked in');
  assert.equal(r.scene.files, undefined);
  assert.deepEqual(r.found.map((f) => [f.field, f.from]), [['/inputs/plate/path', 'relative'], ['/inputs/depth/layers/1/path', 'absolute'], ['/rig/sources/usd/path', 'relative']]);
  assert.deepEqual(r.missing, [{ field: '/inputs/depth/layers/0/path', kind: 'depth layer', path: 'D:/show/sc010/plates/fg.%04d.exr', relative: '../plates/fg.%04d.exr', name: 'fg.%04d.exr' }]);
  assert.equal(r.scene.inputs.depth.layers[0].path, 'D:/show/sc010/plates/fg.%04d.exr', 'a missing path stays as saved');
  assert.equal(moved.asked[0], 'F:/archive/sc010/plates/plate.exr', 'the relative path is asked first');
  // Opened where it was saved, every file is found by its relative path, which is the same file.
  const home = await resolveFiles(saved, 'D:/show/sc010/scenes/shot.lensedscene.json', existsIn(new Set(fileRefs(saved).map((f) => f.path))));
  assert.equal(home.missing.length, 0);
  // Without a scene path (a browser) only the absolute paths are looked up.
  const browser = existsIn(new Set());
  const b = await resolveFiles(saved, null, browser);
  assert.deepEqual(browser.asked, fileRefs(saved).map((f) => f.path));
  assert.equal(b.missing.length, 4);
  assert.deepEqual(b.missing.map((m) => m.kind), ['plate', 'depth layer', 'depth layer', 'USD stage']);
});

test('a scene written before the file table is looked up by its own paths', async () => {
  const old = footageScene();
  old.inputs.plate.path = 'plates/plate.exr';
  const exists = existsIn(new Set(['D:/scenes/plates/plate.exr']));
  const r = await resolveFiles(old, 'D:/scenes/old.lensedscene.json', exists);
  assert.equal(r.scene.inputs.plate.path, 'D:/scenes/plates/plate.exr', 'a relative path is looked up from the scene folder');
  assert.equal(r.missing.length, 3);
  assert.equal(fieldKind('/inputs/sequence/pattern'), 'sequence');
});

test('inputs with missing files are held back whole and written back by a save', () => {
  const inputs = footageScene().inputs;
  const plateGone = splitInputs(inputs, [{ field: '/inputs/plate/path' }]);
  assert.deepEqual(plateGone.open, { depth: inputs.depth });
  assert.deepEqual(plateGone.held, { plate: inputs.plate });
  const layerGone = splitInputs(inputs, [{ field: '/inputs/depth/layers/1/path' }]);
  assert.deepEqual(layerGone, { open: { plate: inputs.plate }, held: { depth: inputs.depth } });
  assert.deepEqual(splitInputs(inputs, []), { open: inputs, held: null });
  assert.deepEqual(splitInputs(null, []), { open: null, held: null });
  // The session has only the depth layers: the save writes the held plate with them.
  assert.deepEqual(mergeHeld({ depth: inputs.depth }, plateGone.held), inputs);
  // A plate opened in the session replaces the held one.
  assert.deepEqual(mergeHeld({ plate: { path: 'new.exr' } }, plateGone.held), { plate: { path: 'new.exr' } });
  assert.deepEqual(mergeHeld(null, layerGone.held), { depth: inputs.depth });
  assert.equal(mergeHeld(null, null), null);
});

// A public lookalike of the library; any rig file of the library that the public set keeps serves.
function lookalike() {
  return JSON.parse(readFileSync(join(ROOT, 'lenses/lookalike/arri-signature/arri-signature.47mm.json'), 'utf8'));
}

test('a lens preset holds the lens sections and its ghost edits, and putting it in keeps everything else', () => {
  const doc = docFromRig(lookalike());
  doc.meta.file = 'lenses/lookalike/arri-signature/arri-signature.47mm.json';
  doc.iris.fNumber = 2.8;
  doc.lens.surfaces[1].semiDiameter *= 0.98;
  doc.starburst.gain = 3;
  const ghost = enumerateGhosts(normalizeRig(doc).lens, 2)[0].id;
  doc.ghosts.overrides = { [ghost]: { enabled: false, gain: 0.5, tint: [1, 0.5, 0.25] } };
  const preset = lensPreset(doc);
  assert.equal(isLensPreset(preset), true);
  assert.equal(isLensPreset(lookalike()), false, 'a library rig with a sensor is not a preset');
  assert.deepEqual(Object.keys(preset).sort(), ['ghosts', 'lensed', 'meta', 'name', ...PRESET_SECTIONS.filter((k) => doc[k] !== undefined)].sort());
  assert.deepEqual(preset.ghosts, { overrides: doc.ghosts.overrides });
  for (const key of ['sensor', 'camera', 'sources', 'depthOfField', 'flicker', 'render', 'animation']) assert.equal(preset[key], undefined, key);
  // The preset is a rig file: it normalizes on its own.
  assert.doesNotThrow(() => normalizeRig(preset));
  assert.deepEqual(validateRig(migrateRig(JSON.parse(JSON.stringify(preset)))).errors, []);

  // A scene with its own sensor, sources, and depth of field takes the lens.
  const scene = docFromRig(defaultRig());
  scene.sensor.width = 24.89;
  scene.sensor.focusDistanceMm = 2500;
  scene.sources.threshold = 7;
  scene.depthOfField.enabled = true;
  scene.render.exposure = 1.5;
  scene.ghosts.gridSize = 48;
  const put = docFromRig(applyLensPreset(scene, JSON.parse(JSON.stringify(preset)), 'D:/presets/sig18.lens.json'));
  for (const key of PRESET_SECTIONS) assert.deepEqual(put[key], docFromRig(doc)[key], key);
  assert.deepEqual(put.ghosts.overrides, doc.ghosts.overrides);
  assert.equal(put.ghosts.gridSize, 48);
  assert.equal(put.sensor.width, 24.89);
  assert.equal(put.sensor.focusDistanceMm, 2500);
  assert.equal(put.sources.threshold, 7);
  assert.equal(put.depthOfField.enabled, true);
  assert.equal(put.render.exposure, 1.5);
  assert.equal(put.name, doc.name);
  assert.equal(put.meta.file, 'D:/presets/sig18.lens.json');
  assert.equal(fileStem('ARRI Signature 18mm / T1.8'), 'ARRI_Signature_18mm_T1.8');
  assert.equal(fileStem('', 'lens'), 'lens');
});

// Every leaf of `value` with its path, numbers and booleans only.
function leaves(value, path = []) {
  if (Array.isArray(value)) return value.flatMap((v, i) => leaves(v, [...path, i]));
  if (value && typeof value === 'object') return Object.entries(value).flatMap(([k, v]) => leaves(v, [...path, k]));
  return typeof value === 'number' || typeof value === 'boolean' ? [path] : [];
}

function setAt(doc, path, v) {
  let at = doc;
  for (const k of path.slice(0, -1)) at = at[k];
  at[path.at(-1)] = v;
}

function getAt(doc, path) {
  return path.reduce((at, k) => at[k], doc);
}

// The library lookalike with every number and switch outside the lens prescription moved off its value, where the rig still validates with the change.
function everyFieldMoved() {
  const doc = docFromRig(lookalike());
  let moved = 0;
  for (const path of leaves(doc)) {
    if (path[0] === 'lens' || path[0] === 'lensed') continue;
    const was = getAt(doc, path);
    const next = typeof was === 'boolean' ? !was : Number.isInteger(was) ? was + 1 : was * 1.01 + 0.001;
    setAt(doc, path, next);
    let ok = false;
    try {
      ok = validateRig(migrateRig(JSON.parse(JSON.stringify(doc)))).errors.length === 0;
    } catch {
      ok = false;
    }
    if (ok) moved++;
    else setAt(doc, path, was);
  }
  return { doc: docFromRig(doc), moved };
}

test('a scene file round trips field by field: rig, inputs, emitters, frame, view, and output', async (t) => {
  const { doc, moved } = everyFieldMoved();
  assert.ok(moved > 200, `${moved} fields moved`);
  doc.sensor.z = 'auto';
  doc.meta.file = 'lenses/lookalike/arri-signature/arri-signature.47mm.json';
  const ghost = enumerateGhosts(normalizeRig(doc).lens, 2)[1].id;
  doc.ghosts.overrides = { [ghost]: { enabled: true, gain: 2, tint: [0.5, 1, 1] } };
  doc.sources.usd.lights = { '/World/key': { enabled: false, gain: 3 } };
  doc.animation = { channels: [{ path: 'sensor.focusDistanceMm', enabled: true, source: 'keys', keys: [{ frame: 1001, value: 1500 }, { frame: 1040, value: 4000, interpolation: 'smooth' }] }] };
  const session = docFromRig(doc);
  assert.equal(session.sensor.z, 'auto');

  const samples = process.env.LENSED_DEPTH_SAMPLES;
  const sample = samples ? join(samples, 'attic_shot01_depth.exr').replace(/\\/g, '/') : '';
  const plate = existsSync(sample) ? sample : 'D:/show/attic/attic_shot01_depth.exr';
  if (!existsSync(plate)) t.diagnostic('LENSED_DEPTH_SAMPLES names no folder with attic_shot01_depth.exr; the round trip uses a path that is not read');
  const scenePath = `${dirName(plate)}/attic.lensedscene.json`;

  // What app.js sceneDocument({file: true}) builds from the session.
  const built = normalizeScene({
    ...defaultScene(),
    name: session.name,
    rig: JSON.parse(JSON.stringify(session)),
    inputs: {
      plate: { path: plate, colorspace: 'acescg', engine: 'generic', color: ['R', 'G', 'B'], cameraToWorld: '1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1' },
      depth: { layers: [{ path: plate, depthChannel: 'Z' }, { path: plate, depth: 4.5 }], depthUnit: 'ft', depthInverse: true, first: 1, last: 1 },
    },
    emitters: { mode: 'extracted', manual: [{ on: false, xDeg: -3.5, yDeg: 2.25, intensity: 900, sizeDeg: 0.4, spectrum: 'sodium' }, { on: true, xDeg: 1, yDeg: 1, intensity: 5, sizeDeg: 0.2 }], track: null, plate: false, enabled: true },
    frame: 1017,
    view: { exposure: session.render.exposure, layers: { rows: { ghosts: { visible: false, solo: false, gain: -1 } } }, display: 'clip', desqueeze: false },
    output: { outputDir: 'D:/renders/attic', pattern: '{rig}.%04d.exr', fileType: 'exr-float', png: true, frameMode: 'sequence', first: 1001, last: 1040, layers: { beauty: true, perGhost: [ghost] }, stmaps: { mono: true, chromatic: false }, ghostScaleOverride: 0.5 },
  });
  built.rig = JSON.parse(JSON.stringify(session));
  const text = JSON.stringify(withWrittenBy(withFileTable(built, scenePath), 'lensed-app'), null, 2) + '\n';
  const parsed = JSON.parse(text);
  assert.deepEqual(validateScene(parsed).errors, []);
  assert.deepEqual(validateScene(parsed).warnings, [], 'a saved scene opens without warnings');
  assert.ok(parsed.files.every((f) => f.relative === 'attic_shot01_depth.exr'), JSON.stringify(parsed.files));

  // What app.js openSceneFile does with it.
  const present = new Set([plate]);
  const r = await resolveFiles(parsed, scenePath, existsIn(present));
  assert.deepEqual(r.missing, []);
  const opened = normalizeScene(r.scene);
  const reopened = docFromRig(r.scene.rig);
  const strip = (d) => {
    const c = JSON.parse(JSON.stringify(d));
    if (c.meta) delete c.meta.writtenBy;
    return c;
  };
  // The rig document compares equal field by field, "auto" values included.
  for (const key of Object.keys(session)) assert.deepEqual(strip(reopened)[key], strip(session)[key], `rig.${key}`);
  assert.deepEqual(Object.keys(reopened).sort(), Object.keys(session).sort());
  assert.deepEqual(normalizeRig(strip(reopened)), normalizeRig(strip(session)), 'the normalized rigs the renderer gets are equal');
  // Every other section of the scene compares equal.
  for (const key of ['name', 'inputs', 'emitters', 'frame', 'view', 'output']) assert.deepEqual(opened[key], built[key], key);
});

// A scene file holding `rig`, saved as app.js saveSceneFile writes it and opened as openSceneFile and loadSceneDoc read it; resolves to the reopened rig document.
async function savedAndOpened(rig) {
  const scenePath = 'D:/show/attic/attic.lensedscene.json';
  const built = normalizeScene({ ...defaultScene(), name: 'attic', rig: JSON.parse(JSON.stringify(rig)) });
  built.rig = JSON.parse(JSON.stringify(rig));
  const parsed = JSON.parse(JSON.stringify(withWrittenBy(withFileTable(built, scenePath), 'lensed-app'), null, 2) + '\n');
  assert.deepEqual(validateScene(parsed).errors, []);
  const r = await resolveFiles(parsed, scenePath, existsIn(new Set()));
  normalizeScene(r.scene);
  return docFromRig(r.scene.rig);
}

test('depthOfField.quality is saved and reopened: a rung, custom with hand set fields, and a section written before quality', async () => {
  // A rung: the fields it sets come back with it.
  const low = docFromRig(lookalike());
  low.depthOfField = { ...low.depthOfField, enabled: true, quality: 'low' };
  const lowBack = await savedAndOpened(docFromRig(low));
  assert.equal(lowBack.depthOfField.quality, 'low');
  assert.deepEqual(lowBack.depthOfField, docFromRig(low).depthOfField);

  // Custom: every sample field set by hand comes back exactly.
  const custom = docFromRig(lookalike());
  custom.depthOfField = { ...custom.depthOfField, enabled: true, quality: 'custom', mode: 'full', bandPx: 3, nodePx: 320, pupilSamples: 72, maxConvRadiusPx: 40, exactThreshold: 2.5, plateOverscan: 0.1, extendEdges: false, plateFocalMm: 35, fill: true };
  const customDoc = docFromRig(custom);
  assert.equal(customDoc.depthOfField.quality, 'custom');
  assert.deepEqual(customDoc.depthOfField, custom.depthOfField, 'the normalized rig keeps the hand set fields');
  const customBack = await savedAndOpened(customDoc);
  assert.deepEqual(customBack.depthOfField, custom.depthOfField);
  assert.deepEqual(normalizeRig(customBack).depthOfField, normalizeRig(customDoc).depthOfField);

  // A scene saved before depthOfField.quality: its section names no quality and opens as custom with its own values, the rung high for the fields it leaves out.
  const old = docFromRig(lookalike());
  old.depthOfField = { enabled: true, mode: 'draft', bandPx: 2, nodePx: 256, pupilSamples: 96, maxConvRadiusPx: 48, gatherSamples: 64, exactThreshold: 4 };
  const oldBack = await savedAndOpened(old);
  assert.equal(oldBack.depthOfField.quality, 'custom');
  for (const [k, v] of Object.entries(old.depthOfField)) assert.equal(oldBack.depthOfField[k], v, `depthOfField.${k}`);
  const partial = docFromRig(lookalike());
  partial.depthOfField = { enabled: true, nodePx: 256 };
  const partialBack = await savedAndOpened(partial);
  assert.equal(partialBack.depthOfField.quality, 'custom');
  assert.equal(partialBack.depthOfField.nodePx, 256);
  for (const [k, v] of Object.entries(depthOfFieldRung('high'))) if (k !== 'nodePx') assert.equal(partialBack.depthOfField[k], v, `depthOfField.${k} from the rung high`);
  // Saved again, the reopened scene keeps custom and the same fields.
  assert.deepEqual((await savedAndOpened(oldBack)).depthOfField, oldBack.depthOfField);
});

test('a lens preset file round trips through JSON and a migration', () => {
  const doc = docFromRig(lookalike());
  doc.iris.blades = 11;
  doc.glare.gain = 0.123;
  const text = JSON.stringify(withWrittenBy(lensPreset(doc), 'lensed-app'), null, 2);
  const back = migrateRig(JSON.parse(text));
  const put = docFromRig(applyLensPreset(docFromRig(defaultRig()), back, 'x.lens.json'));
  assert.equal(put.iris.blades, 11);
  assert.equal(put.glare.gain, 0.123);
  assert.deepEqual(put.lens, docFromRig(doc).lens);
});
