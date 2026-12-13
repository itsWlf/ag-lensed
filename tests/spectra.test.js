import { test } from 'node:test';
import assert from 'node:assert/strict';

import { SPECTRUM_PRESETS, emitterSpectrumWeights, presetBandPower, spectrumBands, spectrumUnitPower, emitterLayerScale, emitterLayerColor } from '../core/spectra.js';
import { starburstTexture } from '../core/starburst.js';
import { glareSources } from '../core/glare.js';
import { cachedModel, contaminationSources, dustHaloKernel, dustHaloRows, scatterFractions } from '../core/contamination.js';
import { normalizeRig, defaultRig } from '../core/rig.js';
import { wavelengthSamples, spectrumToRGB, luminance, rgbToSpectrumWeights } from '../core/color.js';
import { defaultScene, validateScene } from '../core/scene.js';

test('every preset traces to the luminance of the emitter RGB, at any sample count and in both working spaces', () => {
  for (const space of ['rec709', 'acescg']) {
    for (const count of [1, 2, 3, 5, 9, 13]) {
      const l = wavelengthSamples(count);
      for (const name of SPECTRUM_PRESETS) {
        const w = emitterSpectrumWeights([3, 2, 1], name, l, space);
        for (const v of w) assert.ok(v >= 0, `${name} ${count} ${space}: ${v}`);
        if (name === 'smooth') continue;
        const y = luminance(spectrumToRGB(l, w, space), space);
        assert.ok(Math.abs(y - luminance([3, 2, 1], space)) < 1e-9, `${name} ${count} ${space}: ${y}`);
      }
    }
  }
});

test('smooth and a missing spectrum are the fit of the RGB, and a dark emitter has no weight', () => {
  const l = wavelengthSamples(9);
  assert.deepEqual(emitterSpectrumWeights([0.9, 0.4, 0.1], undefined, l), rgbToSpectrumWeights([0.9, 0.4, 0.1], l));
  assert.deepEqual(emitterSpectrumWeights([0.9, 0.4, 0.1], 'smooth', l), rgbToSpectrumWeights([0.9, 0.4, 0.1], l));
  assert.deepEqual(emitterSpectrumWeights([0, 0, 0], 'led', l), l.map(() => 0));
  assert.throws(() => presetBandPower('neon', l), /unknown spectrum/);
});

test('the sodium lines land in the one band that holds 589 nm, and the bands tile 360 to 830 nm', () => {
  for (const count of [3, 5, 9, 13]) {
    const l = wavelengthSamples(count);
    const bands = spectrumBands(l);
    assert.equal(bands[0][0], 360);
    assert.equal(bands[count - 1][1], 830);
    for (let i = 1; i < count; i++) assert.equal(bands[i][0], bands[i - 1][1]);
    const p = presetBandPower('sodium', l);
    const lit = p.map((v, i) => (v > 0 ? i : -1)).filter((i) => i >= 0);
    assert.equal(lit.length, 1);
    assert.ok(bands[lit[0]][0] <= 589 && bands[lit[0]][1] > 589.6);
  }
});

test('a manual emitter may name a spectrum preset in a scene', () => {
  const s = defaultScene();
  s.emitters.manual[0].spectrum = 'sodium';
  assert.ok(validateScene(s).ok);
  s.emitters.manual[0].spectrum = 'neon';
  const v = validateScene(s);
  assert.ok(!v.ok && v.errors.some((e) => /emitters\.manual\[0\]\.spectrum/.test(e)), v.errors.join('; '));
});

// Chromaticity of an RGB triple.
const chroma = (c) => {
  const t = c[0] + c[1] + c[2];
  return c.map((v) => v / t);
};

test('a lamp emitter takes the color its spectrum traces to in the layers built from its light; a smooth emitter keeps its RGB', () => {
  const l = wavelengthSamples(9);
  const white = { radiance: [2, 2, 2], dir: [0.1, 0.05, -1] };
  assert.equal(spectrumUnitPower('smooth', l), null);
  assert.deepEqual(emitterLayerColor(white, l), [2, 2, 2]);
  assert.deepEqual(emitterLayerScale(white), [2, 2, 2]);
  for (const name of SPECTRUM_PRESETS.filter((n) => n !== 'smooth')) {
    const lamp = { ...white, spectrum: name };
    const traced = spectrumToRGB(l, emitterSpectrumWeights(lamp.radiance, name, l), 'rec709');
    const color = emitterLayerColor(lamp, l);
    for (let c = 0; c < 3; c++) assert.ok(Math.abs(color[c] - traced[c]) < 1e-9, `${name} channel ${c}`);
    assert.deepEqual(emitterLayerScale(lamp), [2, 2, 2].map(() => luminance([2, 2, 2], 'rec709')));
  }
});

test('the starburst, glare, and dust halo of a sodium emitter have the chromaticity of its traced color', () => {
  const rig = normalizeRig(defaultRig());
  const l = wavelengthSamples(rig.render.wavelengths);
  const lamp = { radiance: [1, 1, 1], dir: [0.1, 0.05, -1], angularRadius: 0.005, spectrum: 'sodium' };
  const want = chroma(emitterLayerColor(lamp, l));
  const tex = starburstTexture(rig, l, 64, null, 'sodium');
  const sums = [0, 0, 0];
  for (let i = 0; i < tex.data.length; i += 3) for (let c = 0; c < 3; c++) sums[c] += tex.data[i + c];
  chroma(sums).forEach((v, c) => assert.ok(Math.abs(v - want[c]) < 1e-6, `starburst ${c}`));
  const g = glareSources(rig, [lamp]);
  chroma(g.halos[0].color).forEach((v, c) => assert.ok(Math.abs(v - want[c]) < 1e-9, `glare ${c}`));
  chroma(g.veil).forEach((v, c) => assert.ok(Math.abs(v - want[c]) < 1e-9, `veil ${c}`));
  const dirty = structuredClone(rig);
  dirty.contamination.front.dust.enabled = true;
  dirty.contamination.front.haze.enabled = true;
  const model = cachedModel(dirty);
  const fractions = scatterFractions(dirty, model, l);
  const sources = contaminationSources(dirty, model, [lamp], l, fractions);
  assert.ok(sources.halos.length > 0 && sources.halos.every((h) => h.spectrum === 'sodium'));
  const rows = dustHaloRows(dustHaloKernel(dirty, model, l, 96, 64, fractions), sources.halos, 0.5 * Math.sqrt((dirty.sensor.width / 96) * (dirty.sensor.height / 64)));
  const hs = [0, 0, 0];
  for (let i = 0; i < rows.data.length; i += 4) for (let c = 0; c < 3; c++) hs[c] += rows.data[i + c];
  chroma(hs).forEach((v, c) => assert.ok(Math.abs(v - want[c]) < 1e-5, `halo ${c}`));
  // The haze scatter's component row is its fractions times the lamp's unit power: nonzero only in the band that holds the sodium lines.
  const unit = spectrumUnitPower('sodium', l);
  const k = sources.scatter[0].component;
  const row = sources.fractions.subarray(k * l.length, (k + 1) * l.length);
  row.forEach((v, w) => assert.equal(v > 0, unit[w] > 0));
});
