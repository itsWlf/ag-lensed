// Effect switches of the app (core/switches.js, host/web/switches.js): what switching a row writes, the first look of a new scene, and the switches a lens load keeps.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { defaultRig, normalizeRig, validateRig } from '../core/rig.js';
import { defaultScene } from '../core/scene.js';
import { ROW_SWITCHES, ROW_ON, FIRST_LOOK, EDGE_SCATTER_FINISH, CONTAMINATION_PATHS, rowOn, switchRow } from '../core/switches.js';
import { panelRows } from '../host/web/gpu/artifacts/registry.js';
import { SECTION_SWITCHES, switchOn, switchesOff, keepSwitches, firstLook, rowSwitch } from '../host/web/switches.js';

const LENS = 'lenses/dgauss.50mm.json';

function lensFile(path = LENS) {
  return JSON.parse(readFileSync(new URL(`../${path}`, import.meta.url), 'utf8'));
}

function getPath(obj, path) {
  return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), obj);
}

// A rig document as host/web/app.js docFromRig makes it.
function docOf(input) {
  const d = JSON.parse(JSON.stringify(normalizeRig(input)));
  for (const s of d.lens.surfaces) delete s.vertexZ;
  return d;
}

// The start rig of host/web/app.js startDoc: the default rig with its own switches and the first look's rows on.
function startRig() {
  return firstLook(docOf(defaultRig()));
}

// The rows of the start rig that are on, sorted.
function rowsOn(rig) {
  return Object.keys(ROW_SWITCHES).filter((k) => rowOn(rig, k)).sort();
}

test('every Mix row but the plate has the switches of core/switches.js, and every row switch is a section switch', () => {
  for (const def of panelRows()) {
    if (def.kind === 'plate') {
      assert.deepEqual(def.switches, []);
      continue;
    }
    assert.ok(ROW_SWITCHES[def.key], def.key);
    assert.deepEqual(def.switches, ROW_SWITCHES[def.key], def.key);
  }
  for (const p of Object.values(ROW_SWITCHES).flat()) assert.ok(SECTION_SWITCHES.includes(p), p);
  // Every row of core/switches.js has a Mix row but the hood, which is a rig panel switch only.
  assert.deepEqual(Object.keys(ROW_SWITCHES).filter((k) => !panelRows().some((d) => d.key === k)), ['hood']);
});

