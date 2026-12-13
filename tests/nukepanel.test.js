// The Nuke rig panel's data file (plugins/nuke/lensed_rig_data.json) is what tools/nuke_panel_data.mjs writes from core/, so the panel's defaults, presets, and finishes are core's.
// The field tables of the OpenFX plugin (plugins/ofx/src/lensed_fields.inc) and of the After Effects plugin (plugins/ae/src/fields.rs) are written from the same data.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { panelData, fieldsInclude, fieldsRust } from '../tools/nuke_panel_data.mjs';

test('plugins/nuke/lensed_rig_data.json is up to date with core (run node tools/nuke_panel_data.mjs)', async () => {
  const file = readFileSync(new URL('../plugins/nuke/lensed_rig_data.json', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
  assert.equal(file, await panelData());
});

test('plugins/ofx/src/lensed_fields.inc is up to date with the panel data (run node tools/nuke_panel_data.mjs)', async () => {
  const file = readFileSync(new URL('../plugins/ofx/src/lensed_fields.inc', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
  assert.equal(file, await fieldsInclude());
});

test('plugins/ae/src/fields.rs is up to date with the panel data (run node tools/nuke_panel_data.mjs)', async () => {
  const file = readFileSync(new URL('../plugins/ae/src/fields.rs', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
  assert.equal(file, await fieldsRust());
});

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');

// The flicker and tracking parameters of the three plugins come from one table: the panel data's, written into the OpenFX and After Effects tables.
test('the flicker and tracking parameters take their defaults from the default rig and their valid ranges from the rig schema', async () => {
  const { defaultRig } = await import('../core/rig.js');
  const data = JSON.parse(await panelData());
  const rig = defaultRig();
  const params = [...data.panel.flickerParams, ...data.panel.trackParams];
  assert.equal(params.length, 18);
  for (const p of params) {
    assert.deepEqual(p.default, p.path.split('.').reduce((o, k) => o[k], rig), p.path);
    if (p.kind === 'd' || p.kind === 'i') {
      const [lo, hi] = data.limits[p.path];
      assert.ok(p.min >= (lo ?? -Infinity) && p.max <= (hi ?? Infinity), `${p.path} [${p.min}, ${p.max}] inside the schema's [${lo}, ${hi}]`);
      assert.ok(p.display[0] >= p.min && p.display[1] <= p.max && p.display[0] < p.display[1], `${p.path} slider inside its valid range`);
    }
  }
  const by = Object.fromEntries(params.map((p) => [p.path, p]));
  assert.deepEqual([by['flicker.organic.speedHz'].max, by['flicker.twinkle.speedHz'].max, by['flicker.fps'].max], [1e10, 1e10, 1e10]);
  assert.deepEqual([by['flicker.shutterAngle'].max, by['flicker.seed'].max, by['sources.track.motionSearchDeg'].max], [360, 2147483647, 90]);
  assert.deepEqual(data.panel.lineHz, [50, 60]);
});

test('the OpenFX and After Effects tables hold the same flicker and tracking parameters as the Nuke node, and no plugin types its own', async () => {
  const data = JSON.parse(await panelData());
  const inc = await fieldsInclude();
  const rs = await fieldsRust();
  for (const p of [...data.panel.flickerParams, ...data.panel.trackParams]) {
    const c = inc.split('\n').find((line) => line.startsWith(`    {"${p.param}", `));
    const r = rs.split('\n').find((line) => line.includes(`PluginParam { name: "${p.param}", `));
    assert.ok(c && r, p.param);
    const cn = c.slice(c.lastIndexOf("',") + 2, -2).split(',').map(Number);
    const rn = ['def', 'lo', 'hi', 'display_lo', 'display_hi'].map((k) => Number(r.match(new RegExp(` ${k}: ([^,}]+)[,}]`))[1]));
    assert.deepEqual(cn, rn, p.param);
    if (p.min !== null) assert.deepEqual(cn.slice(1), [p.min, p.max, ...p.display], p.param);
    assert.equal(cn[0], p.kind === 'b' ? Number(p.default) : p.kind === 'l' ? data.panel.lineHz.indexOf(p.default) : p.default, p.param);
  }
  assert.doesNotMatch(read('plugins/ofx/src/lensed_ofx.h'), /kFlickerParams\[\]|kTrackParams\[\]/);
  assert.doesNotMatch(read('plugins/ae/src/lib.rs'), /FLICKER_PARAMS: &|TRACK_PARAMS: &/);
  const nuke = read('plugins/nuke/lensed_nuke.py');
  assert.match(nuke, /^FLICKER_KNOBS = _plugin_knobs\("flickerParams"\)$/m);
  assert.match(nuke, /^TRACK_KNOBS = _plugin_knobs\("trackParams"\)$/m);
  assert.doesNotMatch(nuke, /\("flicker_fps", "flickerFps"/);
});

test('depthOfField.fill is a switch of the Depth of field section on the Flare tab, with the label of the app, off by default, in every plugin table', async () => {
  const data = JSON.parse(await panelData());
  const row = data.panel.rigFields.find((f) => f[2] === 'depthOfField.fill');
  assert.deepEqual(row.slice(0, 6), ['Flare', 'Depth of field', 'depthOfField.fill', 'Fill', 'b', null]);
  assert.equal(data.defaults.depthOfField.fill, false);
  assert.match(await fieldsInclude(), /"rig_depthOfField_fill", "depthOfField\.fill", "Fill",/);
  assert.match(await fieldsRust(), /name: "rig_depthOfField_fill", path: "depthOfField\.fill", label: "Fill",/);
});

test('depthOfField.extendEdges is a switch after Plate overscan on the Flare tab, on by default, in every plugin table', async () => {
  const data = JSON.parse(await panelData());
  const rows = data.panel.rigFields;
  const at = rows.findIndex((f) => f[2] === 'depthOfField.extendEdges');
  assert.deepEqual(rows[at].slice(0, 6), ['Flare', 'Depth of field', 'depthOfField.extendEdges', 'Extend edges', 'b', null]);
  assert.equal(rows[at - 1][2], 'depthOfField.plateOverscan');
  assert.equal(data.defaults.depthOfField.extendEdges, true);
  assert.match(await fieldsInclude(), /"rig_depthOfField_plateOverscan"[^\n]*\n\s*\{\d+, "rig_depthOfField_extendEdges", "depthOfField\.extendEdges", "Extend edges",/);
  assert.match(await fieldsRust(), /name: "rig_depthOfField_extendEdges", path: "depthOfField\.extendEdges", label: "Extend edges",/);
});

test('depthOfField.useDepth and flatDepthMm follow Enabled in the Depth of field section, with the labels of the app, in every plugin table', async () => {
  const data = JSON.parse(await panelData());
  const paths = data.panel.rigFields.filter((f) => f[1] === 'Depth of field').map((f) => f[2]);
  assert.deepEqual(paths.slice(0, 3), ['depthOfField.enabled', 'depthOfField.useDepth', 'depthOfField.flatDepthMm']);
  const use = data.panel.rigFields.find((f) => f[2] === 'depthOfField.useDepth');
  const flat = data.panel.rigFields.find((f) => f[2] === 'depthOfField.flatDepthMm');
  assert.deepEqual(use.slice(0, 6), ['Flare', 'Depth of field', 'depthOfField.useDepth', 'Use depth', 'b', null]);
  assert.deepEqual(flat.slice(0, 5), ['Flare', 'Depth of field', 'depthOfField.flatDepthMm', 'Flat depth (mm)', 'f']);
  assert.equal(data.defaults.depthOfField.useDepth, true);
  assert.equal(data.defaults.depthOfField.flatDepthMm, 3000);
  const inc = await fieldsInclude();
  const rs = await fieldsRust();
  assert.match(inc, /"rig_depthOfField_enabled",[^\n]*\n[^\n]*"rig_depthOfField_useDepth", "depthOfField\.useDepth", "Use depth",[^\n]*\n[^\n]*"rig_depthOfField_flatDepthMm", "depthOfField\.flatDepthMm", "Flat depth \(mm\)",/);
  assert.match(rs, /name: "rig_depthOfField_enabled",[^\n]*\n[^\n]*name: "rig_depthOfField_useDepth", path: "depthOfField\.useDepth", label: "Use depth",[^\n]*\n[^\n]*name: "rig_depthOfField_flatDepthMm", path: "depthOfField\.flatDepthMm", label: "Flat depth \(mm\)",/);
});
