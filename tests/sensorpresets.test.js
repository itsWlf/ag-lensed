// Sensor noise and film grain presets (core/sensorpresets.json, core/sensorpresets.js): each preset validates, reproduces its published inputs by the stated conversions, and is read back from the rig.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { defaultRig, validateRig } from '../core/rig.js';
import { grainMoments } from '../core/response.js';
import {
  granularityOf, radiusForGranularity, presetEntries, presetOf, applyPreset, presetMatches,
} from '../core/sensorpresets.js';

const DATA = JSON.parse(readFileSync(new URL('../core/sensorpresets.json', import.meta.url), 'utf8'));

// Relative tolerance of a film preset's computed granularity against its published value; the stored radii carry four significant digits.
const GRANULARITY_TOLERANCE = 0.002;

// Returns a deep copy of a value.
const clone = (v) => JSON.parse(JSON.stringify(v));

test('the data file names its format and a trademark notice, and every preset has a source with a URL and an access date', () => {
  assert.equal(DATA.format, 'lensed-sensor-presets');
  assert.equal(DATA.version, 1);
  assert.match(DATA.notice, /trademarks of their owners/);
  for (const kind of ['grain', 'noise']) {
    const ids = new Set();
    for (const p of DATA[kind].presets) {
      assert.ok(!ids.has(p.id), `${p.id} repeats`);
      ids.add(p.id);
      assert.ok(p.label && p.label.length <= 16, `${p.id}: short label`);
      assert.ok(p.sources.length > 0, `${p.id}: no source`);
      for (const s of p.sources) {
        // A source is a maker's page or document by its URL, or a maker's publication by its title and number with no URL.
        if (s.url !== undefined) {
          assert.match(s.url, /^https:\/\//, `${p.id}: source URL`);
          assert.ok(s.host && !/copy/.test(s.host), `${p.id}: source host is the maker`);
        } else {
          assert.ok(s.title && s.publication, `${p.id}: source publication`);
        }
        assert.match(s.accessed, /^\d{4}-\d{2}-\d{2}$/, `${p.id}: access date`);
      }
    }
  }
});

test('the granularity of the default grain matches the documented values', () => {
  // docs/schema/sensor.md states 0.0040, 0.0033, 0.0054 over a 48 micrometer square; over the circle of 48 micrometers diameter the values are close to sqrt(4 / pi) times larger.
  const square = (r) => grainMoments(r / 48, [1])[0].F / Math.LN10;
  for (const r of [0.12, 0.1, 0.16]) assert.ok(Math.abs(granularityOf(r) / square(r) / Math.sqrt(4 / Math.PI) - 1) < 0.01);
  [0.0040, 0.0033, 0.0054].forEach((doc, c) => assert.ok(Math.abs(square([0.12, 0.1, 0.16][c]) - doc) < 6e-5, `layer ${c}: ${square([0.12, 0.1, 0.16][c])}`));
  assert.ok(Math.abs(radiusForGranularity(granularityOf(0.3)) / 0.3 - 1) < 1e-9);
});

test('every film preset gives its published RMS granularity at density 1 through the Boolean model', () => {
  for (const p of DATA.grain.presets) {
    const radii = p.fields['sensor.grain.radiusUm'];
    assert.equal(Object.keys(p.fields).length, 1, `${p.id}: only radiusUm`);
    assert.equal(radii.length, 3);
    p.published.granularity.forEach((published, c) => {
      const computed = granularityOf(radii[c]) * 1000;
      assert.ok(Math.abs(computed / published - 1) < GRANULARITY_TOLERANCE, `${p.id} layer ${c}: ${computed} against ${published}`);
    });
  }
});

test('every sensor preset equals its published values after the stated conversions', () => {
  for (const p of DATA.noise.presets) {
    assert.ok(p.pixelPitchUm > 0, `${p.id}: pixel pitch`);
    for (const s of p.settings) {
      const f = s.fields;
      const pub = s.published;
      assert.equal(f['sensor.photosite.fullWellElectrons'], pub.saturationElectrons, `${p.id}: full well`);
      assert.ok(Math.abs(f['sensor.photosite.electronsPerUnit'] - pub.saturationElectrons / Math.SQRT2) < 0.01, `${p.id}: electrons per unit`);
      assert.equal(f['sensor.noise.readElectrons'], pub.temporalDarkNoiseElectrons, `${p.id}: read noise`);
      assert.ok(Math.abs(f['sensor.noise.prnu'] - (pub.prnuPercent === null ? 0 : pub.prnuPercent / 100)) < 1e-12, `${p.id}: prnu`);
      assert.equal(f['sensor.noise.rowElectrons'], 0);
      assert.equal(f['sensor.noise.columnElectrons'], 0);
      assert.equal(f['sensor.noise.shot'], true);
      assert.deepEqual(Object.keys(f).sort(), [...DATA.noise.fields].sort(), `${p.id}: field set`);
    }
  }
});

test('every preset applied to the default rig validates and changes only its own fields and its section switch', () => {
  const base = defaultRig();
  for (const kind of ['grain', 'noise']) {
    for (const e of presetEntries(DATA, kind)) {
      const rig = applyPreset(clone(base), DATA, kind, e.key);
      const v = validateRig(rig);
      assert.ok(v.ok, `${e.key}: ${v.errors.join('; ')}`);
      const expected = clone(base);
      for (const [path, value] of Object.entries(e.fields)) {
        const keys = path.split('.');
        keys.slice(0, -1).reduce((o, k) => o[k], expected)[keys.at(-1)] = value;
      }
      expected.sensor[kind].enabled = true;
      assert.deepEqual(rig, expected, `${e.key}: other fields changed`);
      for (const path of Object.keys(e.fields)) assert.ok(/^sensor\.(noise|grain|photosite)\./.test(path), `${e.key}: ${path}`);
    }
  }
});

test('applying a preset and reading the menu returns that preset, or an earlier one with the same values', () => {
  for (const kind of ['grain', 'noise']) {
    const entries = presetEntries(DATA, kind);
    for (const e of entries) {
      const rig = applyPreset(defaultRig(), DATA, kind, e.key);
      const shown = presetOf(rig, DATA, kind);
      const first = entries.find((x) => presetMatches(rig, x));
      assert.equal(shown, first.key);
      assert.ok(presetMatches(rig, e), `${e.key} does not match itself`);
      assert.deepEqual(first.fields, e.fields, `${e.key} reads as ${shown}`);
    }
  }
});

test('a field edited by hand reads as custom, and the defaults match no preset', () => {
  assert.equal(presetOf(defaultRig(), DATA, 'grain'), 'custom');
  assert.equal(presetOf(defaultRig(), DATA, 'noise'), 'custom');
  const rig = applyPreset(defaultRig(), DATA, 'grain', 'kodak-tri-x-400');
  rig.sensor.grain.radiusUm[1] *= 1.01;
  assert.equal(presetOf(rig, DATA, 'grain'), 'custom');
  const cam = applyPreset(defaultRig(), DATA, 'noise', 'sony-imx304');
  cam.sensor.noise.readElectrons += 0.1;
  assert.equal(presetOf(cam, DATA, 'noise'), 'custom');
  assert.deepEqual(applyPreset(defaultRig(), DATA, 'noise', 'no-such-preset'), defaultRig());
});

test('every menu tooltip follows the text rules of the controls', async () => {
  const { docProblems } = await import('../host/web/docs/index.js');
  for (const kind of ['grain', 'noise']) {
    for (const e of presetEntries(DATA, kind)) assert.deepEqual(docProblems(e.key, e.note), [], e.note);
  }
});