test('the rig panel section headers and the primary and hood checkboxes switch rows of core/switches.js', () => {
  const panel = readFileSync(new URL('../host/web/panes/rigPanel.js', import.meta.url), 'utf8');
  const lists = [...panel.matchAll(/sectionSwitch\(\[([^\]]*)\]\)/g)].map((m) => [...m[1].matchAll(/'([^']+)'/g)].map((x) => x[1]));
  assert.ok(lists.length >= 10, `${lists.length} section switches found in rigPanel.js`);
  for (const k of lists.flat()) assert.ok(ROW_SWITCHES[k], k);
  for (const k of ['primary', 'hood']) assert.match(panel, new RegExp(`rowCheck\\('${k}'`));
  assert.doesNotMatch(panel, /bool\('(render\.primary|lens\.hood\.enabled)'/);
});

test('the start rig has the default rig\'s own effects and the sensor response on, and validates', () => {
  const doc = startRig();
  assert.deepEqual(validateRig(doc).errors, []);
  const rig = normalizeRig(doc);
  const own = normalizeRig(defaultRig());
  const expected = [...new Set([...rowsOn(own), ...FIRST_LOOK.rowsOn])].sort();
  assert.deepEqual(rowsOn(rig), expected);
  assert.deepEqual(rowsOn(rig), ['bloom', 'ghosts', 'glare', 'primary', 'sensorResponse', 'starburst']);
  for (const p of ROW_SWITCHES.sensorResponse) assert.equal(getPath(rig, p), true, p);
  assert.equal(rig.sensor.noise.enabled, false);
  assert.equal(rig.sensor.grain.enabled, false);
  assert.equal(rig.depthOfField.enabled, false);
  assert.equal(rig.depthOfField.quality, 'medium');
  assert.equal((rig.lens.walls || []).length, 0);
});

test('host/web/app.js starts and News with the start lens or the default rig, the first look, and the scene schema\'s sources', () => {
  const app = readFileSync(new URL('../host/web/app.js', import.meta.url), 'utf8');
  assert.match(app, /function startDoc\(rig = null\) \{/);
  assert.match(app, /return firstLook\(docFromRig\(rig\)\);/);
  assert.match(app, /return firstLook\(docFromRig\(defaultRig\(\)\)\);\n\}/);
  assert.match(app, /const path = `lenses\/\$\{FIRST_LOOK\.lens\}`;/);
  assert.match(app, /app\.replaceDoc\(startDoc\(await readStartLens\(\)\), 'New scene'\);/);
  assert.match(app, /json\.kind !== 'scene'\) \{\n    await openStartLens\(\);/);
  assert.doesNotMatch(app, /sourcesOff|switchesOff/);
  assert.match(app, /s\.emitters = structuredClone\(defaultScene\(\)\.emitters\)/);
  assert.match(app, /app\.scene = initScene\(\);/);
});

test('the start lens is a public library lens; it starts with its own effects and the sensor response on, and validates', () => {
  assert.equal(FIRST_LOOK.lens, 'patents/photo/US004364644_Example01P.json');
  const file = lensFile(`lenses/${FIRST_LOOK.lens}`);
  assert.equal(file.name, 'Canon FD50mm f/1.2L');
  const doc = firstLook(docOf(file));
  assert.deepEqual(validateRig(doc).errors, []);
  const rig = normalizeRig(doc);
  const expected = [...new Set([...rowsOn(normalizeRig(file)), ...FIRST_LOOK.rowsOn])].sort();
  assert.deepEqual(rowsOn(rig), expected);
  assert.deepEqual(rowsOn(rig), ['bloom', 'ghosts', 'glare', 'primary', 'sensorResponse', 'starburst']);
  assert.equal(rig.depthOfField.enabled, false);
});

test('the start scene has the Sources switch and the manual source on and the plate sources off', () => {
  const scene = defaultScene();
  assert.equal(scene.emitters.enabled, FIRST_LOOK.sources.enabled);
  assert.equal(scene.emitters.plate, FIRST_LOOK.sources.plate);
  assert.equal(scene.emitters.manual.length, 1);
  assert.equal(scene.emitters.manual[0].on, FIRST_LOOK.sources.manual);
  assert.deepEqual(FIRST_LOOK.sources, { enabled: true, plate: false, manual: true });
  assert.deepEqual(scene.emitters.manual[0], { on: true, xDeg: 4.5, yDeg: 2.5, intensity: 200000, sizeDeg: 0.1 });
});

test('a lens loaded over the start rig keeps its switches, and its lens fields come from the file', () => {
  const file = lensFile();
  const start = startRig();
  const doc = keepSwitches(normalizeRig(file), start);
  const rig = normalizeRig(doc);
  for (const p of SECTION_SWITCHES) assert.equal(switchOn(rig, p), switchOn(normalizeRig(start), p), p);
  assert.deepEqual(rig.lens.surfaces, normalizeRig(file).lens.surfaces);
  assert.deepEqual(rig.iris, normalizeRig(file).iris);
  assert.equal(rig.starburst.gain, file.starburst.gain);
});

test('a lens loaded over a rig with switches off keeps them off', () => {
  const off = switchesOff(normalizeRig(defaultRig()));
  const rig = normalizeRig(keepSwitches(normalizeRig(lensFile()), off));
  for (const p of SECTION_SWITCHES) assert.equal(switchOn(rig, p), false, p);
});

test('a lens loaded over a rig with switches on keeps those switches', () => {
  const from = switchesOff(normalizeRig(defaultRig()));
  const on = ['render.ghosts', 'glare.enabled', 'sensor.grain.enabled', 'contamination.enabled', 'contamination.front.dust.enabled'];
  for (const p of on) {
    const keys = p.split('.');
    keys.slice(0, -1).reduce((o, k) => o[k], from)[keys.at(-1)] = true;
  }
  from.lens.barrel = { enabled: true, clearanceMm: 0.5 };
  const doc = keepSwitches(normalizeRig(lensFile()), from);
  for (const p of SECTION_SWITCHES) assert.equal(switchOn(doc, p), on.includes(p) || p === 'lens.barrel.enabled', p);
  assert.equal(doc.lens.barrel.clearanceMm, 0.5, 'the barrel a lens file leaves out comes from the rig it replaces');
  assert.ok(normalizeRig(doc).lens.walls.length > 0);
});

test('a wall list without a barrel is switched off with a barrel section, by keepSwitches and by the barrel row', () => {
  const file = lensFile();
  const lens = normalizeRig({ ...file, lens: { ...file.lens, barrel: { enabled: true } } }).lens;
  const walls = lens.walls.map((w) => ({ radiusMm: w.radiusMm, zStartMm: w.zStartMm, zEndMm: w.zEndMm }));
  assert.ok(walls.length > 0);
  const own = { ...file, lens: { ...file.lens, walls } };
  assert.equal(switchOn(own, 'lens.barrel.enabled'), true);
  assert.equal(rowOn(normalizeRig(own), 'barrel'), true);
  const doc = keepSwitches(structuredClone(own), switchesOff(normalizeRig(defaultRig())));
  assert.equal(doc.lens.barrel.enabled, false);
  assert.equal((normalizeRig(doc).lens.walls || []).length, 0);
  const off = switchRow(structuredClone(own), 'barrel', false);
  assert.equal(off.lens.barrel.enabled, false);
  assert.equal(rowOn(normalizeRig(off), 'barrel'), false);
});

test('switching a row on writes its switches and what core/switches.js lists, and off writes only the switches', () => {
  const base = () => switchesOff(docOf(lensFile()));
  // The edge finish is written only while no rim, surface, or wall has one.
  const edge = switchRow(base(), 'edgeScatter', true);
  assert.equal(edge.edgeScatter.enabled, true);
  assert.equal(edge.lens.edgeFinish, EDGE_SCATTER_FINISH);
  assert.equal(rowOn(normalizeRig(edge), 'edgeScatter'), true);
  const finished = base();
  finished.lens.edgeFinish = 'polished';
  assert.equal(switchRow(finished, 'edgeScatter', true).lens.edgeFinish, 'polished');
  const edgeOff = switchRow(structuredClone(edge), 'edgeScatter', false);
  assert.equal(edgeOff.edgeScatter.enabled, false);
  assert.equal(edgeOff.lens.edgeFinish, EDGE_SCATTER_FINISH);
  // The wear level is written only while no contamination component is on.
  const worn = switchRow(base(), 'contamination', true);
  assert.equal(worn.contamination.enabled, true);
  assert.ok(CONTAMINATION_PATHS.some((p) => getPath(worn, p) === true), 'the wear level switches components on');
  assert.equal(rowOn(normalizeRig(worn), 'contamination'), true);
  const one = base();
  one.contamination.front.dust.enabled = true;
  const kept = switchRow(structuredClone(one), 'contamination', true);
  assert.deepEqual(CONTAMINATION_PATHS.filter((p) => getPath(kept, p) === true), ['contamination.front.dust.enabled']);
  const wornOff = switchRow(structuredClone(worn), 'contamination', false);
  assert.equal(wornOff.contamination.enabled, false);
  assert.equal(rowOn(normalizeRig(wornOff), 'contamination'), false);
  assert.deepEqual(CONTAMINATION_PATHS.filter((p) => getPath(wornOff, p) === true), CONTAMINATION_PATHS.filter((p) => getPath(worn, p) === true));
  // The depth of field writes fill and compensate vignetting with its switch, and a missing section from the default quality.
  const dof = switchRow(base(), 'depthOfField', true);
  assert.equal(dof.depthOfField.enabled, true);
  for (const [p, v] of Object.entries(ROW_ON.depthOfField)) assert.equal(getPath(dof, p), v, p);
  assert.equal(dof.depthOfField.fill, true);
  assert.equal(dof.depthOfField.compensateVignetting, true);
  const bare = base();
  delete bare.depthOfField;
  const made = switchRow(bare, 'depthOfField', true);
  assert.equal(made.depthOfField.quality, 'medium');
  assert.equal(normalizeRig(made).depthOfField.quality, 'medium');
  const dofOff = switchRow(structuredClone(dof), 'depthOfField', false);
  assert.equal(dofOff.depthOfField.enabled, false);
  assert.equal(dofOff.depthOfField.fill, true);
  const noSection = base();
  delete noSection.depthOfField;
  assert.equal(switchRow(noSection, 'depthOfField', false).depthOfField, undefined);
  // The sensor response switches all three of its sections.
  const response = switchRow(base(), 'sensorResponse', true);
  assert.deepEqual(ROW_SWITCHES.sensorResponse.map((p) => getPath(response, p)), [true, true, true]);
  assert.equal(response.sensor.noise.enabled, false);
  const responseOff = switchRow(structuredClone(response), 'sensorResponse', false);
  assert.deepEqual(ROW_SWITCHES.sensorResponse.map((p) => getPath(responseOff, p)), [false, false, false]);
  // Noise and grain switch on like any row.
  for (const k of ['noise', 'grain']) assert.equal(rowOn(normalizeRig(switchRow(base(), k, true)), k), true, k);
});

test('a section header over several rows remembers the rows that were on', () => {
  const doc = switchesOff(docOf(lensFile()));
  switchRow(doc, 'noise', true);
  const edits = [];
  const sw = rowSwitch(['sensorResponse', 'noise', 'grain'], { read: () => normalizeRig(doc), edit: (fn, key) => { fn(doc); edits.push(key); return true; } });
  assert.equal(sw.on(), true);
  sw.set(false);
  assert.equal(sw.on(), false);
  sw.set(true);
  assert.deepEqual(['sensorResponse', 'noise', 'grain'].filter((k) => rowOn(normalizeRig(doc), k)), ['noise']);
  sw.set(false);
  const fresh = rowSwitch(['sensorResponse', 'noise', 'grain'], { read: () => normalizeRig(doc), edit: (fn) => { fn(doc); return true; } });
  fresh.set(true);
  assert.deepEqual(['sensorResponse', 'noise', 'grain'].filter((k) => rowOn(normalizeRig(doc), k)), ['sensorResponse', 'noise', 'grain']);
  assert.equal(edits.length, 3, 'one edit per set');
});
